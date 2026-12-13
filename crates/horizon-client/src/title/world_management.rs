//! World-list operations. Metadata edits preserve every other NBT field;
//! backups use vanilla's ZIP layout and never include the session lock.
use crate::save::{read_dat, write_dat};
use horizon_world::nbt::Tag;
use std::{
    fs,
    io::{self, Seek, Write},
    path::{Path, PathBuf},
};

fn world_path(saves: &Path, folder: &str) -> crate::Result<PathBuf> {
    if Path::new(folder).components().count() != 1
        || !matches!(
            Path::new(folder).components().next(),
            Some(std::path::Component::Normal(_))
        )
    {
        return Err("Invalid world folder".into());
    }
    let path = saves.join(folder);
    if !fs::symlink_metadata(&path)?.is_dir() {
        return Err("World folder is not a directory".into());
    }
    Ok(path)
}

/// `DirectoryValidator.validateDirectory`: every symbolic link under the
/// world folder, never following one. `LevelStorageSource.validateAndCreateAccess`
/// asks this before it makes an access, and a world holding any link is not
/// opened at all (`ContentValidationException`), so a link planted in a
/// downloaded world cannot point the game at the rest of the disk.
pub fn symlinks(saves: &Path, folder: &str) -> crate::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    collect_symlinks(&world_path(saves, folder)?, &mut found)?;
    Ok(found)
}

fn collect_symlinks(dir: &Path, found: &mut Vec<PathBuf>) -> crate::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            found.push(entry.path());
        } else if kind.is_dir() {
            collect_symlinks(&entry.path(), found)?;
        }
    }
    Ok(())
}

pub fn rename(saves: &Path, folder: &str, name: &str) -> crate::Result<()> {
    let path = world_path(saves, folder)?.join("level.dat");
    let mut root = read_dat(&path).ok_or("Could not read level.dat")?;
    let Some(Tag::Compound(data)) = root.get_mut("Data") else {
        return Err("Missing level data".into());
    };
    data.insert("LevelName".into(), Tag::String(name.trim().into()));
    write_dat(&path, root)
}

pub(super) fn reset_icon(saves: &Path, folder: &str) -> crate::Result<()> {
    fs::remove_file(world_path(saves, folder)?.join("icon.png"))?;
    Ok(())
}

