//! The launcher's **Modrinth** filter (Get mods): resource packs and shader packs searched
//! on modrinth.com, installed with one tap into the game folder's `resourcepacks/` or
//! `shaderpacks/` (turned on in Options › Resource Packs or Shader Packs, as any other).
//!
//! Search: the API's `/v2/search` (most downloaded first, or by relevance to the words).
//! Install: the project's versions, the newest that lists this game's version, else the newest
//! of all; its primary file. Installed ones are remembered in `modrinth.txt` beside the packs
//! (`<project id>:<file>`), so the list says Installed.
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const API: &str = "https://api.modrinth.com/v2";
const INDEX: &str = "modrinth.txt";
/// The game version packs are picked for first.
pub const GAME_VERSION: &str = "26.3";
/// Results per page the finder offers (the API gives at most 100).
pub const PAGE_SIZES: [usize; 3] = [20, 50, 100];
/// The side of a decoded icon (the pack icon slots' size).
pub const ICON_SIZE: u32 = crate::hud::PACK_ICON_SIZE;
/// Icons downloading at once.
const ICON_JOBS: usize = 6;
/// Icons kept; past this the cache starts over (they download again when shown).
const ICON_CACHE: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PackKind {
    Resource,
    Shader,
}

impl PackKind {
    fn facet(self) -> &'static str {
        match self {
            Self::Resource => "resourcepack",
            Self::Shader => "shader",
        }
    }
    pub fn folder(self) -> &'static str {
        match self {
            Self::Resource => "resourcepacks",
            Self::Shader => "shaderpacks",
        }
    }
    /// Modrinth's groups (its tags) for this kind, by their heading:
    /// `/v2/tag/category`, as the site's filter sidebar shows them.
    pub fn groups(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::Resource => &[
                (
                    "Categories",
                    &[
                        "vanilla-like", "realistic", "simplistic", "themed", "tweaks", "utility",
                        "combat", "decoration", "cursed", "modded",
                    ],
                ),
                (
                    "Features",
                    &[
                        "blocks", "items", "entities", "equipment", "environment", "gui", "fonts",
                        "audio", "models", "core-shaders", "locale",
                    ],
                ),
                ("Resolution", &["8x-", "16x", "32x", "48x", "64x", "128x", "256x", "512x+"]),
            ],
            Self::Shader => &[
                (
                    "Categories",
                    &["vanilla-like", "semi-realistic", "realistic", "fantasy", "cartoon", "cursed"],
                ),
                (
                    "Features",
                    &[
                        "shadows", "reflections", "atmosphere", "bloom", "foliage", "colored-lighting",
                        "pbr", "path-tracing",
                    ],
                ),
                ("Performance", &["potato", "low", "medium", "high", "screenshot"]),
            ],
        }
    }
}

/// A group's (tag's) name as the site shows it.
pub fn group_label(tag: &str) -> String {
    match tag {
        "8x-" => "8x or less".into(),
        "512x+" => "512x or more".into(),
        "gui" => "GUI".into(),
        "pbr" => "PBR".into(),
        "potato" => "Potato PC".into(),
        "screenshot" => "Screenshots".into(),
        _ => {
            // "colored-lighting" → "Colored lighting"; "vanilla-like" keeps its hyphen.
            let words = if tag.ends_with("-like") || tag.starts_with("semi-") { tag.to_owned() } else { tag.replace('-', " ") };
            let mut c = words.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
    }
}

/// How results are ordered (the API's `index`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// Best match for the words; with no words, the most downloaded.
    #[default]
    Relevance,
    Downloads,
    Follows,
    Newest,
    Updated,
}

impl Sort {
    pub const ALL: [Sort; 5] = [Sort::Relevance, Sort::Downloads, Sort::Follows, Sort::Newest, Sort::Updated];
    pub fn label(self) -> &'static str {
        match self {
            Sort::Relevance => "Best match",
            Sort::Downloads => "Downloads",
            Sort::Follows => "Follows",
            Sort::Newest => "Newest",
            Sort::Updated => "Updated",
        }
    }
    fn index(self, has_words: bool) -> &'static str {
        match self {
            Sort::Relevance if has_words => "relevance",
            Sort::Relevance | Sort::Downloads => "downloads",
            Sort::Follows => "follows",
            Sort::Newest => "newest",
            Sort::Updated => "updated",
        }
    }
}

