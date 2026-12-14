//! The mod compiler: a server (`horizon-compiler`, on the LAN) that builds this app with the
//! native mods on the wish list (`native-mods.json`) on GitHub's Macs and hands back the .ipa.
//!
//! `POST /build {"queue": [...]}` starts (or finds) a job, `GET /jobs/<job>` tells how far it is,
//! `GET /ipa/<job>.ipa` is the app. The same wish list gives the same job, so asking again resumes.

use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::launcher::QueuedNative;

/// Where the compiler listens unless the player typed another address.
pub const DEFAULT_ADDRESS: &str = "192.168.1.162:26840";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    /// Asked, building, or downloading the finished app.
    Working,
    /// The .ipa is downloaded here.
    Ready(PathBuf),
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub stage: Stage,
    pub job: Option<String>,
    pub message: String,
    /// Wished mods that didn't apply to this build.
    pub left_out: Vec<String>,
}

pub type Shared = Arc<Mutex<Status>>;

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(120))
        .user_agent(&format!("Horizon/{} (mod compiler)", env!("CARGO_PKG_VERSION")))
        .build()
}

/// `host:port` (or a full http address) as `http://host:port`.
pub fn base(address: &str) -> String {
    let a = address.trim().trim_end_matches('/');
    if a.starts_with("http://") || a.starts_with("https://") {
        a.to_owned()
    } else {
        format!("http://{a}")
    }
}

fn json(result: Result<ureq::Response, ureq::Error>) -> Result<serde_json::Value, String> {
    let response = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let why = r
                .into_string()
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("the compiler answered {code}"));
            return Err(why);
        }
        Err(ureq::Error::Transport(t)) => return Err(format!("can't reach the compiler: {t}")),
    };
    let text = response.into_string().map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn take(status: &Shared, v: &serde_json::Value) -> String {
    let mut s = status.lock().unwrap();
    if let Some(job) = v["job"].as_str() {
        s.job = Some(job.to_owned());
    }
    if let Some(m) = v["message"].as_str() {
        s.message = m.to_owned();
    }
    if let Some(list) = v["left_out"].as_array() {
        s.left_out = list.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect();
    }
    v["state"].as_str().unwrap_or("").to_owned()
}

/// Ask for a build of `queue` and follow it to the downloaded .ipa (in a thread).
pub fn build(status: &Shared, address: &str, queue: Vec<QueuedNative>, store: PathBuf) {
    {
        let mut s = status.lock().unwrap();
        if s.stage == Stage::Working {
            return;
        }
        *s = Status { stage: Stage::Working, message: "Asking the compiler…".into(), ..Default::default() };
    }
    let status = status.clone();
    let base = base(address);
    std::thread::spawn(move || {
        let result = run(&status, &base, &queue, &store);
        let mut s = status.lock().unwrap();
        match result {
            Ok(path) => {
                s.stage = Stage::Ready(path);
                s.message = "Ready: tap Install".into();
            }
            Err(e) => {
                s.stage = Stage::Failed;
                s.message = e;
            }
        }
    });
}

fn run(status: &Shared, base: &str, queue: &[QueuedNative], store: &PathBuf) -> Result<PathBuf, String> {
    let body = serde_json::json!({ "queue": queue }).to_string();
    let v = json(
        agent()
            .post(&format!("{base}/build"))
            .set("Content-Type", "application/json")
            .send_string(&body),
    )?;
    let mut state = take(status, &v);
    let job = status.lock().unwrap().job.clone().ok_or("the compiler gave no job")?;
    // About 25 minutes on GitHub; give it two hours, and ride out a few dropped polls.
    let mut misses = 0;
    for _ in 0..480 {
        match state.as_str() {
            "done" => break,
            "failed" => return Err(status.lock().unwrap().message.clone()),
            _ => {}
        }
        std::thread::sleep(Duration::from_secs(15));
        match json(agent().get(&format!("{base}/jobs/{job}")).call()) {
            Ok(v) => {
                misses = 0;
                state = take(status, &v);
            }
            Err(e) if misses < 8 => {
                misses += 1;
                status.lock().unwrap().message = format!("{e} (trying again)");
            }
            Err(e) => return Err(e),
        }
    }
    if state != "done" {
        return Err("the build took too long".into());
    }
    status.lock().unwrap().message = "Downloading the app…".into();
    let response = agent()
        .get(&format!("{base}/ipa/{job}.ipa"))
        .call()
        .map_err(|e| format!("the download failed: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(1 << 30)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("the download failed: {e}"))?;
    if !bytes.starts_with(b"PK") {
        return Err("the compiler sent something that isn't an app".into());
    }
    std::fs::create_dir_all(store).map_err(|e| e.to_string())?;
    // Only the newest build is kept.
    if let Ok(old) = std::fs::read_dir(store) {
        for e in old.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let path = store.join(format!("Horizon-mods-{}.ipa", &job[..job.len().min(8)]));
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::base;

    #[test]
    fn addresses() {
        assert_eq!(base("192.168.1.162:26840"), "http://192.168.1.162:26840");
        assert_eq!(base(" http://pc.local:1/ "), "http://pc.local:1");
    }
}
