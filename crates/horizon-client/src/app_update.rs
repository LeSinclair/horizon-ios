//! The iPhone app's update check (the launcher's): once a run, GitHub's latest release of
//! LeSinclair/horizon-ios against the app's own version. A newer one is offered in the
//! launcher; with **Auto-update** on (the default) the launcher hands it to SideStore or
//! AltStore after a short countdown, which install it over the app (worlds and settings stay).
//! iOS lets no app replace itself, so that hand-over is as far as "automatic" goes.
//!
//! Two update lines (**Updates** in About): **Release** (GitHub's latest release) and
//! **Nightly** (the `nightly` pre-release, which CI replaces after every pushed build; the newer
//! of it and the latest release is offered).
//!
//! Settings: `app-update.txt` in the game folder (`auto:true|false`, `skip:<version>`,
//! `channel:release|nightly`).
//! Test builds are versioned `<latest release>.<CI run>` (ios-ipa.yml), so only a later
//! release is offered to them (`0.3.1.57` > `0.3.1` < `0.3.2`).
use std::path::Path;
use std::sync::{Arc, Mutex};

const LATEST: &str = "https://api.github.com/repos/LeSinclair/horizon-ios/releases/latest";
const NIGHTLY: &str = "https://api.github.com/repos/LeSinclair/horizon-ios/releases/tags/nightly";

/// Which builds are offered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    /// Releases only.
    #[default]
    Release,
    /// Every build CI makes (and releases).
    Nightly,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Nightly => "nightly",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Nightly => "Nightly",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "release" => Some(Self::Release),
            "nightly" => Some(Self::Nightly),
            _ => None,
        }
    }
    pub fn other(self) -> Self {
        match self {
            Self::Release => Self::Nightly,
            Self::Nightly => Self::Release,
        }
    }
}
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
    pub channel: Channel,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { auto: true, skip: None, channel: Channel::Release }
    }
}

impl Prefs {
    pub fn load(root: &Path) -> Self {
        let mut p = Self::default();
        for line in std::fs::read_to_string(root.join(FILE)).unwrap_or_default().lines() {
            match line.split_once(':') {
                Some(("auto", v)) => p.auto = v.trim() != "false",
                Some(("skip", v)) if !v.trim().is_empty() => p.skip = Some(v.trim().to_owned()),
                Some(("channel", v)) => p.channel = Channel::parse(v).unwrap_or_default(),
                _ => {}
            }
        }
        p
    }
    pub fn save(&self, root: &Path) {
        let text = format!(
            "auto:{}\nskip:{}\nchannel:{}\n",
            self.auto,
            self.skip.as_deref().unwrap_or(""),
            self.channel.name()
        );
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

/// Running inside LiveContainer (it sets `LC_HOME_PATH` for its guest apps). There, SideStore
/// would install a second, separate Horizon: the update goes through LiveContainer's own
/// Install from URL instead (replacing the copy inside it keeps its data).
pub fn in_livecontainer() -> bool {
    std::env::var_os("LC_HOME_PATH").is_some()
}

/// LiveContainer's multitask mode (the guest in its own process, `LP_HOME_PATH`): there a
/// `livecontainer://install?url=` link reaches LiveContainer's installer directly. In the
/// classic mode LiveContainer only answers "restart LiveContainer to install".
pub fn in_liveprocess() -> bool {
    in_livecontainer() && std::env::var_os("LP_HOME_PATH").is_some()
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
    let tag = v["tag_name"].as_str().ok_or("the release has no tag")?;
    let ipa = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["browser_download_url"].as_str())
        .find(|u| u.ends_with(".ipa"))
        .ok_or("the release has no .ipa")?
        .to_owned();
    // The nightly's tag is `nightly`: its version is in the .ipa's name (Horizon-0.3.1.23.ipa).
    let version = if tag.starts_with('v') {
        tag.trim_start_matches('v').to_owned()
    } else {
        let file = ipa.rsplit('/').next().unwrap_or("");
        file.strip_prefix("Horizon-")
            .and_then(|f| f.strip_suffix(".ipa"))
            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            .ok_or("the nightly's .ipa has no version")?
            .to_owned()
    };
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
pub fn start(state: Shared, current: String, channel: Channel) {
    {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if *s == State::Checking {
            return;
        }
        *s = State::Checking;
    }
    let shared = state.clone();
    let spawned = std::thread::Builder::new().name("app-update".into()).spawn(move || {
        let result = check(channel);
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

/// The newest build on `channel`.
fn check(channel: Channel) -> Result<Update, String> {
    let release = fetch(LATEST).and_then(|json| parse_release(&json));
    if channel == Channel::Release {
        return release;
    }
    let nightly = fetch(NIGHTLY).and_then(|json| parse_release(&json));
    newest(release, nightly)
}

/// The newer of a release and a nightly (either may be missing).
fn newest(release: Result<Update, String>, nightly: Result<Update, String>) -> Result<Update, String> {
    match (release, nightly) {
        (Ok(r), Ok(n)) => Ok(if newer(&r.version, &n.version) { r } else { n }),
        (Ok(u), Err(e)) | (Err(e), Ok(u)) => {
            log::info!("update check: one line failed ({e})");
            Ok(u)
        }
        (Err(e), Err(_)) => Err(e),
    }
}

fn fetch(url: &str) -> Result<String, String> {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(20))
        .user_agent(&format!("Horizon-iOS/{}", current_version().unwrap_or_default()))
        .build();
    let response = agent
        .get(url)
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
    fn reads_the_nightly_and_picks_the_newest_line() {
        let json = r#"{"tag_name":"nightly","html_url":"https://x/n","body":"Invite links",
            "assets":[{"browser_download_url":"https://x/credits.zip"},
                      {"browser_download_url":"https://x/Horizon-0.3.1.23.ipa"}]}"#;
        let n = parse_release(json).unwrap();
        assert_eq!(n.version, "0.3.1.23");
        let r = Update { version: "0.3.1".into(), ipa: String::new(), page: String::new(), notes: String::new() };
        assert_eq!(newest(Ok(r.clone()), Ok(n.clone())).unwrap().version, "0.3.1.23");
        let r2 = Update { version: "0.3.2".into(), ..r.clone() };
        assert_eq!(newest(Ok(r2), Ok(n.clone())).unwrap().version, "0.3.2");
        assert_eq!(newest(Err("404".into()), Ok(n)).unwrap().version, "0.3.1.23");
        assert!(newest(Err("a".into()), Err("b".into())).is_err());
        assert_eq!(Channel::parse("nightly"), Some(Channel::Nightly));
    }

    #[test]
    fn prefs_round_trip() {
        let dir = std::env::temp_dir().join(format!("horizon-app-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), Prefs::default());
        let p = Prefs { auto: false, skip: Some("0.3.2".into()), channel: Channel::Nightly };
        p.save(&dir);
        assert_eq!(Prefs::load(&dir), p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
