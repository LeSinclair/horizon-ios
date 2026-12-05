//! **Safe mode after a crash** (iPhone): while a world runs, a marker file sits in the game
//! folder; going to the background, a clean quit or leaving takes it away. Found at the next
//! start, the last run ended without that (a crash or iOS killing it in the foreground), and
//! the launcher offers to start once with every mod off and the Battery Saver preset.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const MARKER: &str = ".horizon-running";
static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static SAFE: AtomicBool = AtomicBool::new(false);

/// The game starts from the launcher's `root`: the marker goes there.
pub fn arm(root: &Path) {
    *PATH.lock().unwrap_or_else(|e| e.into_inner()) = Some(root.join(MARKER));
    playing(true);
}

/// The game is in front and running (true), or it left the screen or ended cleanly (false).
pub fn playing(on: bool) {
    let path = PATH.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(path) = path else {
        return;
    };
    if on {
        let _ = std::fs::write(&path, chrono::Local::now().to_rfc3339());
    } else {
        let _ = std::fs::remove_file(&path);
    }
}

/// The last run ended while a world was in front: true once (the marker goes).
pub fn crashed_last_time(root: &Path) -> bool {
    let path = root.join(MARKER);
    let found = path.is_file();
    let _ = std::fs::remove_file(path);
    found
}

/// This run starts safely: every mod off and the Battery Saver preset.
pub fn set_safe(on: bool) {
    SAFE.store(on, Ordering::Relaxed);
    crate::mod_list::set_safe_mode(on);
}
pub fn safe() -> bool {
    SAFE.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_tells_a_crash() {
        let root = std::env::temp_dir().join(format!("horizon-safe-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        arm(&root);
        assert!(crashed_last_time(&root));
        assert!(!crashed_last_time(&root));
        arm(&root);
        playing(false);
        assert!(!crashed_last_time(&root));
        let _ = std::fs::remove_dir_all(&root);
    }
}