/// One search: the words, the order, the groups every result must be in, and the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub kind: PackKind,
    pub text: String,
    pub sort: Sort,
    /// Tags (see [`PackKind::groups`]); a result has all of them.
    pub groups: Vec<String>,
    /// Only packs that list [`GAME_VERSION`].
    pub this_version: bool,
    /// From 0.
    pub page: usize,
    pub per_page: usize,
}

impl Query {
    pub fn new(kind: PackKind) -> Self {
        Self {
            kind,
            text: String::new(),
            sort: Sort::default(),
            groups: Vec::new(),
            this_version: false,
            page: 0,
            per_page: PAGE_SIZES[0],
        }
    }
    /// Pages for `total` results (at least 1).
    pub fn pages(&self, total: usize) -> usize {
        total.div_ceil(self.per_page.max(1)).max(1)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub follows: u64,
    pub icon_url: Option<String>,
    /// RFC 3339.
    pub updated: String,
    /// Its groups (tags), as the site lists them on the card.
    pub groups: Vec<String>,
    /// Game versions it lists.
    pub versions: Vec<String>,
}

impl Project {
    pub fn for_this_version(&self) -> bool {
        self.versions.iter().any(|v| v == GAME_VERSION)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Search {
    #[default]
    Idle,
    Loading(Query),
    Done { query: Query, projects: Vec<Project>, total: usize },
    Failed { query: Query, error: String },
}

impl Search {
    /// The search this state is for.
    pub fn of(&self) -> Option<&Query> {
        match self {
            Search::Idle => None,
            Search::Loading(query) | Search::Done { query, .. } | Search::Failed { query, .. } => Some(query),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Working,
    Done(String),
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum Icon {
    Loading,
    /// [`ICON_SIZE`] square RGBA.
    Ready(Arc<[u8]>),
    Failed,
}

#[derive(Default)]
pub struct State {
    pub search: Search,
    /// Installs by project id.
    pub jobs: HashMap<String, Job>,
    /// Icons by URL.
    pub icons: HashMap<String, Icon>,
}

pub type Shared = Arc<Mutex<State>>;

/// Percent-encodes `s` for a URL query value.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn search_url(q: &Query) -> String {
    let mut facets = vec![format!("[\"project_type:{}\"]", q.kind.facet())];
    facets.extend(q.groups.iter().map(|g| format!("[\"categories:{g}\"]")));
    if q.this_version {
        facets.push(format!("[\"versions:{GAME_VERSION}\"]"));
    }
    let text = q.text.trim();
    let limit = q.per_page.clamp(1, 100);
    format!(
        "{API}/search?query={}&facets={}&index={}&offset={}&limit={limit}",
        encode(text),
        encode(&format!("[{}]", facets.join(","))),
        q.sort.index(!text.is_empty()),
        q.page * limit,
    )
}

/// The results and how many there are in all.
pub fn parse_search(json: &str) -> Result<(Vec<Project>, usize), String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let hits = v["hits"].as_array().ok_or("Modrinth sent no results")?;
    let strings = |v: &serde_json::Value| -> Vec<String> {
        v.as_array()
            .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect())
            .unwrap_or_default()
    };
    let projects: Vec<Project> = hits
        .iter()
        .filter_map(|h| {
            let mut groups = strings(&h["display_categories"]);
            if groups.is_empty() {
                groups = strings(&h["categories"]);
            }
            Some(Project {
                id: h["project_id"].as_str()?.to_owned(),
                title: h["title"].as_str()?.to_owned(),
                description: h["description"].as_str().unwrap_or("").to_owned(),
                author: h["author"].as_str().unwrap_or("").to_owned(),
                downloads: h["downloads"].as_u64().unwrap_or(0),
                follows: h["follows"].as_u64().unwrap_or(0),
                icon_url: h["icon_url"].as_str().filter(|u| u.starts_with("https://")).map(str::to_owned),
                updated: h["date_modified"].as_str().unwrap_or("").to_owned(),
                groups,
                versions: strings(&h["versions"]),
            })
        })
        .collect();
    let total = v["total_hits"].as_u64().map_or(projects.len(), |n| n as usize);
    Ok((projects, total))
}

/// 1234 → "1.2k", as the site rounds counts.
pub fn short_count(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 10_000 => format!("{:.0}k", n as f64 / 1e3),
        n if n >= 1_000 => format!("{:.1}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// How long ago an RFC 3339 time was, in words ("3 days ago"); empty when it doesn't parse.
pub fn ago(time: &str) -> String {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(time) else {
        return String::new();
    };
    let days = (chrono::Utc::now() - then.with_timezone(&chrono::Utc)).num_days().max(0);
    let (n, unit) = match days {
        0 => return "today".into(),
        1..=29 => (days, "day"),
        30..=364 => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// A downloaded icon (PNG, WebP or GIF, the first frame) as [`ICON_SIZE`] square RGBA,
/// each texel the mean of the source texels it covers.
pub fn decode_icon(bytes: &[u8]) -> Option<Arc<[u8]>> {
    let (w, h, rgba) = if bytes.starts_with(b"\x89PNG") {
        crate::hud::decode_bytes(bytes).ok()?
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
        d.set_memory_limit(64 << 20);
        let (w, h) = d.dimensions();
        let mut buf = vec![0; d.output_buffer_size()?];
        d.read_image(&mut buf).ok()?;
        let rgba = if d.has_alpha() {
            buf
        } else {
            buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()
        };
        (w, h, rgba)
    } else if bytes.starts_with(b"GIF8") {
        let mut o = gif::DecodeOptions::new();
        o.set_color_output(gif::ColorOutput::RGBA);
        let mut d = o.read_info(std::io::Cursor::new(bytes)).ok()?;
        let (w, h) = (u32::from(d.width()), u32::from(d.height()));
        let f = d.read_next_frame().ok()??;
        // The first frame, placed on a clear canvas.
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..u32::from(f.height) {
            for x in 0..u32::from(f.width) {
                let (cx, cy) = (x + u32::from(f.left), y + u32::from(f.top));
                if cx < w && cy < h {
                    let src = ((y * u32::from(f.width) + x) * 4) as usize;
                    let dst = ((cy * w + cx) * 4) as usize;
                    rgba[dst..dst + 4].copy_from_slice(f.buffer.get(src..src + 4)?);
                }
            }
        }
        (w, h, rgba)
    } else {
        return None;
    };
    if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
        return None;
    }
    let size = ICON_SIZE as u64;
    let (w64, h64) = (u64::from(w), u64::from(h));
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for ty in 0..size {
        let (y0, y1) = (ty * h64 / size, ((ty + 1) * h64 / size).max(ty * h64 / size + 1).min(h64));
        for tx in 0..size {
            let (x0, x1) = (tx * w64 / size, ((tx + 1) * w64 / size).max(tx * w64 / size + 1).min(w64));
            // Alpha-weighted, so clear texels don't darken the edges.
            let (mut sum, mut alpha, mut n) = ([0u64; 3], 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let at = ((y * w64 + x) * 4) as usize;
                    let a = u64::from(rgba[at + 3]);
                    for c in 0..3 {
                        sum[c] += u64::from(rgba[at + c]) * a;
                    }
                    alpha += a;
                    n += 1;
                }
            }
            let c = |i: usize| if alpha == 0 { 0 } else { (sum[i] / alpha) as u8 };
            out.extend_from_slice(&[c(0), c(1), c(2), (alpha / n.max(1)) as u8]);
        }
    }
    Some(out.into())
}

/// The file to get from a project's versions (newest first, as the API lists them): the
/// newest for [`GAME_VERSION`], else the newest. (url, file name)
pub fn pick_file(json: &str) -> Result<(String, String), String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let versions = v.as_array().ok_or("no versions")?;
    let for_game = |ver: &&serde_json::Value| {
        ver["game_versions"]
            .as_array()
            .is_some_and(|g| g.iter().any(|g| g.as_str() == Some(GAME_VERSION)))
    };
    let version = versions
        .iter()
        .find(for_game)
        .or_else(|| versions.first())
        .ok_or("this pack has no files")?;
    let files = version["files"].as_array().ok_or("this pack has no files")?;
    let file = files
        .iter()
        .find(|f| f["primary"].as_bool() == Some(true))
        .or_else(|| files.first())
        .ok_or("this pack has no files")?;
    let url = file["url"].as_str().ok_or("no download link")?.to_owned();
    let name = file["filename"].as_str().ok_or("no file name")?.to_owned();
    // A file name from the network: no folders.
    let name = Path::new(&name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !n.is_empty())
        .ok_or("bad file name")?;
    Ok((url, name))
}

fn agent() -> ureq::Agent {
    let version = horizon_ios::app_version().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(30))
        .user_agent(&format!("Horizon/{version} (github.com/LeSinclair/horizon-ios)"))
        .build()
}

fn get_text(url: &str) -> Result<String, String> {
    let response = agent().get(url).call().map_err(describe)?;
    let mut text = String::new();
    response
        .into_reader()
        .take(8 << 20)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

fn describe(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("Modrinth answered {code}"),
        ureq::Error::Transport(_) => "no connection".to_owned(),
    }
}

/// Search in the background (a newer search replaces the state when it ends).
pub fn search(state: &Shared, query: &Query) {
    let mut query = query.clone();
    query.text = query.text.trim().to_owned();
    state.lock().unwrap_or_else(|e| e.into_inner()).search = Search::Loading(query.clone());
    let shared = state.clone();
    let _ = std::thread::Builder::new().name("modrinth-search".into()).spawn(move || {
        let result = get_text(&search_url(&query)).and_then(|json| parse_search(&json));
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        // Only if this is still the search asked for.
        if s.search.of() != Some(&query) {
            return;
        }
        s.search = match result {
            Ok((projects, total)) => Search::Done { query, projects, total },
            Err(error) => Search::Failed { query, error },
        };
    });
}

/// The icon at `url` once it's here; the first ask starts its download (a few at a time,
/// so the rest are asked again on a later frame).
pub fn icon(state: &Shared, url: &str) -> Option<Arc<[u8]>> {
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    match s.icons.get(url) {
        Some(Icon::Ready(rgba)) => return Some(rgba.clone()),
        Some(_) => return None,
        None => {}
    }
    if s.icons.values().filter(|i| matches!(i, Icon::Loading)).count() >= ICON_JOBS {
        return None;
    }
    if s.icons.len() >= ICON_CACHE {
        s.icons.retain(|_, i| matches!(i, Icon::Loading));
    }
    s.icons.insert(url.to_owned(), Icon::Loading);
    drop(s);
    let (shared, url) = (state.clone(), url.to_owned());
    let _ = std::thread::Builder::new().name("modrinth-icon".into()).spawn(move || {
        let icon = (|| {
            let response = agent().get(&url).call().ok()?;
            let mut bytes = Vec::new();
            response.into_reader().take(4 << 20).read_to_end(&mut bytes).ok()?;
            decode_icon(&bytes)
        })();
        shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .icons
            .insert(url, icon.map_or(Icon::Failed, Icon::Ready));
    });
    None
}

/// The packs installed from Modrinth into `dir`: project id → file name.
pub fn installed(dir: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(dir.join(INDEX))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (id, file) = l.split_once(':')?;
            dir.join(file).exists().then(|| (id.to_owned(), file.to_owned()))
        })
        .collect()
}

fn remember(dir: &Path, id: &str, file: &str) {
    let mut all = installed(dir);
    all.insert(id.to_owned(), file.to_owned());
    let mut text: Vec<String> = all.into_iter().map(|(i, f)| format!("{i}:{f}")).collect();
    text.sort();
    let _ = std::fs::write(dir.join(INDEX), text.join("\n") + "\n");
}

/// Install project `id` into `dir` in the background.
pub fn install(state: &Shared, id: &str, dir: PathBuf) {
    let id = id.to_owned();
    state.lock().unwrap_or_else(|e| e.into_inner()).jobs.insert(id.clone(), Job::Working);
    let shared = state.clone();
    let _ = std::thread::Builder::new().name("modrinth-get".into()).spawn(move || {
        let result = (|| -> Result<String, String> {
            let json = get_text(&format!("{API}/project/{}/version", encode(&id)))?;
            let (url, name) = pick_file(&json)?;
            let response = agent().get(&url).call().map_err(describe)?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let partial = dir.join(format!(".{name}.part"));
            let mut out = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
            std::io::copy(&mut response.into_reader().take(512 << 20), &mut out).map_err(|e| e.to_string())?;
            drop(out);
            std::fs::rename(&partial, dir.join(&name)).map_err(|e| e.to_string())?;
            remember(&dir, &id, &name);
            Ok(name)
        })();
        let job = match result {
            Ok(name) => Job::Done(name),
            Err(e) => {
                log::warn!("modrinth {id}: {e}");
                Job::Failed(e)
            }
        };
        shared.lock().unwrap_or_else(|e| e.into_inner()).jobs.insert(id, job);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_urls_encode_the_query() {
        let mut q = Query::new(PackKind::Shader);
        q.text = " soft shadows ".into();
        let url = search_url(&q);
        assert!(url.contains("query=soft%20shadows"));
        assert!(url.contains("index=relevance"));
        assert!(url.contains("project_type%3Ashader"));
        assert!(url.contains("offset=0&limit=20"));
        assert!(search_url(&Query::new(PackKind::Resource)).contains("index=downloads"));
        q.sort = Sort::Updated;
        q.groups = vec!["pbr".into()];
        q.this_version = true;
        q.page = 2;
        q.per_page = 50;
        let url = search_url(&q);
        assert!(url.contains("index=updated"));
        assert!(url.contains("offset=100&limit=50"));
        assert!(url.contains("categories%3Apbr"));
        assert!(url.contains("versions%3A26.3"));
        assert_eq!(q.pages(101), 3);
        assert_eq!(q.pages(0), 1);
    }

    #[test]
    fn labels_and_counts() {
        assert_eq!(group_label("vanilla-like"), "Vanilla-like");
        assert_eq!(group_label("512x+"), "512x or more");
        assert_eq!(short_count(1_234), "1.2k");
        assert_eq!(group_label("colored-lighting"), "Colored lighting");
        assert_eq!(short_count(45_600), "46k");
        assert_eq!(short_count(2_500_000), "2.5M");
        assert_eq!(ago("not a date"), "");
        assert_eq!(ago(&chrono::Utc::now().to_rfc3339()), "today");
    }

    #[test]
    fn icons_shrink_to_the_slot() {
        // A 2x2 PNG: red, green / blue, clear.
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 2, 2);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 0]).unwrap();
        }
        let icon = decode_icon(&png).unwrap();
        assert_eq!(icon.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(&icon[..4], &[255, 0, 0, 255]);
        let last = icon.len() - 4;
        assert_eq!(icon[last + 3], 0);
        assert!(decode_icon(b"not an image").is_none());
    }

