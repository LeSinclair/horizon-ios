// Animatica: the `.mcmeta` that stands in for a texture a custom animation changes, while it has
// none of its own: one frame of the whole image, so the loaders take the texture as animated
// and ask the sprite decoder (which adds the animation's frames) for it.

use std::path::Path;
use std::sync::Mutex;

/// The changed textures: resource path (`assets/<ns>/textures/<path>.png`) and image size.
static TARGETS: Mutex<Vec<(String, u32, u32)>> = Mutex::new(Vec::new());

pub fn set(targets: Vec<(String, u32, u32)>) {
    *TARGETS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = targets;
}

/// The stand-in text for `path` (a `.png.mcmeta`), when its texture is changed and the file
/// does not exist.
pub fn standing_in(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let png = text.strip_suffix(".mcmeta")?;
    if !png.ends_with(".png") {
        return None;
    }
    let targets = TARGETS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if targets.is_empty() {
        return None;
    }
    let png = Path::new(png);
    let (_, w, h) = targets.iter().find(|(t, _, _)| png.ends_with(t))?;
    if super::read(path).is_ok() {
        return None;
    }
    Some(format!(r#"{{"animation":{{"width":{w},"height":{h}}}}}"#))
}
