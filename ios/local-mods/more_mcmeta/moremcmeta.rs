// MoreMcmeta: each `<texture>.png.moremcmeta` as the `.mcmeta` the loaders read. `animation` is
// vanilla's (frametime, frames, interpolate, width, height); with `daytimeSync` its frames are
// stretched over one Minecraft day (24000 ticks), in proportion to their times (the cycle is a
// day long; it starts with the texture, not at the day's start). `texture` (blur, clamp) is
// vanilla's section too. `smoothAlpha` is how interpolation blends here already.

use std::collections::HashMap;
use std::path::Path;

const DAY: u64 = 24000;

fn png_size(path: &Path) -> Option<(u64, u64)> {
    let bytes = horizon_core::prepared_files::read_head(path, 24).ok()?;
    let word = |at: usize| Some(u64::from(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?)));
    Some((word(16)?, word(20)?))
}

/// The `.mcmeta` text for `file` (a `.png.moremcmeta`).
fn stand_in(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut json: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).ok()?;
    json.remove("overlay");
    if let Some(serde_json::Value::Object(animation)) = json.get_mut("animation") {
        let sync = animation.remove("daytimeSync").is_some_and(|v| v == true);
        animation.remove("smoothAlpha");
        if sync {
            let png = file.with_extension("");
            let (w, h) = png_size(&png)?;
            let number = |k: &str| animation.get(k).and_then(serde_json::Value::as_u64);
            let (fw, fh) = match (number("width"), number("height")) {
                (Some(a), Some(b)) => (a, b),
                (Some(a), None) => (a, h),
                (None, Some(b)) => (w, b),
                (None, None) => (w.min(h), w.min(h)),
            };
            let count = (w / fw.max(1)) * (h / fh.max(1));
            let frametime = number("frametime").unwrap_or(1);
            let times: Vec<(u64, u64)> = match animation.get("frames").and_then(|f| f.as_array()) {
                Some(frames) => frames
                    .iter()
                    .filter_map(|f| match f {
                        serde_json::Value::Number(n) => Some((n.as_u64()?, frametime)),
                        serde_json::Value::Object(o) => Some((
                            o.get("index")?.as_u64()?,
                            o.get("time").and_then(|t| t.as_u64()).unwrap_or(frametime),
                        )),
                        _ => None,
                    })
                    .collect(),
                None => (0..count).map(|i| (i, frametime)).collect(),
            };
            let total: u64 = times.iter().map(|t| t.1).sum();
            if total > 0 && !times.is_empty() {
                // Each frame's share of the day, the remainder on the last.
                let mut left = DAY;
                let n = times.len();
                let frames: Vec<serde_json::Value> = times
                    .iter()
                    .enumerate()
                    .map(|(i, &(index, time))| {
                        let t = if i + 1 == n { left } else { (time * DAY / total).max(1) };
                        left = left.saturating_sub(t).max(1);
                        serde_json::json!({ "index": index, "time": t })
                    })
                    .collect();
                animation.insert("frames".into(), serde_json::Value::Array(frames));
            }
        }
    }
    serde_json::to_string(&json).ok()
}

/// Read the `.moremcmeta` files of the resource root `root`.
pub fn scan(root: &Path) {
    let mut stand_ins = HashMap::new();
    if let Ok(namespaces) = std::fs::read_dir(root.join("assets")) {
        for ns in namespaces.flatten() {
            let ns = ns.file_name().to_string_lossy().into_owned();
            let dir = format!("assets/{ns}/textures");
            for file in horizon_optifine::paths::files_under(root, &dir, &[".png.moremcmeta"]) {
                let path = root.join(&file);
                match stand_in(&path) {
                    Some(text) => {
                        stand_ins.insert(path.with_extension("mcmeta"), text);
                    }
                    None => log::warn!("MoreMcmeta: skipped {file}"),
                }
            }
        }
    }
    if !stand_ins.is_empty() {
        log::info!("MoreMcmeta: {} textures", stand_ins.len());
    }
    horizon_core::prepared_files::hz_moremcmeta_meta::set(stand_ins);
    horizon_optifine::emissive::hz_moremcmeta_overlays::switch(true);
}

/// Forget the last load's files (mob overlays too, until the gated scan finds them again).
pub fn forget() {
    horizon_core::prepared_files::hz_moremcmeta_meta::set(HashMap::new());
    horizon_optifine::emissive::hz_moremcmeta_overlays::switch(false);
}
