// Athena (wiki.terrarium.earth/athena): `assets/<ns>/blockstates/<block>.json` holding
// `"athena:loader"` and `"ctm_textures"` (slot -> sprite). Each loader is one of OptiFine's
// methods with the slots as its tiles:
// - ctm / carpet_ctm / pane_ctm: ctm_compact (0 every border = particle, 1 none = empty,
//   2 left+right borders = vertical, 3 top+bottom = horizontal, 4 inner corners = center);
// - pillar / limited_pillar / pane_pillar: vertical (bottom, middle = center, top, alone = self);
// - giant: repeat, width x height, tiles "1".."N" from the top left.
//
// [`scan`] writes each one's rule as a properties file in the temp folder and lists them by
// absolute path: the loader's `root.join(path)` keeps an absolute path.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the mod is on for this load (Horizon iOS switches mods off without rebuilding).
static ON: AtomicBool = AtomicBool::new(false);

pub fn switch(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// The rules of the Athena blockstates under `root`, as absolute paths of properties files.
pub fn scan(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if !ON.load(Ordering::Relaxed) {
        return out;
    }
    let dir = std::env::temp_dir().join(format!("horizon-athena-{}", std::process::id()));
    // Ours alone: the last load's rules.
    let _ = std::fs::remove_dir_all(&dir);
    let string = |text: &str, key: &str| -> Option<String> {
        let re = regex::Regex::new(&format!(r#""{}"\s*:\s*"([^"]*)""#, regex::escape(key))).ok()?;
        re.captures_iter(text).last().map(|c| c[1].to_owned())
    };
    let number = |text: &str, key: &str| -> Option<u32> {
        let re = regex::Regex::new(&format!(r#""{}"\s*:\s*(\d+)"#, regex::escape(key))).ok()?;
        re.captures_iter(text).last().and_then(|c| c[1].parse().ok())
    };
    let Ok(namespaces) = std::fs::read_dir(root.join("assets")) else {
        return out;
    };
    for ns in namespaces.flatten() {
        let ns_name = ns.file_name().to_string_lossy().into_owned();
        let Ok(files) = std::fs::read_dir(ns.path().join("blockstates")) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            let Some(block) = name.strip_suffix(".json") else { continue };
            let Ok(text) = std::fs::read_to_string(file.path()) else { continue };
            if !text.contains("\"athena:loader\"") {
                continue;
            }
            let Some(loader) = string(&text, "athena:loader") else { continue };
            // The last `ctm_textures` object: the topmost pack's.
            let Some(start) = text.rfind("\"ctm_textures\"") else { continue };
            let Some(open) = text[start..].find('{') else { continue };
            let Some(close) = text[start + open..].find('}') else { continue };
            let slots = &text[start + open..start + open + close];
            let slot = |key: &str| string(slots, key);
            let (method, tiles, faces, extra) = match loader.trim_start_matches("athena:") {
                kind @ ("ctm" | "carpet_ctm" | "pane_ctm") => {
                    let tiles = ["particle", "empty", "vertical", "horizontal", "center"]
                        .map(|k| slot(k));
                    let faces = match kind {
                        "carpet_ctm" => "top bottom",
                        "pane_ctm" => "sides",
                        _ => "all",
                    };
                    ("ctm_compact", tiles.to_vec(), faces, Vec::new())
                }
                "pillar" | "limited_pillar" | "pane_pillar" => {
                    let tiles = ["bottom", "center", "top", "self"].map(|k| slot(k));
                    ("vertical", tiles.to_vec(), "sides", Vec::new())
                }
                "giant" => {
                    let (Some(w), Some(h)) = (number(&text, "width"), number(&text, "height"))
                    else {
                        continue;
                    };
                    if w == 0 || h == 0 || w * h > 4096 {
                        continue;
                    }
                    let tiles = (1..=w * h).map(|n| slot(&n.to_string())).collect();
                    (
                        "repeat",
                        tiles,
                        "all",
                        vec![("width".to_owned(), w.to_string()), ("height".to_owned(), h.to_string())],
                    )
                }
                other => {
                    log::warn!("Horizon: Athena {ns_name}:{block}: unknown loader {other}");
                    continue;
                }
            };
            let Some(tiles) = tiles.into_iter().collect::<Option<Vec<String>>>() else {
                log::warn!("Horizon: Athena {ns_name}:{block}: a ctm_textures slot is missing");
                continue;
            };
            // Sprite ids: `ns:block/x`, or `block/x` in minecraft.
            let tiles: Vec<String> = tiles
                .iter()
                .map(|t| if t.contains(':') { t.clone() } else { format!("minecraft:{t}") })
                .collect();
            if tiles.iter().any(|t| t.contains(char::is_whitespace)) {
                continue;
            }
            let mut entries = vec![
                ("method".to_owned(), method.to_owned()),
                ("matchBlocks".to_owned(), format!("{ns_name}:{block}")),
                ("tiles".to_owned(), tiles.join(" ")),
                ("faces".to_owned(), faces.to_owned()),
                ("connect".to_owned(), "block".to_owned()),
            ];
            entries.extend(extra);
            let props: String = entries.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
            let file = dir.join(&ns_name).join(format!("{block}.properties"));
            let written = std::fs::create_dir_all(file.parent().unwrap_or(&dir))
                .and_then(|()| std::fs::write(&file, props));
            match written {
                Ok(()) => out.push(file.to_string_lossy().into_owned()),
                Err(e) => log::warn!("Horizon: Athena {ns_name}:{block}: {e}"),
            }
        }
    }
    if !out.is_empty() {
        log::info!("Horizon: Athena: {} connected-texture blocks", out.len());
    }
    out
}
