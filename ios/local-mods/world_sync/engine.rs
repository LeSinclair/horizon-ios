// World Sync engine for Horizon (module `hz_world_sync` in horizon_client). Rust port of
// ~/Claude/projects/world-sync/worldsync/engine.py; the README there is the protocol spec.
// Only std + ureq 2 + sha2 (both already Horizon dependencies), so it builds on iOS too.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const BLOCK: usize = 1 << 20;
pub const STALE: f64 = 150.0;
pub const BEAT: u64 = 45;

#[derive(Debug)]
pub enum Error {
    Http(u16, String),
    Net(String),
    Io(String),
    Sync(String),
    Locked { device: String, age: f64 },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Http(c, w) => write!(f, "HTTP {c}: {w}"),
            Error::Net(e) => write!(f, "can't reach Nextcloud ({e})"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Sync(e) => write!(f, "{e}"),
            Error::Locked { device, age } if *age > STALE => {
                write!(f, "{device} is playing this world (no sign of life for {} min)", (*age / 60.0) as i64)
            }
            Error::Locked { device, .. } => write!(f, "{device} is playing this world right now"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub type Res<T> = Result<T, Error>;

// ---------------- WebDAV ----------------

pub struct Resp {
    pub status: u16,
    pub body: Vec<u8>,
    pub etag: Option<String>,
    pub date: Option<f64>,
    pub modified: Option<f64>,
}

pub struct Dav {
    base: String,
    auth: Option<String>,
    agent: ureq::Agent,
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn quote(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// "Tue, 16 Dec 2026 18:44:58 GMT" -> unix seconds.
pub fn http_date(s: &str) -> Option<f64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 5 {
        return None;
    }
    let day: i64 = p[1].parse().ok()?;
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        .iter()
        .position(|m| *m == p[2])? as i64
        + 1;
    let year: i64 = p[3].parse().ok()?;
    let t: Vec<i64> = p[4].split(':').filter_map(|x| x.parse().ok()).collect();
    if t.len() != 3 {
        return None;
    }
    // days from civil (Howard Hinnant)
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + t[0] * 3600 + t[1] * 60 + t[2]) as f64)
}

impl Dav {
    pub fn new(base: &str, user: &str, password: &str) -> Dav {
        let base = if base.ends_with('/') { base.to_owned() } else { format!("{base}/") };
        let auth = (!user.is_empty()).then(|| format!("Basic {}", b64(format!("{user}:{password}").as_bytes())));
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(20))
            .timeout(Duration::from_secs(120))
            .user_agent("world-sync/1 (Horizon)")
            .build();
        Dav { base, auth, agent }
    }

    pub fn req(&self, method: &str, path: &str, body: Option<&[u8]>, headers: &[(&str, &str)], ok: &[u16]) -> Res<Resp> {
        let mut r = self.agent.request(method, &format!("{}{}", self.base, quote(path)));
        if let Some(a) = &self.auth {
            r = r.set("Authorization", a);
        }
        for (k, v) in headers {
            r = r.set(k, v);
        }
        let result = match body {
            Some(b) => r.send_bytes(b),
            None => r.call(),
        };
        let resp = match result {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(Error::Net(t.to_string())),
        };
        let status = resp.status();
        let etag = resp.header("ETag").or_else(|| resp.header("OC-ETag")).map(str::to_owned);
        let date = resp.header("Date").and_then(http_date);
        let modified = resp.header("Last-Modified").and_then(http_date);
        let mut body = Vec::new();
        resp.into_reader().take(64 << 20).read_to_end(&mut body).map_err(|e| Error::Net(e.to_string()))?;
        if !ok.contains(&status) {
            return Err(Error::Http(status, format!("{method} {path}")));
        }
        Ok(Resp { status, body, etag, date, modified })
    }

    pub fn get(&self, path: &str, ok: &[u16]) -> Res<Resp> {
        self.req("GET", path, None, &[], ok)
    }

    pub fn put(&self, path: &str, data: &[u8], if_match: Option<&str>, if_none_match: bool, ok: &[u16]) -> Res<Resp> {
        let mut h = vec![("Content-Type", "application/octet-stream")];
        if let Some(m) = if_match {
            h.push(("If-Match", m));
        }
        if if_none_match {
            h.push(("If-None-Match", "*"));
        }
        self.req("PUT", path, Some(data), &h, ok)
    }

    pub fn delete(&self, path: &str, if_match: Option<&str>, ok: &[u16]) -> Res<Resp> {
        match if_match {
            Some(m) => self.req("DELETE", path, None, &[("If-Match", m)], ok),
            None => self.req("DELETE", path, None, &[], ok),
        }
    }

    pub fn makedirs(&self, path: &str) -> Res<()> {
        let mut acc = String::new();
        for part in path.trim_matches('/').split('/') {
            acc.push_str(part);
            acc.push('/');
            self.req("MKCOL", &acc, None, &[], &[201, 405])?;
        }
        Ok(())
    }
}

// ---------------- manifests ----------------

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub size: u64,
    pub hashes: Vec<String>,
}

