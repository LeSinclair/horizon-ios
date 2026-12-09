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
const LIMIT: usize = 30;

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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Search {
    #[default]
    Idle,
    Loading { kind: PackKind, query: String },
    Done { kind: PackKind, query: String, projects: Vec<Project> },
    Failed { kind: PackKind, query: String, error: String },
}

impl Search {
    /// The search this state is for.
    pub fn of(&self) -> Option<(PackKind, &str)> {
        match self {
            Search::Idle => None,
            Search::Loading { kind, query }
            | Search::Done { kind, query, .. }
            | Search::Failed { kind, query, .. } => Some((*kind, query)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Working,
    Done(String),
    Failed(String),
}

#[derive(Default)]
pub struct State {
    pub search: Search,
    /// Installs by project id.
    pub jobs: HashMap<String, Job>,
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

pub fn search_url(kind: PackKind, query: &str) -> String {
    let facets = format!("[[\"project_type:{}\"]]", kind.facet());
    let index = if query.trim().is_empty() { "downloads" } else { "relevance" };
    format!(
        "{API}/search?query={}&facets={}&index={index}&limit={LIMIT}",
        encode(query.trim()),
        encode(&facets)
    )
}

pub fn parse_search(json: &str) -> Result<Vec<Project>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let hits = v["hits"].as_array().ok_or("Modrinth sent no results")?;
    Ok(hits
        .iter()
        .filter_map(|h| {
            Some(Project {
                id: h["project_id"].as_str()?.to_owned(),
                title: h["title"].as_str()?.to_owned(),
                description: h["description"].as_str().unwrap_or("").to_owned(),
                downloads: h["downloads"].as_u64().unwrap_or(0),
            })
        })
        .collect())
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
pub fn search(state: &Shared, kind: PackKind, query: &str) {
    let query = query.trim().to_owned();
    state.lock().unwrap_or_else(|e| e.into_inner()).search =
        Search::Loading { kind, query: query.clone() };
    let shared = state.clone();
    let _ = std::thread::Builder::new().name("modrinth-search".into()).spawn(move || {
        let result = get_text(&search_url(kind, &query)).and_then(|json| parse_search(&json));
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        // Only if this is still the search asked for.
        if s.search.of() != Some((kind, query.as_str())) {
            return;
        }
        s.search = match result {
            Ok(projects) => Search::Done { kind, query, projects },
            Err(error) => Search::Failed { kind, query, error },
        };
    });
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
        let url = search_url(PackKind::Shader, " soft shadows ");
        assert!(url.contains("query=soft%20shadows"));
        assert!(url.contains("index=relevance"));
        assert!(url.contains("project_type%3Ashader"));
        assert!(search_url(PackKind::Resource, "").contains("index=downloads"));
    }

    #[test]
    fn reads_search_results() {
        let json = r#"{"hits":[{"project_id":"abc","title":"Fresh","description":"Nice","downloads":42},
            {"title":"no id"}]}"#;
        let p = parse_search(json).unwrap();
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