    #[test]
    fn reads_search_results() {
        let json = r#"{"hits":[{"project_id":"abc","title":"Fresh","description":"Nice","downloads":42},
            {"title":"no id"}]}"#;
        let (p, total) = parse_search(json).unwrap();
        assert_eq!(total, 1);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].id, "abc");
        assert_eq!(p[0].downloads, 42);
    }

    #[test]
    fn picks_the_file_for_this_game_version() {
        let json = r#"[
            {"game_versions":["26.4"],"files":[{"url":"https://x/new.zip","filename":"new.zip","primary":true}]},
            {"game_versions":["26.3","26.2"],"files":[{"url":"https://x/extra.zip","filename":"extra.zip","primary":false},
                                                      {"url":"https://x/ok.zip","filename":"ok.zip","primary":true}]}]"#;
        assert_eq!(pick_file(json).unwrap(), ("https://x/ok.zip".into(), "ok.zip".into()));
        let other = r#"[{"game_versions":["1.21"],"files":[{"url":"https://x/a.zip","filename":"../a.zip"}]}]"#;
        assert_eq!(pick_file(other).unwrap().1, "a.zip");
    }

    #[test]
    fn remembers_installed_packs() {
        let dir = std::env::temp_dir().join(format!("horizon-modrinth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("p.zip"), "x").unwrap();
        remember(&dir, "abc", "p.zip");
        remember(&dir, "gone", "missing.zip");
        let i = installed(&dir);
        assert_eq!(i.get("abc").map(String::as_str), Some("p.zip"));
        assert!(!i.contains_key("gone"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