#[derive(Default)]
pub struct Manifest {
    pub head: HashMap<String, String>,
    pub pos: Vec<(String, i32, i32)>,
    pub files: HashMap<String, Entry>,
}

fn split(s: &str) -> Vec<String> {
    if s.is_empty() { Vec::new() } else { s.split(',').map(str::to_owned).collect() }
}

pub fn parse_manifest(text: &str) -> Manifest {
    let mut m = Manifest::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('#') {
            let (k, v) = rest.split_once(' ').unwrap_or((rest, ""));
            if k == "pos" {
                let p: Vec<&str> = v.split(' ').collect();
                if p.len() == 3 {
                    if let (Ok(x), Ok(z)) = (p[1].parse(), p[2].parse()) {
                        m.pos.push((p[0].to_owned(), x, z));
                    }
                }
            } else {
                m.head.insert(k.to_owned(), v.to_owned());
            }
        } else if !line.is_empty() {
            let mut it = line.splitn(3, '\t');
            let (Some(size), Some(h), Some(p)) = (it.next(), it.next(), it.next()) else { continue };
            m.files.insert(p.to_owned(), Entry { size: size.parse().unwrap_or(0), hashes: split(h) });
        }
    }
    m
}

pub fn write_manifest(head: &[(&str, String)], pos: &[(String, i32, i32)], files: &HashMap<String, Entry>) -> String {
    let mut s = String::from("#worldsync 1\n");
    for (k, v) in head {
        s.push_str(&format!("#{k} {v}\n"));
    }
    for (d, x, z) in pos {
        s.push_str(&format!("#pos {d} {x} {z}\n"));
    }
    let sorted: BTreeMap<_, _> = files.iter().collect();
    for (p, e) in sorted {
        s.push_str(&format!("{}\t{}\t{}\n", e.size, e.hashes.join(","), p));
    }
    s
}

// ---------------- files ----------------

pub fn excluded(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.iter().any(|p| *p == "voxy" || *p == ".worldsync" || p.starts_with('.')) {
        return true;
    }
    let n = parts.last().copied().unwrap_or("");
    n.starts_with("voxy_gen_")
        || n.starts_with("DistantHorizons")
        || n.starts_with("Distant_Horizons")
        || n == "session.lock"
        || n.ends_with(".tmp")
        || n.ends_with('~')
        || n.ends_with(".ws-tmp")
}

pub fn human(n: u64) -> String {
    if n >= 1 << 20 { format!("{:.1} MB", n as f64 / 1048576.0) } else { format!("{} KB", n / 1024) }
}

pub fn lazy(rel: &str) -> bool {
    rel.ends_with(".mca")
}

pub fn hblock(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(b);
    d.iter().take(16).map(|x| format!("{x:02x}")).collect()
}

fn hash_file(p: &Path) -> Res<Vec<String>> {
    let mut f = fs::File::open(p)?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; BLOCK];
    loop {
        let mut n = 0;
        while n < BLOCK {
            let k = f.read(&mut buf[n..])?;
            if k == 0 {
                break;
            }
            n += k;
        }
        if n == 0 {
            break;
        }
        out.push(hblock(&buf[..n]));
        if n < BLOCK {
            break;
        }
    }
    Ok(out)
}

fn read_block(p: &Path, i: usize) -> Res<Vec<u8>> {
    let mut f = fs::File::open(p)?;
    f.seek(SeekFrom::Start((i * BLOCK) as u64))?;
    let mut b = Vec::with_capacity(BLOCK);
    f.take(BLOCK as u64).read_to_end(&mut b)?;
    Ok(b)
}

