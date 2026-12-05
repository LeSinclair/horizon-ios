//! The launcher's **Send log** (About): one zip with what a bug report needs, to share from
//! the iPhone (AirDrop, Messages, Mail…) or find in the game folder elsewhere.
//!
//! In it, from the game folder and the selected instance: `logs/latest.log` (and
//! `debug.log`), the newest crash report, the newest MetricKit reports (`diagnostics/`), and
//! the iPhone page's settings (`horizon-phone.txt`). Nothing else: no worlds, no account.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// MetricKit reports taken, newest first.
const DIAGNOSTICS: usize = 3;

/// The files a bundle holds: (name in the zip, path).
pub fn files(root: &Path, instance: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut dirs = vec![("game", root.to_path_buf())];
    if instance != root {
        dirs.push(("instance", instance.to_path_buf()));
    }
    for (label, dir) in dirs {
        for name in ["logs/latest.log", "logs/debug.log", "horizon-phone.txt"] {
            let path = dir.join(name);
            if path.is_file() {
                out.push((format!("{label}/{name}"), path));
            }
        }
        if let Some(crash) = crate::logging::newest_crash_report(&dir) {
            let name = crash.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push((format!("{label}/crash-reports/{name}"), crash));
        }
        let mut reports: Vec<PathBuf> = fs::read_dir(dir.join("diagnostics"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        reports.sort();
        for path in reports.into_iter().rev().take(DIAGNOSTICS) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push((format!("{label}/diagnostics/{name}"), path));
        }
    }
    out
}

/// Write the bundle into `root/logs` and return its path.
pub fn write(root: &Path, instance: &Path, version: &str) -> Result<PathBuf, String> {
    let files = files(root, instance);
    if files.is_empty() {
        return Err("There are no logs yet: play once first".into());
    }
    let dir = crate::logging::logs_dir(root);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H.%M.%S");
    let path = dir.join(format!("horizon-log-{stamp}.zip"));
    let file = fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        zip.start_file("about.txt", options)?;
        writeln!(zip, "Horizon {version}\n{} {}", std::env::consts::OS, std::env::consts::ARCH)?;
        for (name, source) in &files {
            zip.start_file(name.as_str(), options)?;
            std::io::copy(&mut fs::File::open(source)?, &mut zip)?;
        }
        zip.finish()?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&path);
        return Err(e.to_string());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_logs_and_the_newest_crash() {
        let root = std::env::temp_dir().join(format!("horizon-log-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::create_dir_all(root.join("crash-reports")).unwrap();
        fs::create_dir_all(root.join("saves/w")).unwrap();
        fs::write(root.join("logs/latest.log"), "hello").unwrap();
        fs::write(root.join("crash-reports/crash-2026-12-01_10.00.00-client.txt"), "old").unwrap();
        fs::write(root.join("crash-reports/crash-2026-12-05_10.00.00-client.txt"), "new").unwrap();
        fs::write(root.join("saves/w/level.dat"), "world").unwrap();
        let names: Vec<String> = files(&root, &root).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            ["game/logs/latest.log", "game/crash-reports/crash-2026-12-05_10.00.00-client.txt"]
        );
        let zip = write(&root, &root, "0.3.1.30").unwrap();
        assert!(zip.starts_with(root.join("logs")) && fs::metadata(&zip).unwrap().len() > 0);
        let _ = fs::remove_dir_all(&root);
    }
}
