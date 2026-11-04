//! The game files on iPhone and iPad, from the player's own account: once the launcher's
//! Microsoft sign-in has checked that the account owns Minecraft: Java Edition, everything
//! Mojang serves to its own launcher is downloaded from Mojang (as the official launcher does)
//! into `resources/`:
//!
//! - the pinned 26.3 client jar (checked against the SHA-1 in `research-lock.json`), whose
//!   `assets/`, `data/` and `pack.png` the preparer copies too;
//! - from the version's asset index (each object checked against its SHA-1): the sounds, the
//!   title panorama, the Unifont fonts, the built-in resource packs and every language, which
//!   `horizon-prepare`'s `sounds`, `panorama`, `fonts`, `packs` and `languages` copy.
//!
//! What only Minecraft's own Java code can make (the preparer's exporters: `facts.json`,
//! `gameplay-facts.json`, the models, `worldgen/` and the manifest `horizon-resources.json`)
//! can't be made on a phone: it still comes from a computer that prepared 26.3. Nothing of
//! Mojang's is in the app or its release.
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// Mojang's version list, its asset store, and the version this game plays.
const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const OBJECTS: &str = "https://resources.download.minecraft.net";
pub const VERSION: &str = "26.3";
/// The client jar Horizon is made for (`research-lock.json`'s `client_sha1`).
pub const CLIENT_SHA1: &str = "e877b6a07acd633fb3bb475002175cec036e7b87";
/// Written once everything from Mojang is in place.
pub const MARKER: &str = ".mojang-files.json";
/// The files only a computer's preparer makes: the game needs every one.
pub const FROM_COMPUTER: [&str; 6] = [
    "horizon-resources.json",
    "facts.json",
    "gameplay-facts.json",
    "entity-models.json",
    "model-states.json",
    "block-tags.json",
];
const THREADS: usize = 8;

/// Where a download is.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Download {
    #[default]
    Idle,
    /// What it's doing, and the bytes done of the total known so far.
    Working {
        stage: String,
        done: u64,
        total: u64,
    },
    Done,
    Failed(String),
}

pub type Shared = Arc<Mutex<Download>>;

/// The Mojang part is all there (a finished download, or a computer's whole copy).
pub fn from_mojang_present(resources: &Path) -> bool {
    resources.join(MARKER).is_file()
        || (resources.join("asset-index.json").is_file()
            && resources.join("assets/minecraft/sounds.json").is_file()
            && resources.join("data/minecraft").is_dir())
}

/// The files only a computer can make that are still missing.
pub fn missing_from_computer(resources: &Path) -> Vec<&'static str> {
    FROM_COMPUTER
        .into_iter()
        .filter(|f| !resources.join(f).is_file())
        .collect()
}

/// Download in the background; `state` follows it.
pub fn start(resources: PathBuf, state: Shared) {
    {
        let mut s = state.lock().unwrap();
        if matches!(*s, Download::Working { .. }) {
            return;
        }
        *s = Download::Working {
            stage: "Asking Mojang for 26.3".into(),
            done: 0,
            total: 0,
        };
    }
    let thread_state = state.clone();
    let spawned = std::thread::Builder::new()
        .name("Game files".into())
        .spawn(move || {
            let result = run(&resources, &thread_state);
            *thread_state.lock().unwrap() = match result {
                Ok(()) => Download::Done,
                Err(e) => {
                    log::warn!("Horizon: game files: {e}");
                    Download::Failed(e)
                }
            };
        });
    if spawned.is_err() {
        *state.lock().unwrap() = Download::Failed("Could not start the download.".into());
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent(&format!("Horizon/{}", horizon_core::release::VERSION))
        .build()
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value, String> {
    let bytes = get_bytes(agent, url, 64 << 20, &|_| {})?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{url}: {e}"))
}

/// A whole download in memory, at most `limit` bytes; `progress` hears each chunk's size.
fn get_bytes(agent: &ureq::Agent, url: &str, limit: u64, progress: &dyn Fn(u64)) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2 * attempt));
        }
        let response = match agent.get(url).call() {
            Ok(r) => r,
            Err(e) => {
                last = format!("Mojang's servers didn't answer ({e})");
                continue;
            }
        };
        let mut reader = response.into_reader().take(limit + 1);
        let mut out = Vec::new();
        let mut buf = [0u8; 64 * 1024];
        let read = loop {
            match reader.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    out.extend_from_slice(&buf[..n]);
                    progress(n as u64);
                }
                Err(e) => break Err(e),
            }
        };
        match read {
            Ok(()) if out.len() as u64 > limit => return Err(format!("{url} is larger than expected")),
            Ok(()) => return Ok(out),
            Err(e) => last = format!("The download broke off ({e})"),
        }
    }
    Err(last)
}