fn mtime_ns(md: &fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn rand_hex(n: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    while out.len() < n {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(n);
    out
}

fn stamp() -> String {
    // UTC yyyymmdd-HHMMSS (ids sort by time; the other clients use local time, same shape)
    let t = now() as i64;
    let (days, secs) = (t.div_euclid(86400), t.rem_euclid(86400));
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

// ---------------- state ----------------

#[derive(Clone)]
struct St {
    size: i64,
    mtime: i64,
    have: Vec<String>,
    wanted: Option<Vec<String>>,
}

#[derive(Default)]
struct State {
    base: String,
    dirty: bool,
    files: HashMap<String, St>,
}

// ---------------- engine ----------------

type Waiter = Arc<(Mutex<Option<Result<(), String>>>, Condvar)>;

pub struct World {
    pub dav: Dav,
    pub name: String,
    pub dir: PathBuf,
    pub device: String,
    r: String,
    st: Mutex<State>,
    inflight: Mutex<HashMap<String, Waiter>>,
    seen: Mutex<HashSet<PathBuf>>,
    lock_etag: Mutex<Option<String>>,
    pub lost_lock: AtomicBool,
    beating: Arc<AtomicBool>,
    pub log: Box<dyn Fn(&str) + Send + Sync>,
}

impl World {
    pub fn new(dav: Dav, name: &str, dir: &Path, device: &str, log: Box<dyn Fn(&str) + Send + Sync>) -> Arc<World> {
        let w = World {
            dav,
            name: name.to_owned(),
            dir: dir.to_owned(),
            device: device.to_owned(),
            r: format!("mc-world-sync/{name}/"),
            st: Mutex::new(State { base: "-".into(), ..Default::default() }),
            inflight: Mutex::new(HashMap::new()),
            seen: Mutex::new(HashSet::new()),
            lock_etag: Mutex::new(None),
            lost_lock: AtomicBool::new(false),
            beating: Arc::new(AtomicBool::new(false)),
            log,
        };
        w.load_state();
        Arc::new(w)
    }

    fn state_file(&self) -> PathBuf {
        self.dir.join(".worldsync").join("state.tsv")
    }

    fn load_state(&self) {
        let Ok(text) = fs::read_to_string(self.state_file()) else { return };
        let mut st = self.st.lock().unwrap();
        for line in text.lines() {
            if let Some(b) = line.strip_prefix("#base ") {
                st.base = b.to_owned();
            } else if let Some(d) = line.strip_prefix("#dirty ") {
                st.dirty = d == "1";
            } else if !line.is_empty() {
                let c: Vec<&str> = line.splitn(5, '\t').collect();
                if c.len() == 5 {
                    st.files.insert(
                        c[4].to_owned(),
                        St {
                            size: c[0].parse().unwrap_or(-1),
                            mtime: c[1].parse().unwrap_or(0),
                            have: split(c[2]),
                            wanted: if c[3] == "-" { None } else { Some(split(c[3])) },
                        },
                    );
                }
            }
        }
    }

    fn save_state(&self, st: &State) -> Res<()> {
        let mut s = format!("#base {}\n#dirty {}\n", st.base, st.dirty as u8);
        let sorted: BTreeMap<_, _> = st.files.iter().collect();
        for (p, f) in sorted {
            let w = match &f.wanted {
                None => "-".to_owned(),
                Some(w) => w.join(","),
            };
            s.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", f.size, f.mtime, f.have.join(","), w, p));
        }
        let file = self.state_file();
        fs::create_dir_all(file.parent().unwrap())?;
        let tmp = file.with_file_name("state.tmp");
        fs::write(&tmp, s)?;
        fs::rename(&tmp, &file)?;
        Ok(())
    }

    pub fn has_pending_or_state(&self) -> bool {
        self.state_file().exists()
    }

    // --- remote
    pub fn head(&self) -> Res<(Option<String>, Option<String>)> {
        let r = self.dav.get(&format!("{}HEAD", self.r), &[200, 404])?;
        Ok(if r.status == 200 { (Some(String::from_utf8_lossy(&r.body).trim().to_owned()), r.etag) } else { (None, None) })
    }

    pub fn manifest(&self, sid: &str) -> Res<Manifest> {
        let r = self.dav.get(&format!("{}snapshots/{sid}.tsv", self.r), &[200])?;
        Ok(parse_manifest(&String::from_utf8_lossy(&r.body)))
    }

    fn fetch_block(&self, h: &str) -> Res<Vec<u8>> {
        let mut attempt = 0u32;
        loop {
            match self.dav.get(&format!("{}blocks/{h}", self.r), &[200]) {
                Ok(r) => {
                    if hblock(&r.body) != h {
                        return Err(Error::Sync(format!("block {h} is corrupt on the server")));
                    }
                    return Ok(r.body);
                }
                Err(Error::Http(404, _)) => return Err(Error::Sync(format!("block {h} is missing on the server"))),
                Err(e) => {
                    (self.log)(&format!("waiting for Nextcloud ({e})"));
                    std::thread::sleep(Duration::from_secs(1 << attempt.min(5)));
                    attempt += 1;
                }
            }
        }
    }

    // --- lock
    pub fn lock_info(&self) -> Res<Option<(String, f64, Option<String>)>> {
        let r = self.dav.get(&format!("{}lock", self.r), &[200, 404])?;
        if r.status == 404 {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&r.body);
        let device = text.lines().find_map(|l| l.strip_prefix("device=")).unwrap_or("?").to_owned();
        let age = (r.date.unwrap_or_else(now) - r.modified.unwrap_or(0.0)).max(0.0);
        Ok(Some((device, age, r.etag)))
    }

    fn lock_body(&self) -> Vec<u8> {
        format!("device={}\nsession={}\n", self.device, rand_hex(12)).into_bytes()
    }

    pub fn take_lock(&self, force: bool) -> Res<()> {
        let path = format!("{}lock", self.r);
        for _ in 0..5 {
            let r = self.dav.put(&path, &self.lock_body(), None, true, &[200, 201, 204, 412])?;
            if r.status != 412 {
                let etag = match r.etag { Some(e) => Some(e), None => self.lock_info()?.and_then(|i| i.2) };
                *self.lock_etag.lock().unwrap() = etag;
                return Ok(());
            }
            let Some((device, age, etag)) = self.lock_info()? else { continue };
            if device != self.device && !force {
                return Err(Error::Locked { device, age });
            }
            let r = self.dav.put(&path, &self.lock_body(), etag.as_deref(), false, &[200, 201, 204, 412])?;
            if r.status != 412 {
                let etag = match r.etag { Some(e) => Some(e), None => self.lock_info()?.and_then(|i| i.2) };
                *self.lock_etag.lock().unwrap() = etag;
                return Ok(());
            }
        }
        Err(Error::Sync("couldn't take the lock (someone else keeps grabbing it)".into()))
    }

    fn start_beat(self: &Arc<Self>) {
        self.beating.store(true, Ordering::SeqCst);
        let me = Arc::downgrade(self);
        let beating = self.beating.clone();
        std::thread::Builder::new()
            .name("world-sync-beat".into())
            .spawn(move || loop {
                for _ in 0..BEAT {
                    std::thread::sleep(Duration::from_secs(1));
                    if !beating.load(Ordering::SeqCst) {
                        return;
                    }
                }
                let Some(w) = me.upgrade() else { return };
                let etag = w.lock_etag.lock().unwrap().clone();
                let body = format!("device={}\nsession=beat\n", w.device).into_bytes();
                match w.dav.put(&format!("{}lock", w.r), &body, etag.as_deref(), false, &[200, 201, 204, 412]) {
                    Ok(r) if r.status == 412 => {
                        w.lost_lock.store(true, Ordering::SeqCst);
                        (w.log)("Another device took over this world. Your changes will be kept as a separate copy.");
                        return;
                    }
                    Ok(r) => {
                        if let Some(e) = r.etag {
                            *w.lock_etag.lock().unwrap() = Some(e);
                        }
                    }
                    Err(e) => (w.log)(&format!("heartbeat failed: {e}")),
                }
            })
            .ok();
    }

    pub fn stop_beat(&self) {
        self.beating.store(false, Ordering::SeqCst);
    }

    pub fn release_lock(&self) -> Res<()> {
        self.stop_beat();
        let etag = self.lock_etag.lock().unwrap().take();
        if let Some(e) = etag {
            if !self.lost_lock.load(Ordering::SeqCst) {
                self.dav.delete(&format!("{}lock", self.r), Some(&e), &[200, 204, 404, 412])?;
            }
        }
        Ok(())
    }

    // --- open
    /// Without the lock: a world that isn't on this device yet gets its small files (shows in the list).
    pub fn bootstrap(&self) -> Res<bool> {
        let (sid, _) = self.head()?;
        let Some(sid) = sid else { return Ok(false) };
        if self.st.lock().unwrap().base == sid {
            return Ok(false);
        }
        let m = self.manifest(&sid)?;
        self.apply(&m.files)?;
        let mut st = self.st.lock().unwrap();
        st.base = sid;
        self.save_state(&st)?;
        Ok(true)
    }

    /// Returns the saved player positions (for prefetching).
    pub fn open(self: &Arc<Self>, force: bool) -> Res<Vec<(String, i32, i32)>> {
        self.dav.makedirs(&format!("{}blocks", self.r))?;
        self.dav.makedirs(&format!("{}snapshots", self.r))?;
        self.take_lock(force)?;
        if self.st.lock().unwrap().dirty {
            (self.log)("Last session wasn't uploaded (crash?): uploading it first");
            self.push(&[], true, None)?;
        }
        let (sid, _) = self.head()?;
        let mut pos = Vec::new();
        if let Some(sid) = sid {
            let m = self.manifest(&sid)?;
            pos = m.pos.clone();
            if self.st.lock().unwrap().base != sid {
                self.apply(&m.files)?;
                self.st.lock().unwrap().base = sid;
            }
        }
        {
            let mut st = self.st.lock().unwrap();
            st.dirty = true;
            self.save_state(&st)?;
        }
        self.start_beat();
        Ok(pos)
    }

    fn unchanged(&self, p: &str, s: &St) -> bool {
        match fs::metadata(self.dir.join(p)) {
            Ok(md) => md.len() as i64 == s.size && mtime_ns(&md) == s.mtime,
            Err(_) => s.size == -1,
        }
    }

    fn apply(&self, want: &HashMap<String, Entry>) -> Res<()> {
        let mut eager = Vec::new();
        {
            let mut st = self.st.lock().unwrap();
            let gone: Vec<String> = st.files.keys().filter(|p| !want.contains_key(*p)).cloned().collect();
            for p in gone {
                let s = st.files[&p].clone();
                if self.unchanged(&p, &s) {
                    let _ = fs::remove_file(self.dir.join(&p));
                    st.files.remove(&p);
                }
            }
            for (p, e) in want {
                if let Some(s) = st.files.get(p) {
                    if s.wanted.is_none() && s.have == e.hashes && self.unchanged(p, s) {
                        continue;
                    }
                }
                let s = st.files.entry(p.clone()).or_insert(St { size: -1, mtime: 0, have: Vec::new(), wanted: None });
                s.wanted = Some(e.hashes.clone());
                if !lazy(p) {
                    eager.push(p.clone());
                }
            }
        }
        for p in eager {
            self.materialize(&p)?;
        }
        let st = self.st.lock().unwrap();
        self.save_state(&st)
    }

    fn materialize(&self, p: &str) -> Res<()> {
        let (want, have, s) = {
            let st = self.st.lock().unwrap();
            let Some(s) = st.files.get(p) else { return Ok(()) };
            let Some(w) = s.wanted.clone() else { return Ok(()) };
            (w, s.have.clone(), s.clone())
        };
        let path = self.dir.join(p);
        let mut local: HashMap<&str, usize> = HashMap::new();
        if self.unchanged(p, &s) {
            for (i, h) in have.iter().enumerate() {
                local.entry(h.as_str()).or_insert(i);
            }
        }
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_file_name(format!("{}.ws-tmp", path.file_name().unwrap().to_string_lossy()));
        let mut got = 0u64;
        {
            let mut out = fs::File::create(&tmp)?;
            for h in &want {
                match local.get(h.as_str()) {
                    Some(i) => out.write_all(&read_block(&path, *i)?)?,
                    None => {
                        let b = self.fetch_block(h)?;
                        out.write_all(&b)?;
                        got += b.len() as u64;
                    }
                }
            }
            out.sync_all()?;
        }
        fs::rename(&tmp, &path)?;
        let md = fs::metadata(&path)?;
        let mut st = self.st.lock().unwrap();
        if let Some(e) = st.files.get_mut(p) {
            *e = St { size: md.len() as i64, mtime: mtime_ns(&md), have: want, wanted: None };
        }
        drop(st);
        if got > 0 {
            log::info!("World Sync: downloaded {p} ({})", human(got));
        }
        Ok(())
    }

    fn pending(&self, rel: &str) -> bool {
        self.st.lock().unwrap().files.get(rel).is_some_and(|s| s.wanted.is_some())
    }

    /// Starts (or joins) the download of one pending file on its own thread.
    fn fetch_async(self: &Arc<Self>, rel: &str) -> Option<Waiter> {
        if !self.pending(rel) {
            return None;
        }
        let mut inflight = self.inflight.lock().unwrap();
        if let Some(w) = inflight.get(rel) {
            return Some(w.clone());
        }
        let w: Waiter = Arc::new((Mutex::new(None), Condvar::new()));
        inflight.insert(rel.to_owned(), w.clone());
        let me = self.clone();
        let rel2 = rel.to_owned();
        let w2 = w.clone();
        std::thread::Builder::new()
            .name("world-sync-fetch".into())
            .spawn(move || {
                let r = me.materialize(&rel2).map_err(|e| e.to_string());
                me.inflight.lock().unwrap().remove(&rel2);
                *w2.0.lock().unwrap() = Some(r);
                w2.1.notify_all();
            })
            .ok();
        Some(w)
    }

    /// Hook: the game is about to open this region file. Blocks until it's up to date: never let the game
    /// generate new terrain over a region it couldn't download.
    pub fn region_opened(self: &Arc<Self>, file: &Path) {
        if self.seen.lock().unwrap().contains(file) {
            return; // the game reopens region files for every chunk: stay cheap
        }
        let Ok(rel) = file.strip_prefix(&self.dir) else { return };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let mut attempt = 0u64;
        while let Some(w) = self.fetch_async(&rel) {
            let mut g = w.0.lock().unwrap();
            while g.is_none() {
                g = w.1.wait(g).unwrap();
            }
            if let Some(Err(e)) = g.as_ref() {
                (self.log)(&format!("can't download {rel}: {e} (retrying)"));
                drop(g);
                std::thread::sleep(Duration::from_secs((2 + attempt * 2).min(30)));
                attempt += 1;
            }
        }
        self.seen.lock().unwrap().insert(file.to_owned());
        // neighbours in the background
        let parts: Vec<&str> = rel.split('/').collect();
        if parts.len() == 5 && parts[0] == "dimensions" {
            let n: Vec<&str> = parts[4].split('.').collect();
            if let (Some(Ok(x)), Some(Ok(z))) = (n.get(1).map(|v| v.parse::<i32>()), n.get(2).map(|v| v.parse::<i32>())) {
                self.prefetch_around(&format!("{}:{}", parts[1], parts[2]), x, z);
            }
        }
    }

    pub fn prefetch_around(self: &Arc<Self>, dim: &str, rx: i32, rz: i32) {
        let (ns, name) = dim.split_once(':').unwrap_or(("minecraft", dim));
        for kind in ["region", "entities", "poi"] {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let rel = format!("dimensions/{ns}/{name}/{kind}/r.{}.{}.mca", rx + dx, rz + dz);
                    let _ = self.fetch_async(&rel);
                }
            }
        }
    }

    // --- push
    fn scan(&self, st: &mut State, base: &HashMap<String, Entry>) -> Res<HashMap<String, Entry>> {
        let mut out = HashMap::new();
        let mut seen = HashSet::new();
        let mut stack = vec![self.dir.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let full = e.path();
                let rel = full.strip_prefix(&self.dir).unwrap().to_string_lossy().replace('\\', "/");
                if excluded(&rel) {
                    continue;
                }
                let Ok(md) = e.metadata() else { continue };
                if md.is_dir() {
                    stack.push(full);
                    continue;
                }
                if !md.is_file() {
                    continue;
                }
                seen.insert(rel.clone());
                let (size, mt) = (md.len() as i64, mtime_ns(&md));
                let s = st.files.get(&rel).cloned();
                let same = s.as_ref().is_some_and(|s| s.size == size && s.mtime == mt);
                if let Some(s) = &s {
                    if let Some(w) = &s.wanted {
                        if same {
                            let sz = base.get(&rel).map(|e| e.size).unwrap_or(size.max(0) as u64);
                            out.insert(rel, Entry { size: sz, hashes: w.clone() });
                            continue;
                        }
                        (self.log)(&format!("warning: {rel} changed before it was downloaded; keeping this device's copy"));
                    }
                }
                let hashes = if same { s.unwrap().have } else { hash_file(&full)? };
                st.files.insert(rel.clone(), St { size, mtime: mt, have: hashes.clone(), wanted: None });
                out.insert(rel, Entry { size: size as u64, hashes });
            }
        }
        let keys: Vec<String> = st.files.keys().cloned().collect();
        for p in keys {
            if seen.contains(&p) {
                continue;
            }
            let s = st.files[&p].clone();
            match (&s.wanted, s.size) {
                (Some(w), -1) => {
                    let sz = base.get(&p).map(|e| e.size).unwrap_or(0);
                    out.insert(p, Entry { size: sz, hashes: w.clone() });
                }
                _ => {
                    st.files.remove(&p);
                }
            }
        }
        Ok(out)
    }

    /// Upload this session. Returns the new snapshot id (None = nothing changed).
    pub fn push(&self, pos: &[(String, i32, i32)], keep_lock: bool, kind: Option<&str>) -> Res<Option<String>> {
        let result = {
            let (sid, etag) = self.head()?;
            let base = match &sid {
                Some(s) => self.manifest(s)?.files,
                None => HashMap::new(),
            };
            let mut st = self.st.lock().unwrap();
            let files = self.scan(&mut st, &base)?;
            let have: HashSet<&String> = base.values().flat_map(|e| e.hashes.iter()).collect();
            let mut todo: Vec<(String, String, usize)> = Vec::new();
            let mut queued = HashSet::new();
            for (p, e) in &files {
                for (i, h) in e.hashes.iter().enumerate() {
                    if !have.contains(h) && queued.insert(h.clone()) {
                        todo.push((h.clone(), p.clone(), i));
                    }
                }
            }
            // 4 uploads at a time
            let chunks: Vec<Vec<(String, String, usize)>> = {
                let mut c: Vec<Vec<_>> = vec![Vec::new(); 4];
                for (i, t) in todo.iter().enumerate() {
                    c[i % 4].push(t.clone());
                }
                c
            };
            let errors: Mutex<Vec<String>> = Mutex::new(Vec::new());
            let sent = std::sync::atomic::AtomicU64::new(0);
            std::thread::scope(|s| {
                for c in &chunks {
                    let errors = &errors;
                    let sent = &sent;
                    s.spawn(move || {
                        for (h, p, i) in c {
                            let mut attempt = 0;
                            loop {
                                let r = read_block(&self.dir.join(p), *i).and_then(|b| {
                                    sent.fetch_add(b.len() as u64, Ordering::Relaxed);
                                    self.dav.put(&format!("{}blocks/{h}", self.r), &b, None, false, &[200, 201, 204])
                                });
                                match r {
                                    Ok(_) => break,
                                    Err(Error::Net(_)) | Err(Error::Http(500..=599 | 423 | 429, _)) if attempt < 8 => {
                                        std::thread::sleep(Duration::from_secs(1 << attempt));
                                        attempt += 1;
                                    }
                                    Err(e) => {
                                        errors.lock().unwrap().push(e.to_string());
                                        return;
                                    }
                                }
                            }
                        }
                    });
                }
            });
            if let Some(e) = errors.into_inner().unwrap().into_iter().next() {
                return Err(Error::Sync(format!("upload failed: {e}")));
            }
            let lost = self.lost_lock.load(Ordering::SeqCst);
            let conflict = (sid.is_some() && st.base != "-" && sid.as_deref() != Some(st.base.as_str())) || lost;
            let id = format!("{}-{}-{}", stamp(), self.device, rand_hex(4));
            let parent = if conflict { st.base.clone() } else { sid.clone().unwrap_or_else(|| "-".into()) };
            let mut head = vec![
                ("id", id.clone()),
                ("parent", parent),
                ("device", self.device.clone()),
                ("time", (now() as i64).to_string()),
            ];
            if conflict || kind.is_some() {
                head.push(("kind", kind.unwrap_or("conflict").to_owned()));
            }
            let result = if files == base && !conflict && kind.is_none() && sid.is_some() {
                None
            } else {
                let text = write_manifest(&head, pos, &files);
                self.dav.put(&format!("{}snapshots/{id}.tsv", self.r), text.as_bytes(), None, false, &[200, 201, 204])?;
                if conflict {
                    (self.log)(&format!("This world changed on another device: your session was kept as copy {id}"));
                } else {
                    let r = self.dav.put(&format!("{}HEAD", self.r), format!("{id}\n").as_bytes(), etag.as_deref(), etag.is_none(), &[200, 201, 204, 412])?;
                    if r.status == 412 {
                        return Err(Error::Sync("HEAD changed during upload; try again".into()));
                    }
                    st.base = id.clone();
                    log::info!("World Sync: uploaded {} as {id}", human(sent.load(Ordering::Relaxed)));
                }
                Some(id)
            };
            st.dirty = false;
            self.save_state(&st)?;
            result
        };
        if !keep_lock {
            self.release_lock()?;
        }
        Ok(result)
    }
}

