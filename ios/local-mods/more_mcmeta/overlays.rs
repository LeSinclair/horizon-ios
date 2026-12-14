// MoreMcmeta: `overlay` sections with `"emissive": true` (`"texture": "<ns>:textures/<path>.png"`)
// as emissive overlays, the way OptiFine's `_e` textures glow. Read with a small scan for the
// two keys (this crate reads no JSON).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

/// The quoted string after `"key"` and its colon, or the bare word (`true`).
fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start();
    match rest.strip_prefix('"') {
        Some(quoted) => Some(&quoted[..quoted.find('"')?]),
        None => Some(rest.split(|c: char| !c.is_ascii_alphanumeric()).next()?),
    }
}

/// The emissive overlay a `.moremcmeta` file names: (namespace, path from the namespace,
/// without `.png`).
fn overlay_of(file: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(file).ok()?;
    let section = &text[text.find("\"overlay\"")?..];
    if value(section, "emissive")? != "true" {
        return None;
    }
    let texture = value(section, "texture")?;
    let (ns, path) = texture.split_once(':').unwrap_or(("minecraft", texture));
    Some((ns.to_owned(), path.strip_suffix(".png").unwrap_or(path).to_owned()))
}

/// Mobs' and block entities' overlays by texture atlas name, of the last root scanned (names
/// kept for the game's whole run: a few per pack).
static ENTITY: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);

fn entities() -> std::sync::MutexGuard<'static, Option<HashMap<String, &'static str>>> {
    ENTITY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The root last scanned.
static ROOT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
/// Whether the mod is on for this load (Horizon iOS switches mods off without rebuilding; the
/// render crate's gated scan turns it on).
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn switch(on: bool) {
    ON.store(on, std::sync::atomic::Ordering::Relaxed);
    if !on {
        *ROOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        *entities() = None;
    }
}

/// Read the root's entity overlays (once per root: the suffix is asked for again and again).
pub fn scan(root: &Path) {
    if !ON.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut last = ROOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.as_deref() == Some(root) {
        return;
    }
    *last = Some(root.to_owned());
    let mut found = HashMap::new();
    if let Ok(namespaces) = std::fs::read_dir(root.join("assets")) {
        for ns in namespaces.flatten() {
            let ns = ns.file_name().to_string_lossy().into_owned();
            let prefix = format!("assets/{ns}/");
            let dir = format!("{prefix}textures/entity");
            for file in crate::paths::files_under(root, &dir, &[".png.moremcmeta"]) {
                let Some((o_ns, o_path)) = overlay_of(&root.join(&file)) else {
                    continue;
                };
                let Some(o_inner) = o_path.strip_prefix("textures/") else {
                    continue;
                };
                let base = &file[prefix.len()..file.len() - ".png.moremcmeta".len()];
                let overlay = super::atlas_name(&o_ns, &format!("textures/{o_inner}"));
                found.insert(super::atlas_name(&ns, base), &*Box::leak(overlay.into_boxed_str()));
            }
        }
    }
    *entities() = Some(found);
}

/// The overlay of the entity texture `texture` (an atlas name).
pub fn entity(texture: &str) -> Option<&'static str> {
    entities().as_ref()?.get(texture).copied()
}

thread_local! {
    /// The texture `Emissive::overlay` was just asked about (set first in that function).
    static ASKED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

pub fn remember(texture: &str) {
    if any() {
        ASKED.with(|a| {
            let mut a = a.borrow_mut();
            a.clear();
            a.push_str(texture);
        });
    }
}

/// The overlay of the texture just asked about, when the pack's OptiFine ones (`own`) have none.
pub fn recalled(own: &HashMap<String, String>) -> Option<&'static str> {
    if !any() {
        return None;
    }
    ASKED.with(|a| {
        let a = a.borrow();
        if own.contains_key(a.as_str()) { None } else { entity(&a) }
    })
}

pub fn any() -> bool {
    entities().as_ref().is_some_and(|e| !e.is_empty())
}

/// Blocks' overlays: (block sprite, overlay sprite) for those of `blocks` (`<ns>:block/...`)
/// with one.
pub fn blocks(root: &Path, blocks: &[String]) -> Vec<(String, String)> {
    blocks
        .iter()
        .filter_map(|name| {
            let (ns, path) = name.split_once(':')?;
            let file = root.join(format!("assets/{ns}/textures/{path}.png.moremcmeta"));
            let (o_ns, o_path) = overlay_of(&file)?;
            let inner = o_path.strip_prefix("textures/")?;
            Some((name.clone(), format!("{o_ns}:{inner}")))
        })
        .collect()
}