fn sha1_hex(bytes: &[u8]) -> String {
    use sha1::Digest;
    sha1::Sha1::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let temp = path.with_extension("part");
    fs::File::create(&temp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A relative path with no `..`, root or prefix (a jar member, an asset name).
fn safe(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    path.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then(|| path.to_path_buf())
}

/// The asset index names the phone downloads: what `horizon-prepare` copies from the asset store.
pub fn wanted_asset(name: &str) -> bool {
    name == "pack.mcmeta"
        || name == "minecraft/sounds.json"
        || name.starts_with("minecraft/sounds/")
        || name.starts_with("minecraft/lang/")
        || name.starts_with("minecraft/font/")
        || name.starts_with("minecraft/resourcepacks/")
        || name.starts_with("minecraft/textures/gui/title/background/")
}

fn run(resources: &Path, state: &Shared) -> Result<(), String> {
    let agent = agent();
    let stage = |stage: &str, done: u64, total: u64| {
        *state.lock().unwrap() = Download::Working {
            stage: stage.into(),
            done,
            total,
        };
    };
    // The version, from Mojang's list.
    let manifest = get_json(&agent, MANIFEST)?;
    let entry = manifest["versions"]
        .as_array()
        .and_then(|v| v.iter().find(|v| v["id"] == VERSION))
        .ok_or("Mojang's version list has no 26.3.")?;
    let url = entry["url"].as_str().ok_or("26.3 has no version file.")?;
    let version = get_json(&agent, url)?;

    // The client jar, checked against the one Horizon is made for.
    let client = &version["downloads"]["client"];
    let (Some(jar_url), Some(jar_size)) = (client["url"].as_str(), client["size"].as_u64()) else {
        return Err("26.3's version file names no client.".into());
    };
    let done = AtomicU64::new(0);
    let jar = get_bytes(&agent, jar_url, jar_size + 1024, &|n| {
        let d = done.fetch_add(n, Ordering::Relaxed) + n;
        stage("Downloading Minecraft 26.3", d, jar_size);
    })?;
    if sha1_hex(&jar) != CLIENT_SHA1 {
        return Err("The client Mojang sent isn't the 26.3 Horizon is made for.".into());
    }

    // Its assets, data and pack.png, as the preparer copies them.
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&jar)).map_err(|e| e.to_string())?;
    let total = archive.len() as u64;
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = member.name().map_err(|e| e.to_string())?.into_owned();
        if !(name.starts_with("assets/") || name.starts_with("data/") || name == "pack.png")
            || name.ends_with('/')
        {
            continue;
        }
        let Some(relative) = safe(&name) else {
            return Err(format!("The client jar has an unsafe file name ({name})."));
        };
        let mut bytes = Vec::with_capacity(member.size() as usize);
        member.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        write(&resources.join(relative), &bytes)?;
        if i % 200 == 0 {
            stage("Unpacking textures and world data", i as u64, total);
        }
    }
    drop(archive);
    drop(jar);

    // The asset index, then what the preparer takes from the asset store.
    let index_info = &version["assetIndex"];
    let (Some(index_url), Some(index_sha1)) = (index_info["url"].as_str(), index_info["sha1"].as_str())
    else {
        return Err("26.3's version file names no asset index.".into());
    };
    let index_bytes = get_bytes(&agent, index_url, 16 << 20, &|_| {})?;
    if sha1_hex(&index_bytes) != index_sha1 {
        return Err("The asset index Mojang sent is damaged; try again.".into());
    }
    write(&resources.join("asset-index.json"), &index_bytes)?;
    let index: serde_json::Value = serde_json::from_slice(&index_bytes).map_err(|e| e.to_string())?;
    let objects: Vec<(String, String, u64)> = index["objects"]
        .as_object()
        .ok_or("The asset index lists nothing.")?
        .iter()
        .filter(|(name, _)| wanted_asset(name))
        .filter_map(|(name, o)| Some((name.clone(), o["hash"].as_str()?.to_owned(), o["size"].as_u64()?)))
        .collect();
    let total: u64 = objects.iter().map(|o| o.2).sum();
    let done = AtomicU64::new(0);
    let next = AtomicU64::new(0);
    let failed: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                    let Some((name, hash, size)) = objects.get(i) else {
                        break;
                    };
                    if failed.lock().unwrap().is_some() {
                        break;
                    }
                    let result = (|| {
                        let relative = safe(name).ok_or_else(|| format!("unsafe asset name {name}"))?;
                        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err(format!("bad hash for {name}"));
                        }
                        let target = resources.join("assets").join(relative);
                        // Kept from an earlier run when it's whole.
                        let kept = fs::metadata(&target).is_ok_and(|m| m.len() == *size)
                            && fs::read(&target).is_ok_and(|b| sha1_hex(&b) == *hash);
                        if !kept {
                            let url = format!("{OBJECTS}/{}/{hash}", &hash[..2]);
                            let bytes = get_bytes(&agent, &url, size + 1024, &|_| {})?;
                            if sha1_hex(&bytes) != *hash {
                                return Err(format!("{name} came damaged; try again."));
                            }
                            write(&target, &bytes)?;
                        }
                        Ok::<(), String>(())
                    })();
                    match result {
                        Ok(()) => {
                            let d = done.fetch_add(*size, Ordering::Relaxed) + size;
                            stage("Downloading sounds and languages", d, total);
                        }
                        Err(e) => {
                            *failed.lock().unwrap() = Some(e);
                            break;
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    write(
        &resources.join(MARKER),
        serde_json::json!({ "version": VERSION, "client_sha1": CLIENT_SHA1, "objects": objects.len() })
            .to_string()
            .as_bytes(),
    )?;
    log::info!("Horizon: game files from Mojang: {} assets", objects.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_what_the_preparer_copies_from_the_asset_store() {
        for name in [
            "pack.mcmeta",
            "minecraft/sounds.json",
            "minecraft/sounds/ambient/cave/cave1.ogg",
            "minecraft/lang/de_de.json",
            "minecraft/font/unifont.zip",
            "minecraft/resourcepacks/programmer_art.zip",
            "minecraft/textures/gui/title/background/panorama_0.png",
        ] {
            assert!(wanted_asset(name), "{name}");
        }
        assert!(!wanted_asset("icons/icon_16x16.png"));
        assert!(!wanted_asset("minecraft/textures/block/stone.png"));
        assert_eq!(safe("../x"), None);
        assert_eq!(safe("/etc/passwd"), None);
        assert!(safe("assets/minecraft/x.png").is_some());
    }

    #[test]
    fn the_computer_part_is_what_is_missing() {
        let dir = std::env::temp_dir().join(format!("hz-gamefiles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(missing_from_computer(&dir).len(), FROM_COMPUTER.len());
        assert!(!from_mojang_present(&dir));
        fs::write(dir.join("facts.json"), "{}").unwrap();
        fs::write(dir.join(MARKER), "{}").unwrap();
        assert!(!missing_from_computer(&dir).contains(&"facts.json"));
        assert!(from_mojang_present(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Downloads from Mojang (about 450 MB): `cargo test -- --ignored game_files_download`.
    #[test]
    #[ignore]
    fn game_files_download() {
        let dir = std::env::temp_dir().join("hz-gamefiles-download");
        let state = Shared::default();
        start(dir.clone(), state.clone());
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let s = state.lock().unwrap().clone();
            eprintln!("{s:?}");
            match s {
                Download::Done => break,
                Download::Failed(e) => panic!("{e}"),
                _ => {}
            }
        }
        assert!(from_mojang_present(&dir));
    }
}