// ---------------- Horizon glue ----------------
// Config: <game dir>/config/world_sync.json, the Fabric mod's format:
//   {"server": "https://cloud.example", "user": "", "password": "", "device": "iPhone", "worlds": {"Main": "Main"}}
// `worlds` maps a folder in saves/ to the world's name on Nextcloud. No password yet: Play starts a Nextcloud login.

pub enum OpenError {
    /// Show this and stay on the menu.
    Message(String),
    /// Open this page in the browser, then show the message.
    Login(String, String),
}

#[derive(Default, Clone)]
struct Config {
    server: String,
    user: String,
    password: String,
    device: String,
    worlds: Vec<(String, String)>,
}

fn game_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

fn config_file() -> PathBuf {
    game_dir().join("config").join("world_sync.json")
}

fn load_config() -> Option<Config> {
    let text = fs::read_to_string(config_file()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
    let mut c = Config { server: s("server"), user: s("user"), password: s("password"), device: s("device"), worlds: Vec::new() };
    if let Some(w) = v.get("worlds").and_then(|w| w.as_object()) {
        for (k, val) in w {
            if let Some(name) = val.as_str() {
                c.worlds.push((k.clone(), name.to_owned()));
            }
        }
    }
    if c.device.is_empty() {
        c.device = if cfg!(target_os = "ios") { "iPhone".into() } else { "Horizon".into() };
    }
    c.device.retain(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    (!c.server.is_empty()).then_some(c)
}

fn save_login(user: &str, password: &str) {
    let path = config_file();
    let mut v: serde_json::Value =
        fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
    v["user"] = user.into();
    v["password"] = password.into();
    let _ = fs::write(&path, serde_json::to_string_pretty(&v).unwrap_or_default());
}

fn saves_dir() -> PathBuf {
    game_dir().join("saves")
}

fn world_for(c: &Config, folder: &str) -> Option<Arc<World>> {
    let name = c.worlds.iter().find(|(f, _)| f == folder)?.1.clone();
    let base = format!("{}/remote.php/dav/files/{}", c.server.trim_end_matches('/'), quote(&c.user));
    let dav = Dav::new(&base, &c.user, &c.password);
    Some(World::new(dav, &name, &saves_dir().join(folder), &c.device, Box::new(|m| log::info!("World Sync: {m}"))))
}

static ACTIVE: Mutex<Option<Arc<World>>> = Mutex::new(None);
/// The last world refused because another device holds it: Play again within a minute takes it over.
static REFUSED: Mutex<Option<(String, f64)>> = Mutex::new(None);
static LOGIN: Mutex<bool> = Mutex::new(false);

/// Hook (title screen): synced worlds that aren't on this device yet get their small files, so they're in the list.
pub fn bootstrap_all() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        std::thread::spawn(|| {
            let file = config_file();
            if !file.exists() {
                // a template to fill in (Files app on iPhone): server + which saves/ folders to sync
                let _ = fs::create_dir_all(file.parent().unwrap());
                let _ = fs::write(&file, "{\n  \"server\": \"\",\n  \"device\": \"\",\n  \"worlds\": {}\n}\n");
            }
            let Some(c) = load_config() else { return };
            if c.password.is_empty() {
                return;
            }
            for (folder, _) in &c.worlds {
                if saves_dir().join(folder).join("level.dat").exists() {
                    continue;
                }
                if let Some(w) = world_for(&c, folder) {
                    match w.bootstrap() {
                        Ok(true) => log::info!("World Sync: {folder} is ready to play"),
                        Ok(false) => {}
                        Err(e) => log::warn!("World Sync: bootstrap {folder}: {e}"),
                    }
                }
            }
        });
    });
}