/// `LevelStorageAccess.deleteLevel`. The world's
/// session lock is taken first, so a world open in this or another instance is
/// refused rather than pulled from under it; everything but the lock goes,
/// then the lock is released and removed with the folder. A failed pass (a
/// file briefly held by a virus scanner, say) is retried up to five times,
/// half a second apart, as vanilla does. Only the named folder directly in
/// `saves` is touched: symbolic links inside it are removed, never followed.
pub fn delete(saves: &Path, folder: &str) -> crate::Result<()> {
    let world = world_path(saves, folder)?;
    let lock = crate::save::SessionLock::acquire(&world)?;
    let lock_path = world.join("session.lock");
    log::info!("Deleting level {folder}");
    for attempt in 1.. {
        match remove_contents(&world, &lock_path) {
            Ok(()) => break,
            Err(e) if attempt >= 5 => return Err(e.into()),
            Err(e) => {
                log::warn!("Failed to delete {}: {e}", world.display());
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
    }
    drop(lock);
    match fs::remove_file(&lock_path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    fs::remove_dir(&world)?;
    Ok(())
}

fn remove_contents(world: &Path, lock: &Path) -> io::Result<()> {
    for entry in fs::read_dir(world)? {
        let entry = entry?;
        let path = entry.path();
        if path == lock {
            continue;
        }
        // `file_type` does not follow links, and `remove_dir_all` never does.
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

pub fn backups_path(saves: &Path) -> PathBuf {
    saves.parent().unwrap_or(saves).join("backups")
}

pub(super) fn open_folder(path: &Path) -> crate::Result<()> {
    fs::create_dir_all(path)?;
    let path = fs::canonicalize(path)?;
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // Reap the desktop opener without blocking the UI thread.
    let mut child = std::process::Command::new(program)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn backup(saves: &Path, folder: &str) -> crate::Result<u64> {
    backup_file(saves, folder).map(|(_, bytes)| bytes)
}

/// [`backup`], with the .zip it made.
pub fn backup_file(saves: &Path, folder: &str) -> crate::Result<(PathBuf, u64)> {
    let world = world_path(saves, folder)?;
    let backups = backups_path(saves);
    fs::create_dir_all(&backups)?;
    let base = format!(
        "{}_{}",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"),
        folder
    );
    let mut index = 0;
    let (path, file) = loop {
        let name = if index == 0 {
            format!("{base}.zip")
        } else {
            format!("{base} ({index}).zip")
        };
        let path = backups.join(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => break (path, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => index += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let result = (|| {
        let mut zip = zip::ZipWriter::new(file);
        write_tree(&mut zip, &world, &world, folder)?;
        Ok(zip.finish()?.metadata()?.len())
    })();
    match result {
        Ok(bytes) => Ok((path, bytes)),
        Err(e) => {
            let _ = fs::remove_file(path);
            Err(e)
        }
    }
}

/// Unpacks the world .zips in `saves` (and the app's `Inbox` beside it, where iOS leaves
/// AirDropped files): each becomes a world folder and its .zip goes. One that holds no world
/// is renamed `.zip.failed` so it isn't tried again. The folders made.
pub fn import_zips(saves: &Path) -> Vec<String> {
    let inbox = saves.parent().map(|p| p.join("Inbox"));
    let mut made = Vec::new();
    for dir in std::iter::once(saves.to_path_buf()).chain(inbox) {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let zip = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
            if !zip || !path.is_file() {
                continue;
            }
            match import_zip(saves, &path) {
                Ok(folder) => {
                    let _ = fs::remove_file(&path);
                    log::info!("imported world {folder} from {}", path.display());
                    made.push(folder);
                }
                Err(e) => {
                    log::warn!("importing {} failed: {e}", path.display());
                    let _ = fs::rename(&path, path.with_extension("zip.failed"));
                }
            }
        }
    }
    made
}

/// One world .zip (Make Backup's layout, `<folder>/level.dat`, or level.dat at the top) into a
/// new folder in `saves`, named after its own folder (or the .zip) and not taken yet.
pub fn import_zip(saves: &Path, zip: &Path) -> crate::Result<String> {
    let mut archive = zip::ZipArchive::new(fs::File::open(zip)?)?;
    let names: Vec<PathBuf> = (0..archive.len())
        .filter_map(|i| archive.by_index(i).ok()?.enclosed_name())
        .collect();
    // The level.dat nearest the top says where the world starts.
    let level = names
        .iter()
        .filter(|n| n.file_name().is_some_and(|f| f == "level.dat"))
        .min_by_key(|n| n.components().count())
        .ok_or("No world in this .zip (no level.dat)")?;
    let root = level.parent().unwrap_or(Path::new("")).to_path_buf();
    let base = root
        .file_name()
        .and_then(|n| n.to_str())
        .or_else(|| zip.file_stem().and_then(|n| n.to_str()))
        .unwrap_or("World")
        .trim()
        .to_owned();
    let base: String = base
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let base = if base.is_empty() || base.starts_with('.') { format!("World{base}") } else { base };
    fs::create_dir_all(saves)?;
    let mut index = 0;
    let (folder, target) = loop {
        let folder = if index == 0 { base.clone() } else { format!("{base} ({index})") };
        let target = saves.join(&folder);
        match fs::create_dir(&target) {
            Ok(()) => break (folder, target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => index += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let result = (|| -> crate::Result<()> {
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            let Some(name) = file.enclosed_name() else {
                continue;
            };
            let Ok(relative) = name.strip_prefix(&root) else {
                continue;
            };
            if relative.as_os_str().is_empty() || relative.file_name().is_some_and(|f| f == "session.lock") {
                continue;
            }
            let out = target.join(relative);
            if file.is_dir() {
                fs::create_dir_all(&out)?;
            } else {
                if let Some(parent) = out.parent() {
                    fs::create_dir_all(parent)?;
                }
                io::copy(&mut file, &mut fs::File::create(&out)?)?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&target);
        return Err(e);
    }
    Ok(folder)
}

fn write_tree<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    root: &Path,
    dir: &Path,
    folder: &str,
) -> crate::Result<()> {
    write_tree_skipping(zip, root, dir, folder, &["session.lock"])
}

/// Every regular file under `root` (named `<prefix>/<relative>` in the zip),
/// except the names in `skip`. Symlinks are refused. The repro bundle zips a
/// whole recording with it.
pub fn write_tree_skipping<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    root: &Path,
    dir: &Path,
    prefix: &str,
    skip: &[&str],
) -> crate::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(format!("Cannot back up symbolic link: {}", path.display()).into());
        }
        let skipped = skip.iter().any(|name| entry.file_name() == *name);
        if kind.is_dir() {
            if !skipped {
                write_tree_skipping(zip, root, &path, prefix, skip)?;
            }
        } else if kind.is_file() && !skipped {
            let relative = path.strip_prefix(root)?;
            let name = format!("{prefix}/{}", relative.to_string_lossy().replace('\\', "/"));
            zip.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )?;
            io::copy(&mut fs::File::open(path)?, zip)?;
        }
    }
    Ok(())
}
