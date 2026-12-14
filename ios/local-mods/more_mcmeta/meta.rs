// MoreMcmeta: the `.mcmeta` text each `.png.moremcmeta` stands in for (made by the render crate,
// which reads JSON), by the texture's `.png.mcmeta` path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static STAND_INS: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);

pub fn set(stand_ins: HashMap<PathBuf, String>) {
    *STAND_INS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(stand_ins);
}

/// The stand-in for `path` (a `.png.mcmeta` that does not exist).
pub fn standing_in(path: &Path) -> Option<String> {
    if path.extension()? != "mcmeta" {
        return None;
    }
    let text = STAND_INS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()?
        .get(path)?
        .clone();
    if super::read(path).is_ok() {
        return None;
    }
    Some(text)
}