fn start_login(c: &Config) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
    let r = agent
        .post(&format!("{}/index.php/login/v2", c.server.trim_end_matches('/')))
        .set("User-Agent", "World Sync (Horizon)")
        .call()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_reader(r.into_reader()).map_err(|e| e.to_string())?;
    let login = v["login"].as_str().ok_or("no login link")?.to_owned();
    let endpoint = v["poll"]["endpoint"].as_str().ok_or("no poll endpoint")?.to_owned();
    let token = v["poll"]["token"].as_str().ok_or("no poll token")?.to_owned();
    let mut busy = LOGIN.lock().unwrap();
    if !*busy {
        *busy = true;
        std::thread::spawn(move || {
            for _ in 0..240 {
                std::thread::sleep(Duration::from_secs(5));
                if let Ok(r) = agent.post(&endpoint).send_form(&[("token", &token)]) {
                    if let Ok(v) = serde_json::from_reader::<_, serde_json::Value>(r.into_reader()) {
                        if let (Some(u), Some(p)) = (v["loginName"].as_str(), v["appPassword"].as_str()) {
                            save_login(u, p);
                            log::info!("World Sync: logged in to Nextcloud as {u}");
                            break;
                        }
                    }
                }
            }
            *LOGIN.lock().unwrap() = false;
        });
    }
    Ok(login)
}

