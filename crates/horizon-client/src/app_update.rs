//! The iPhone app's update check (the launcher's): once a run, GitHub's latest release of
//! LeSinclair/horizon-ios against the app's own version. A newer one is offered in the
//! launcher; with **Auto-update** on (the default) the launcher hands it to SideStore or
//! AltStore after a short countdown, which install it over the app (worlds and settings stay).
//! iOS lets no app replace itself, so that hand-over is as far as "automatic" goes.
//!
//! Settings: `app-update.txt` in the game folder (`auto:true|false`, `skip:<version>`).
//! Test builds are versioned `<latest release>.<CI run>` (ios-ipa.yml), so only a later
//! release is offered to them (`0.3.1.57` > `0.3.1` < `0.3.2`).
use std::path::Path;
use std::sync::{Arc, Mutex};

const LATEST: &str = "https://api.github.com/repos/LeSinclair/horizon-ios/releases/latest";
const FILE: &str = "app-update.txt";

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    /// The release's .ipa.
    pub ipa: String,
    /// The release's page (no sideloading app to hand it to: the page opens instead).
    pub page: String,
    /// The release notes' first lines.
    pub notes: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// This version is the latest.
    Current,
    Available(Update),
    Failed(String),
}

pub type Shared = Arc<Mutex<State>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub auto: bool,
    /// "Later" on this version: not offered again on its own (a manual check still shows it).
    pub skip: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { auto: true, skip: None }
    }
}

impl Prefs {
    pub fn load(root: &Path) -> Self {
        let mut p = Self::default();
        for line in std::fs::read_to_string(root.join(FILE)).unwrap_or_default().lines() {
            match line.split_once(':') {
                Some(("auto", v)) => p.auto = v.trim() != "false",
                Some(("skip", v)) if !v.trim().is_empty() => p.skip = Some(v.trim().to_owned()),
                _ => {}
            }
        }
        p
    }
    pub fn save(&self, root: &Path) {
        let text = format!("auto:{}\nskip:{}\n", self.auto, self.skip.as_deref().unwrap_or(""));
        if let Err(e) = std::fs::write(root.join(FILE), text) {
            log::warn!("could not save {FILE}: {e}");
        }
    }
}

/// The running app's version; `None` where there is no app to update (off iOS).
pub fn current_version() -> Option<String> {
    #[cfg(target_os = "ios")]
    return horizon_ios::app_version();
    #[cfg(not(target_os = "ios"))]
    None
}

/// `a` is a later version than `b` (dotted numbers; a leading `v` and missing parts are 0).
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// GitHub's release JSON: the version, its .ipa and page, or why not.
pub fn parse_release(json: &str) -> Result<Update, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let version = v["tag_name"]
        .as_str()
        .ok_or("the release has no tag")?
        .trim_start_matches('v')
        .to_owned();
    let ipa = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["browser_download_url"].as_str())
        .find(|u| u.ends_with(".ipa"))
        .ok_or("the release has no .ipa")?
        .to_owned();
    let page = v["html_url"].as_str().unwrap_or("https://github.com/LeSinclair/horizon-ios/releases").to_owned();
    let notes = v["body"]
        .as_str()
        .unwrap_or("")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    Ok(Update { version, ipa, page, notes })
}

/// Check in the background; the state says how it went.
pub fn start(state: Shared, current: String) {
    {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if *s == State::Checking {
            return;
        }
        *s = State::Checking;
    }
    let shared = state.clone();
    let spawned = std::thread::Builder::new().name("app-update".into()).spawn(move || {
        let result = fetch().and_then(|json| parse_release(&json));
        let next = match result {
            Ok(update) if newer(&update.version, &current) => {
                log::info!("update: {} is out (this is {current})", update.version);
                State::Available(update)
            }
            Ok(_) => State::Current,
            Err(e) => {
                log::warn!("update check: {e}");
                State::Failed(e)
            }
        };
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = next;
    });
    if let Err(e) = spawned {
        *state.lock().unwrap_or_else(|e| e.into_inner()) = State::Failed(e.to_string());
    }
}

fn fetch() -> Result<String, String> {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(20))
        .user_agent(&format!("Horizon-iOS/{}", current_version().unwrap_or_default()))
        .build();
    let response = agent
        .get(LATEST)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("GitHub answered {code}"),
            ureq::Error::Transport(_) => "no connection".to_owned(),
        })?;
    let mut text = String::new();
    response
        .into_reader()
        .take(1 << 20)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.3.2", "0.3.1"));
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(newer("0.3.1", "0.3.0.57"), "a release after a test build");
        assert!(!newer("0.3.1", "0.3.1"));
        assert!(!newer("0.3.0", "0.3.0.57"));
        assert!(!newer("0.3.1", "0.3.1.0"));
    }

    #[test]
    fn reads_githubs_release() {
        let json = r###"{"tag_name":"v0.3.2","html_url":"https://github.com/x/y/releases/tag/v0.3.2",
            "body":"## What's new\n\nEmotes and icons.\nVolume buttons.",
            "assets":[{"browser_download_url":"https://x/credits.zip"},
                      {"browser_download_url":"https://x/Horizon-0.3.2.ipa"}]}"###;
        let u = parse_release(json).unwrap();
        assert_eq!(u.version, "0.3.2");
        assert_eq!(u.ipa, "https://x/Horizon-0.3.2.ipa");
        assert_eq!(u.notes, "Emotes and icons. Volume buttons.");
        assert!(parse_release(r#"{"tag_name":"v1","assets":[]}"#).is_err());
    }

    #[test]
    fn prefs_round_trip() {
        let dir = std::env::temp_dir().join(format!("horizon-app-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), Prefs::default());
        let p = Prefs { auto: false, skip: Some("0.3.2".into()) };
        p.save(&dir);
        assert_eq!(Prefs::load(&dir), p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