/// Hook (before the game opens a world folder): take the world's lock and bring it up to date.
/// Ok = let the game open it (also for worlds that aren't synced).
pub fn open(folder: &str) -> Result<(), OpenError> {
    let Some(c) = load_config() else { return Ok(()) };
    if !c.worlds.iter().any(|(f, _)| f == folder) {
        return Ok(());
    }
    if c.password.is_empty() {
        if *LOGIN.lock().unwrap() {
            return Err(OpenError::Message("World Sync: finish the Nextcloud login in the browser, then tap Play again.".into()));
        }
        return match start_login(&c) {
            Ok(url) => Err(OpenError::Login(url, "World Sync: log in to Nextcloud in the browser, then tap Play again.".into())),
            Err(e) => Err(OpenError::Message(format!("World Sync: can't start the Nextcloud login ({e})"))),
        };
    }
    if let Some(old) = ACTIVE.lock().unwrap().take() {
        let _ = old.release_lock();
    }
    let w = world_for(&c, folder).unwrap();
    let force = {
        let r = REFUSED.lock().unwrap();
        r.as_ref().is_some_and(|(f, t)| f == folder && now() - t < 60.0)
    };
    let started = now();
    match w.open(force) {
        Ok(pos) => {
            *REFUSED.lock().unwrap() = None;
            for (dim, x, z) in pos {
                w.prefetch_around(&dim, x.div_euclid(512), z.div_euclid(512));
            }
            log::info!("World Sync: {folder} ready ({:.1} s)", now() - started);
            *ACTIVE.lock().unwrap() = Some(w);
            Ok(())
        }
        Err(Error::Locked { device, age }) => {
            *REFUSED.lock().unwrap() = Some((folder.to_owned(), now()));
            let what = Error::Locked { device, age }.to_string();
            Err(OpenError::Message(format!(
                "World Sync: {what}.\nTap Play again to take it over anyway (their unsaved session becomes a separate copy)."
            )))
        }
        Err(e) => Err(OpenError::Message(format!("World Sync: {e}\nNothing was changed; try again."))),
    }
}

/// Hook (the game is about to open a region file): download it first if it's still on the server only.
pub fn region(file: &Path) {
    let w = ACTIVE.lock().unwrap().clone();
    if let Some(w) = w {
        if file.starts_with(&w.dir) {
            w.region_opened(file);
        }
    }
}

/// Hook (the single-player server finished its final save, on its own thread): upload the session now, while
/// "Saving world" still shows, so it's done before the app quits. On failure it stays marked dirty and the next open
/// of this world uploads it first.
pub fn closed() {
    let Some(w) = ACTIVE.lock().unwrap().take() else { return };
    for attempt in 0..2 {
        match w.push(&[], false, None) {
            Ok(_) => return,
            Err(e) if attempt == 0 => {
                log::warn!("World Sync: upload failed ({e}), retrying");
                std::thread::sleep(Duration::from_secs(3));
            }
            Err(e) => log::error!("World Sync: upload failed ({e}); it will be uploaded the next time you open the world"),
        }
    }
    w.stop_beat();
}
