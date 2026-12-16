//! The launcher inside the game (iPhone and iPad, where no desktop launcher exists): pick an
//! instance and play it. Each instance has its own settings and mods; worlds, resource packs,
//! shader packs and screenshots are shared by all of them. The default instance is the game
//! folder itself, so a game that had no launcher before keeps its settings in it.
//!
//! - Mods come from the official registry (`horizon_mods::index`, the launcher's `INDEX_URL`),
//!   checked like the desktop launcher checks them, or from `mods/`, the library a player drops
//!   `.hmod` files into with the Files app. Each instance turns library mods on for itself: the
//!   mod's file is copied into its `horizon-mods/` and turned on in its `horizon-mods.txt`.
//! - Native mods are Rust compiled into the app: they can't be added on the phone. Picked ones
//!   wait in `native-mods.json`, which the Mac's `ios/build.sh` reads to build them in; the ones
//!   built in can be switched off per instance (`mod.<id>:false`).
//!
//! [`Launcher`] draws in Horizon's design language with the bundled fonts (no Minecraft files
//! are read before Play) and answers the pointer; the game's `launcher_app` runs it.
use crate::mod_list::{self, ModList};
use crate::ui_sounds::{self, Sfx};
use crate::ui_theme::{Face, Ui, color};
use horizon_mods::index::{self, Index, Kind, Project, Version};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

/// Where the registry publishes its index (the desktop launcher's `browser::horizon::INDEX_URL`).
pub const INDEX_URL: &str = "https://horizon-rust.github.io/horizon-mods/index.json";
/// The Minecraft version this game plays: registry versions for it are offered.
pub const GAME: &str = "26.3";
/// The instances other than the default, one folder each.
pub const INSTANCES: &str = "instances";
/// The mod library: `.hmod` files the player adds, and the ones downloaded.
pub const LIBRARY: &str = "mods";
/// Native mods waiting for the Mac to build them into the app.
pub const NATIVE_QUEUE: &str = "native-mods.json";
/// The launcher's own state: the instance picked last.
const STATE: &str = "launcher.json";
/// An instance's name, in its folder.
const INSTANCE_FILE: &str = "instance.json";
/// Folders every instance shares with the default one (links to the game folder's).
pub const SHARED: [&str; 4] = ["saves", "resourcepacks", "shaderpacks", "screenshots"];
/// Settings a new instance starts from: the default instance's.
const COPIED: [&str; 2] = ["options.txt", "horizon.txt"];
/// The largest file the registry lists.
const MAX_FILE: u64 = 64 << 20;

/// Whether the game starts in the launcher: on iPhone and iPad (no desktop launcher there) when
/// nothing on the command line picks a world or server; elsewhere with `--launcher`.
pub fn wanted() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--launcher") {
        return true;
    }
    cfg!(target_os = "ios") && args.is_empty()
}

/// Whether the game files (prepared from the player's own Minecraft: Java Edition) are there:
/// inside the app (`GameFiles/`, a build that carries them) or in Documents' `resources/`.
pub fn game_files_present(root: &Path) -> bool {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("GameFiles")))
        .is_some_and(|d| d.join("horizon-resources.json").is_file());
    bundled || root.join("resources").join("horizon-resources.json").is_file() || !cfg!(target_os = "ios")
}

/// Every built-in native mod starts switched off on a phone; the player turns on the ones they
/// want, per instance (launcher Mods tab or Options › Mods). Switches off the built-in mods an
/// instance hasn't decided about yet, once per mod: `mobileDefaults` in launcher.json remembers
/// what was applied, so a player's switch stays and a mod added by a later build starts off too.
pub fn apply_mobile_defaults(home: &Home, instance: &Instance) {
    let built: Vec<String> = built_in_natives().into_iter().map(|(id, _)| id).collect();
    let key = format!("mobileDefaults.{}", instance.id);
    let mut applied: Vec<String> = home.state()[&key]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut list = ModList::load(&instance.dir);
    let mut changed = false;
    for id in &built {
        if !applied.iter().any(|a| a == id) {
            if !list.enabled.contains(id) {
                list.disabled.insert(id.clone());
                changed = true;
            }
            applied.push(id.clone());
        }
    }
    if changed {
        list.save(&instance.dir);
    }
    home.set_state(&key, serde_json::json!(applied));
}

/// The built-in mods' sections, in the order the Native mods tab shows them.
const CATEGORIES: [&str; 7] = [
    "HUD & visuals", "Pack support", "Camera", "Inventory & items", "World & gameplay", "Chat & multiplayer", "Other",
];

/// Which section of [`CATEGORIES`] built-in mod `id` is listed under.
fn native_category(id: &str) -> &'static str {
    match id {
        "appleskin" | "appleskin_horizon" | "armor_status" | "basic_hud" | "blockscope" | "coords_hud"
        | "crosshair_indicator" | "fps_overlay" | "keystrokes" | "lookat" | "minimap" | "smartf3"
        | "status_effect_hud" | "toggle_sprint" | "fullbright" | "fullbright_horizon" | "entity_features" | "animated_menus" => "HUD & visuals",
        "freecam" | "freecam_plus" | "fair_freecam" | "freelook" | "zoom" | "classic_zoom" => "Camera",
        "inventory_profiles" | "itemnew" | "jei" | "recipes" | "mousetricks" | "shulker_peek"
        | "enchantmenthints" | "eatinganimation" => "Inventory & items",
        "astral_cruiser" | "biomecompass" | "carryblock" | "distant_horizons" | "light_overlay"
        | "rightharvest" | "treefall" | "veinminer" | "worldedit" | "xtoxray" | "world_sync" => "World & gameplay",
        "chatheads" | "serverify" => "Chat & multiplayer",
        "athena" | "natural_textures" | "custom_guis" | "hd_fonts" | "custom_lightmaps" | "animatica"
        | "more_mcmeta" => "Pack support",
        _ => "Other",
    }
}

/// What to tell a player whose app has no game files yet.
pub const GAME_FILES_HELP: &str = "Horizon plays with the game files of your own Minecraft: Java Edition, \
     which this app doesn't include. Prepare them with the Horizon launcher on a computer (it makes a \
     folder named 26.3 under .local/horizon-client), then copy everything inside that folder into \
     Files › On My iPhone › Horizon › resources, and press Play again.";

/// The native mods built into this game: `id@version` pairs in `HORIZON_NATIVE_MODS`, which
/// `ios/build.sh` sets when it builds mods in.
pub fn built_in_natives() -> Vec<(String, String)> {
    option_env!("HORIZON_NATIVE_MODS")
        .unwrap_or("")
        .split(',')
        .filter_map(|m| {
            let (id, version) = m.trim().split_once('@')?;
            Some((id.to_owned(), version.to_owned()))
        })
        .collect()
}

// ---- instances ----

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// The folder's name (`default` for the game folder itself).
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
}

impl Instance {
    pub fn is_default(&self) -> bool {
        self.id == DEFAULT
    }
}

pub const DEFAULT: &str = "default";

/// A mod in the library.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryMod {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub path: PathBuf,
}

/// A native mod waiting for the Mac's build, as the registry lists it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueuedNative {
    pub id: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// The game folder and what the launcher keeps in it.
#[derive(Clone, Debug)]
pub struct Home {
    pub root: PathBuf,
}

impl Home {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn state(&self) -> serde_json::Value {
        fs::read_to_string(self.root.join(STATE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({}))
    }
    fn set_state(&self, key: &str, value: serde_json::Value) {
        let mut state = self.state();
        state[key] = value;
        let _ = fs::write(
            self.root.join(STATE),
            serde_json::to_string_pretty(&state).unwrap_or_default(),
        );
    }

    /// The default instance, then the others by name.
    pub fn instances(&self) -> Vec<Instance> {
        let default_name = self.state()["defaultName"]
            .as_str()
            .unwrap_or("Horizon")
            .to_owned();
        let mut out = vec![Instance {
            id: DEFAULT.into(),
            name: default_name,
            dir: self.root.clone(),
        }];
        let mut others: Vec<Instance> = fs::read_dir(self.root.join(INSTANCES))
            .map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.is_dir())
            .filter_map(|dir| {
                let id = dir.file_name()?.to_str()?.to_owned();
                let name = fs::read_to_string(dir.join(INSTANCE_FILE))
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .and_then(|v| v["name"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| id.clone());
                Some(Instance { id, name, dir })
            })
            .collect();
        others.sort_by_key(|i| i.name.to_lowercase());
        out.extend(others);
        out
    }

    pub fn selected(&self) -> String {
        self.state()["selected"]
            .as_str()
            .unwrap_or(DEFAULT)
            .to_owned()
    }
    pub fn select(&self, id: &str) {
        self.set_state("selected", serde_json::json!(id));
    }

    /// A new instance named `name`: its own settings (a copy of the default's) and mods, the
    /// shared folders linked in.
    pub fn create(&self, name: &str) -> Result<Instance, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the instance a name.".into());
        }
        let base: String = name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .split('-')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let base = if base.is_empty() || base == DEFAULT {
            "instance".to_owned()
        } else {
            base
        };
        let parent = self.root.join(INSTANCES);
        let mut id = base.clone();
        let mut n = 2;
        while parent.join(&id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        let dir = parent.join(&id);
        fs::create_dir_all(dir.join(mod_list::DIR)).map_err(|e| e.to_string())?;
        fs::write(
            dir.join(INSTANCE_FILE),
            serde_json::json!({ "name": name }).to_string(),
        )
        .map_err(|e| e.to_string())?;
        for file in COPIED {
            let from = self.root.join(file);
            if from.is_file() {
                let _ = fs::copy(&from, dir.join(file));
            }
        }
        self.link_shared(&dir)?;
        Ok(Instance {
            id,
            name: name.to_owned(),
            dir,
        })
    }

    /// Link the shared folders into an instance's folder (again, if one went missing).
    pub fn link_shared(&self, dir: &Path) -> Result<(), String> {
        if dir == self.root {
            return Ok(());
        }
        for name in SHARED {
            let target = self.root.join(name);
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            let link = dir.join(name);
            if fs::symlink_metadata(&link).is_ok() {
                continue;
            }
            // Relative, so it survives the app's container moving (iOS moves it on updates).
            let relative = Path::new("..").join("..").join(name);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&relative, &link).map_err(|e| e.to_string())?;
            #[cfg(not(unix))]
            {
                let _ = relative;
                fs::create_dir_all(&link).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub fn rename(&self, instance: &Instance, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the instance a name.".into());
        }
        if instance.is_default() {
            self.set_state("defaultName", serde_json::json!(name));
            return Ok(());
        }
        fs::write(
            instance.dir.join(INSTANCE_FILE),
            serde_json::json!({ "name": name }).to_string(),
        )
        .map_err(|e| e.to_string())
    }

    /// Delete an instance's own files: its settings and mods. The shared folders are links,
    /// so its worlds stay.
    pub fn delete(&self, instance: &Instance) -> Result<(), String> {
        if instance.is_default() {
            return Err("The default instance stays.".into());
        }
        if !instance.dir.starts_with(self.root.join(INSTANCES)) {
            return Err("Not an instance folder.".into());
        }
        // Unlink the shared folders first so nothing can follow them.
        for name in SHARED {
            let link = instance.dir.join(name);
            if fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
                let _ = fs::remove_file(&link);
            }
        }
        fs::remove_dir_all(&instance.dir).map_err(|e| e.to_string())?;
        if self.selected() == instance.id {
            self.select(DEFAULT);
        }
        Ok(())
    }

    // ---- mods ----

    pub fn library_dir(&self) -> PathBuf {
        self.root.join(LIBRARY)
    }

    /// The library's mods (`mods/`), by name.
    pub fn library(&self) -> Vec<LibraryMod> {
        let _ = fs::create_dir_all(self.library_dir());
        let mut out: Vec<LibraryMod> = horizon_mods::find(&self.library_dir())
            .into_iter()
            .filter_map(|path| {
                let package = horizon_mods::Package::read(&path).ok()?;
                let m = package.manifest;
                Some(LibraryMod {
                    id: m.id,
                    name: m.name,
                    version: m.version,
                    description: m.description,
                    path,
                })
            })
            .collect();
        out.sort_by_key(|m| m.name.to_lowercase());
        out
    }

    /// The ids of the content mods on in `instance`.
    pub fn enabled(&self, instance: &Instance) -> BTreeSet<String> {
        ModList::load(&instance.dir).enabled
    }

    /// Turn a library mod on (its file copied into the instance's `horizon-mods/`) or off.
    pub fn set_mod(&self, instance: &Instance, m: &LibraryMod, on: bool) -> Result<(), String> {
        let dir = instance.dir.join(mod_list::DIR);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // The copy of this mod already there, whatever its file is called.
        for path in horizon_mods::find(&dir) {
            let same = horizon_mods::Package::read(&path).is_ok_and(|p| p.manifest.id == m.id);
            if same {
                remove(&path)?;
            }
        }
        let mut list = ModList::load(&instance.dir);
        if on {
            let name = m.path.file_name().ok_or("no file name")?;
            copy(&m.path, &dir.join(name))?;
            list.enabled.insert(m.id.clone());
        } else {
            list.enabled.remove(&m.id);
        }
        list.save(&instance.dir);
        if !on && list.enabled.is_empty() && list.disabled.is_empty() && list.keys.is_empty() {
            let _ = fs::write(instance.dir.join(mod_list::FILE), "");
        }
        Ok(())
    }

    /// Whether built-in native mod `id` runs in `instance` (on unless switched off).
    pub fn native_on(&self, instance: &Instance, id: &str) -> bool {
        !ModList::load(&instance.dir).disabled.contains(id)
    }
    pub fn set_native(&self, instance: &Instance, id: &str, on: bool) {
        let mut list = ModList::load(&instance.dir);
        if on {
            list.disabled.remove(id);
        } else {
            list.disabled.insert(id.to_owned());
        }
        list.save(&instance.dir);
    }

    pub fn native_queue(&self) -> Vec<QueuedNative> {
        fs::read_to_string(self.root.join(NATIVE_QUEUE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    fn save_native_queue(&self, queue: &[QueuedNative]) -> Result<(), String> {
        fs::write(
            self.root.join(NATIVE_QUEUE),
            serde_json::to_string_pretty(queue).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }
    pub fn queue_native(&self, project: &Project, version: &Version) -> Result<(), String> {
        let mut queue = self.native_queue();
        queue.retain(|q| q.id != project.id);
        queue.push(QueuedNative {
            id: project.id.clone(),
            name: project.name.clone(),
            version: version.version.clone(),
            url: version.file.url.clone(),
            sha256: version.file.sha256.clone(),
            size: version.file.size,
        });
        self.save_native_queue(&queue)
    }
    pub fn unqueue_native(&self, id: &str) -> Result<(), String> {
        let mut queue = self.native_queue();
        queue.retain(|q| q.id != id);
        self.save_native_queue(&queue)
    }

    /// Where a registry file of `kind` goes: mods into the library, packs into the shared folders.
    pub fn target_dir(&self, kind: &Kind) -> Option<PathBuf> {
        match kind {
            Kind::Mod => Some(self.library_dir()),
            Kind::ResourcePack => Some(self.root.join("resourcepacks")),
            Kind::Shader => Some(self.root.join("shaderpacks")),
            _ => None,
        }
    }
}

fn remove(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(|e| format!("{}: {e}", path.display()))
}

/// A file, or a mod folder with everything in it.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if from.is_dir() {
        fs::create_dir_all(to).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to)
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", from.display()))
    }
}

// ---- the registry ----

#[derive(Clone, Debug, Default)]
pub enum IndexState {
    #[default]
    NotLoaded,
    Loading,
    Loaded(Arc<Index>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Working,
    Done,
    Failed(String),
}

#[derive(Default)]
pub struct Registry {
    pub index: IndexState,
    /// Downloads by project id.
    pub jobs: HashMap<String, Job>,
    /// A line for the player: what finished or failed last.
    pub news: Option<(String, bool, Instant)>,
}

type Shared = Arc<Mutex<Registry>>;

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent(&format!("Horizon/{} (iOS launcher)", env!("CARGO_PKG_VERSION")))
        .build()
}

fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if !url.starts_with("https://") {
        return Err(format!("not an https address: {url}"));
    }
    let response = agent().get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("the server answered {code}"),
        ureq::Error::Transport(t) => format!("can't reach it: {t}"),
    })?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("the file is larger than the registry allows".into());
    }
    Ok(bytes)
}

/// The index, fetched again (and kept for offline use) or the copy kept last time.
fn load_index(home: &Home) -> Result<Index, String> {
    let cache = home.root.join("mod-browser").join("horizon-index.json");
    match fetch(INDEX_URL, 16 << 20).and_then(|b| String::from_utf8(b).map_err(|e| e.to_string()))
    {
        Ok(text) => {
            let index = Index::parse(&text)?;
            if let Some(dir) = cache.parent() {
                let _ = fs::create_dir_all(dir);
            }
            let _ = fs::write(&cache, &text);
            Ok(index)
        }
        Err(e) => {
            let kept = fs::read_to_string(&cache)
                .map_err(|_| format!("The mod list can't be loaded: {e}"))?;
            Index::parse(&kept)
        }
    }
}

/// The version of `project` to install: the newest for this game not taken down.
pub fn pick<'a>(index: &Index, project: &'a Project) -> Option<&'a Version> {
    index.installable(project, GAME, horizon_mods::api_level::LEVEL)
}

/// Download, check and install one registry file (not native mods: those are queued).
fn install(home: &Home, index: &Index, project: &Project, version: &Version) -> Result<PathBuf, String> {
    let target = home
        .target_dir(&project.kind)
        .ok_or_else(|| format!("A {} can't be installed here.", project.kind.name()))?;
    let name = &version.file.name;
    if name.contains('/') || name.contains('\\') || name.starts_with('.') {
        return Err("The registry lists a bad file name.".into());
    }
    let staging = home.root.join("mod-browser").join("downloads");
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let partial = staging.join(name);
    let bytes = fetch(&version.file.url, MAX_FILE.min(version.file.size))?;
    fs::write(&partial, bytes).map_err(|e| e.to_string())?;
    if let Err(e) = index::check_file(index, project, version, &partial) {
        let _ = fs::remove_file(&partial);
        return Err(e);
    }
    fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    // An older version of the same mod leaves the library.
    if project.kind == Kind::Mod {
        for m in home.library() {
            if m.id == project.id {
                let _ = remove(&m.path);
            }
        }
    }
    let to = target.join(name);
    fs::rename(&partial, &to)
        .or_else(|_| fs::copy(&partial, &to).map(|_| ()))
        .map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&partial);
    Ok(to)
}

// ---- the screen ----

/// What the launcher asks the game to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Play this instance: its folder becomes the game folder.
    Play(Instance),
    /// Open this page in the browser (Microsoft's sign-in page).
    OpenUrl(String),
    /// Put this on the clipboard (the sign-in code).
    CopyText(String),
    /// Install this app update: its .ipa to SideStore or AltStore, else its release page.
    InstallUpdate { ipa: String, page: String },
    /// Share this file (the iPhone's share sheet; elsewhere its folder opens).
    ShareFile(PathBuf),
    /// Exit: close the app (iPhone: to the home screen first).
    Quit,
    /// Paste (a long press in a text box): the clipboard's text into `type_text`.
    Paste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    /// The Microsoft account and the game files.
    Setup,
    Mods,
    Browse,
    Native,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Content,
    Packs,
    Shaders,
    Native,
    /// Resource and shader packs from modrinth.com.
    Modrinth,
}

#[derive(Clone, Debug, PartialEq)]
enum Modal {
    /// Typing a name: a new instance (None) or a new name for one.
    Name {
        rename: Option<String>,
        text: String,
    },
    ConfirmDelete(String),
    /// A message with an OK button.
    Notice(String),
    /// The app must be reopened (content mods load once per run): Close Horizon or Cancel.
    Reopen(String),
    /// The last run ended in a world without leaving it (a crash): Start Safely or Normal.
    SafeStart,
    /// A mod's settings (`mod_config`), the entries in `Launcher::mod_settings`.
    ModSettings { id: String, title: String },
    /// Typing a text setting's new value (back to the settings after).
    SettingText { id: String, title: String, index: usize, text: String },
    /// Typing the mod compiler's address (host:port).
    CompilerAddress(String),
    /// A mod's page: its name, what kind it is, and everything its description says.
    Details {
        title: String,
        badge: String,
        body: String,
    },
}

/// What a tap on a spot does (recorded while drawing, tested on the next tap).
#[derive(Clone, Debug, PartialEq)]
enum Hit {
    /// The mod page's Settings, and a setting's toggle, − / + and text field.
    ModSettings(String),
    SettingToggle(usize),
    SettingStep(usize, bool),
    SettingEdit(usize),
    Select(String),
    NewInstance,
    Play,
    Rename,
    Delete,
    /// The instance's performance preset (the iPhone page's), the next one.
    Preset,
    Tab(Tab),
    Filter(Filter),
    ToggleMod(usize, bool),
    Get(String),
    Unqueue(String),
    ToggleNative(String, bool),
    /// The built-in mods' search field.
    Search,
    /// A mod's row: its description, in full.
    Details(String),
    SignIn,
    SignOut,
    /// Open Microsoft's sign-in page (and copy the code).
    OpenSignIn(String, String),
    DownloadFiles,
    Retry,
    ModalOk,
    ModalCancel,
    /// Swallows taps on the modal's card.
    Nothing,
    /// The app update's banner: install it now, or not this version.
    UpdateNow,
    UpdateLater,
    /// Beside Play: check for an app update now. About: Auto-update on or off; the update line
    /// (Release or Nightly).
    CheckUpdate,
    ToggleAutoUpdate,
    ToggleChannel,
    /// About: zip the logs and share them.
    SendLog,
    /// Modrinth: resource packs or shaders; get one; search again.
    ModrinthKind(crate::modrinth::PackKind),
    ModrinthGet(String),
    ModrinthRetry,
    /// Modrinth's order, a group (tag) on or off, all groups off, "26.3 only", the groups
    /// shown or hidden, the next (true) or previous page, the page size.
    ModrinthSort(crate::modrinth::Sort),
    ModrinthGroup(String),
    ModrinthAnyGroup,
    ModrinthThisVersion,
    ModrinthGroups,
    ModrinthPage(bool),
    ModrinthPerPage,
    /// Skin card: pick from Photos (true) or Files, switch arms, use the picked skin, drop it.
    SkinPick(bool),
    SkinArms,
    SkinUpload,
    SkinCancel,
    /// About › App icon: an alternate's name, `None` the main icon.
    AppIcon(Option<&'static str>),
    /// Native mods: the mod compiler's address, build with the wish list, install the build.
    CompilerAddress,
    CompilerBuild,
    CompilerInstall,
    /// The sidebar's Exit.
    Exit,
}

/// How long a finger rests in a text box before Paste shows (iOS's long press).
const HOLD_TO_PASTE: f32 = 0.45;

/// The home screen icons (`ios/tools/app_icons.py` makes the `AppIcon-<name>` sets): name, and
/// background, upper bars, lower bars, horizon line (0xRRGGBB).
const APP_ICONS: [(Option<&str>, [u32; 4]); 8] = [
    (None, [0x16181F, 0xECEDF3, 0x63656C, 0x9A86FF]),
    (Some("Light"), [0xFAF9F5, 0x262624, 0xA9A69C, 0x9A86FF]),
    (Some("Terracotta"), [0x262624, 0xFAF9F5, 0x6E6B63, 0xD97757]),
    (Some("Sunset"), [0x2B1A2E, 0xFFD9AE, 0x7A4E6B, 0xFF7A59]),
    (Some("Grass"), [0x3E6B2A, 0xEAF6DC, 0x6B4A2E, 0x9BDB57]),
    (Some("Ocean"), [0x0E2233, 0xE6F4FF, 0x4A6B85, 0x3FC1E8]),
    (Some("Blossom"), [0x2A1625, 0xFFE6F2, 0x7D5470, 0xFF7EB6]),
    (Some("Mono"), [0x000000, 0xFFFFFF, 0x5A5A5A, 0xBDBDBD]),
];

/// An app icon at `(x, y)`, `size` dp square.
fn app_icon(ui: &mut Ui, x: f32, y: f32, size: f32, c: [u32; 4]) {
    let k = size / 1024.0;
    ui.rounded(x, y, size, size, size * 0.22, color::hex(c[0], 255));
    for bx in [256.0, 640.0] {
        ui.rounded(x + bx * k, y + 192.0 * k, 128.0 * k, 256.0 * k, 0.0, color::hex(c[1], 255));
        ui.rounded(x + bx * k, y + 512.0 * k, 128.0 * k, 256.0 * k, 0.0, color::hex(c[2], 255));
    }
    ui.rounded(x, y + 448.0 * k, size, 64.0 * k, 0.0, color::hex(c[3], 255));
}

/// A scrolling list's offset, with a fling after the finger lets go.
#[derive(Clone, Copy, Debug, Default)]
struct Scroll {
    offset: f32,
    velocity: f32,
    max: f32,
}

pub struct Launcher {
    pub home: Home,
    instances: Vec<Instance>,
    selected: String,
    library: Vec<LibraryMod>,
    enabled: BTreeSet<String>,
    queue: Vec<QueuedNative>,
    tab: Tab,
    filter: Filter,
    modal: Option<Modal>,
    /// The built-in mods' search text, and whether its field has the keyboard.
    search: String,
    search_focused: bool,
    registry: Shared,
    hits: Vec<([f32; 4], Hit)>,
    /// The list area (dp) and its scroll per tab.
    list_area: [f32; 4],
    scroll: HashMap<Tab, Scroll>,
    /// The pointer in dp, where it went down, whether it is dragging, the last move's time.
    pointer: (f32, f32),
    down: Option<(f32, f32)>,
    dragging: bool,
    last_move: Option<(Instant, f32)>,
    /// Animated values: the tab underline's x and width, the selection's y.
    tab_anim: Option<(f32, f32)>,
    select_anim: Option<f32>,
    started: Instant,
    frame: Instant,
    /// The news line last sounded.
    heard: Option<Instant>,
    /// Play was pressed: when, the instance, and where the Play button was (dp).
    launching: Option<(Instant, Instance, (f32, f32))>,
    /// The Play button's centre as last drawn.
    play_at: (f32, f32),
    /// The Play animation's whoosh was heard.
    whooshed: bool,
    /// The registry's index as kept last time it loaded (descriptions while offline).
    kept_index: Option<Arc<Index>>,
    /// How far a mod's page is scrolled (dp) and how far it can go.
    modal_scroll: (f32, f32),
    /// The open mod page's id (for its Settings button) and the settings being edited.
    details_id: Option<String>,
    mod_settings: Vec<crate::mod_config::Entry>,
    /// The game files' download from Mojang.
    download: crate::game_files::Shared,
    /// The sign-in code put on the clipboard last.
    copied_code: Option<String>,
    /// Actions for the app besides the one a tap returns (the code copied before the page opens).
    pending_actions: Vec<Action>,
    modrinth: crate::modrinth::Shared,
    /// The Modrinth search shown (its words follow the search field once typed).
    modrinth_query: crate::modrinth::Query,
    /// The Modrinth groups' chips are shown.
    modrinth_groups: bool,
    /// The packs installed from Modrinth, for the kind and the count of finished installs.
    modrinth_installed: Option<(crate::modrinth::PackKind, usize, HashMap<String, String>)>,
    /// Setup's height as last drawn (its list scrolls).
    setup_height: f32,
    /// The Skin card (`skin_change`): the account's skin and a picked one.
    skin: crate::skin_change::Shared,
    /// When the pointer went down (a long press in a text box offers Paste).
    down_at: Option<Instant>,
    /// The Paste bubble a long press opened (dp rect).
    paste_bubble: Option<[f32; 4]>,
    /// The selected instance's performance preset as last read from its `horizon-phone.txt`.
    preset_cache: Option<(String, crate::phone::PhonePreset)>,
    /// The app's update check (`app_update`), kept for the run; its settings.
    update: crate::app_update::Shared,
    update_prefs: crate::app_update::Prefs,
    /// The offered version's banner: when it first showed (Auto-update's countdown), and
    /// whether it was answered (Later, or handed to the installer).
    update_shown: Option<(String, Instant)>,
    update_answered: Option<String>,
    /// The mod compiler (`mod_compiler`): its address and the build asked for.
    compiler_address: String,
    compiler: crate::mod_compiler::Shared,
    /// The last check was asked for in About: its result shows even for a skipped version.
    update_manual: bool,
}

/// The update check's state for the whole run (the launcher is made again after each game):
/// it checks once a run.
fn update_state(channel: crate::app_update::Channel) -> crate::app_update::Shared {
    static STATE: std::sync::OnceLock<crate::app_update::Shared> = std::sync::OnceLock::new();
    STATE
        .get_or_init(|| {
            let state = crate::app_update::Shared::default();
            if let Some(version) = crate::app_update::current_version() {
                crate::app_update::start(state.clone(), version, channel);
            }
            state
        })
        .clone()
}

/// Seconds Auto-update counts down before handing the update over (Later stops it).
const UPDATE_COUNTDOWN: f32 = 5.0;

/// What the launcher shows about a mod.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModInfo {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub description: String,
    pub authors: String,
    pub license: String,
    pub source: String,
}

/// Markdown as plain text for the launcher's mod pages: no headings' hashes, emphasis, code
/// marks, images or link targets; list items keep a bullet.
pub fn plain_markdown(text: &str) -> String {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            continue;
        }
        if t.starts_with("![") || t.starts_with("<img") || t.starts_with("<!--") {
            continue;
        }
        let t = t.trim_start_matches('#').trim_start();
        let t = match t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            Some(rest) => format!("• {rest}"),
            None => t.to_owned(),
        };
        // [text](target) -> text
        let mut line = String::with_capacity(t.len());
        let mut rest = t.as_str();
        while let Some(open) = rest.find('[') {
            let Some(close) = rest[open..].find("](").map(|c| open + c) else {
                break;
            };
            let Some(end) = rest[close..].find(')').map(|e| close + e) else {
                break;
            };
            line.push_str(&rest[..open]);
            line.push_str(&rest[open + 1..close]);
            rest = &rest[end + 1..];
        }
        line.push_str(rest);
        let line: String = line.replace("**", "").replace("__", "").replace('`', "");
        if line.is_empty() && out.last().is_some_and(|l: &String| l.is_empty()) {
            continue;
        }
        out.push(line);
    }
    out.join("\n").trim().to_owned()
}

/// How long the Play animation runs before the game starts loading.
pub const LAUNCH: f32 = 1.0;

const SIDEBAR: f32 = 280.0;
const PAD: f32 = 24.0;
const ROW: f32 = 64.0;
const GAP: f32 = 8.0;

impl Launcher {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let home = Home::new(root);
        let _ = fs::create_dir_all(home.library_dir());
        for name in SHARED {
            let _ = fs::create_dir_all(home.root.join(name));
        }
        let home_root = home.root.clone();
        let mut launcher = Self {
            selected: home.selected(),
            home,
            instances: Vec::new(),
            library: Vec::new(),
            enabled: BTreeSet::new(),
            queue: Vec::new(),
            tab: Tab::Mods,
            search: String::new(),
            search_focused: false,
            filter: Filter::All,
            modal: None,
            registry: Arc::default(),
            hits: Vec::new(),
            list_area: [0.0; 4],
            scroll: HashMap::new(),
            pointer: (0.0, 0.0),
            down: None,
            dragging: false,
            last_move: None,
            tab_anim: None,
            select_anim: None,
            started: Instant::now(),
            frame: Instant::now(),
            heard: None,
            launching: None,
            play_at: (0.0, 0.0),
            whooshed: false,
            kept_index: None,
            modal_scroll: (0.0, 0.0),
            details_id: None,
            mod_settings: Vec::new(),
            copied_code: None,
            pending_actions: Vec::new(),
            modrinth: Arc::default(),
            modrinth_query: crate::modrinth::Query::new(crate::modrinth::PackKind::Resource),
            modrinth_groups: false,
            modrinth_installed: None,
            update: update_state(crate::app_update::Prefs::load(&home_root).channel),
            update_prefs: crate::app_update::Prefs::load(&home_root),
            update_shown: None,
            update_answered: None,
            compiler_address: String::new(),
            compiler: Default::default(),
            update_manual: false,
            setup_height: 400.0,
            skin: Default::default(),
            down_at: None,
            paste_bubble: None,
            preset_cache: None,
            download: Default::default(),
        };
        // No game files yet: the launcher opens on Setup (sign in, download).
        if !game_files_present(&launcher.home.root) {
            launcher.tab = Tab::Setup;
        }
        launcher.kept_index = fs::read_to_string(launcher.home.root.join("mod-browser").join("horizon-index.json"))
            .ok()
            .and_then(|t| Index::parse(&t).ok())
            .map(Arc::new);
        launcher.refresh();
        launcher
    }

    /// Read the instances, library and queue again.
    pub fn refresh(&mut self) {
        self.instances = self.home.instances();
        if !self.instances.iter().any(|i| i.id == self.selected) {
            self.selected = DEFAULT.into();
        }
        for instance in &self.instances {
            let _ = self.home.link_shared(&instance.dir);
        }
        self.library = self.home.library();
        for instance in &self.instances {
            apply_mobile_defaults(&self.home, instance);
        }
        self.enabled = self.home.enabled(self.current());
        self.queue = self.home.native_queue();
    }

    pub fn current(&self) -> &Instance {
        self.instances
            .iter()
            .find(|i| i.id == self.selected)
            .unwrap_or(&self.instances[0])
    }

    /// The last run crashed in a world: ask about a safe start.
    pub fn offer_safe_start(&mut self) {
        self.modal = Some(Modal::SafeStart);
    }

    /// Open a tab (as its tap does).
    pub fn open_tab(&mut self, tab: Tab) {
        self.tap(Hit::Tab(tab));
    }

    /// Whether a text field is open (the on-screen keyboard should show).
    pub fn wants_keyboard(&self) -> bool {
        matches!(self.modal, Some(Modal::Name { .. } | Modal::SettingText { .. } | Modal::CompilerAddress(_)))
            || (self.search_focused && self.modal.is_none())
    }

    /// What to do now that the Play animation has run (the game starts behind its last frame).
    pub fn take_action(&mut self) -> Option<Action> {
        if !self.pending_actions.is_empty() {
            return Some(self.pending_actions.remove(0));
        }
        let (at, instance, _) = self.launching.as_ref()?;
        (at.elapsed().as_secs_f32() >= LAUNCH).then(|| Action::Play(instance.clone()))
    }

    /// Play needs the app reopened: say why, with a button that closes it.
    pub fn show_reopen(&mut self, why: String) {
        self.launching = None;
        ui_sounds::play(Sfx::Error);
        self.modal = Some(Modal::Reopen(why));
    }

    /// Play failed: say why.
    pub fn show_error(&mut self, error: String) {
        self.launching = None;
        ui_sounds::play(Sfx::Error);
        self.modal = Some(Modal::Notice(error));
    }

    fn load_registry(&mut self) {
        {
            let mut r = self.registry.lock().unwrap();
            if matches!(r.index, IndexState::Loading | IndexState::Loaded(_)) {
                return;
            }
            r.index = IndexState::Loading;
        }
        let shared = self.registry.clone();
        let home = self.home.clone();
        std::thread::spawn(move || {
            let state = match load_index(&home) {
                Ok(index) => IndexState::Loaded(Arc::new(index)),
                Err(e) => IndexState::Failed(e),
            };
            shared.lock().unwrap().index = state;
        });
    }

    fn get(&mut self, id: &str) {
        let IndexState::Loaded(index) = self.registry.lock().unwrap().index.clone() else {
            return;
        };
        let Some(project) = index.project(id).cloned() else {
            return;
        };
        let Some(version) = pick(&index, &project).cloned() else {
            self.modal = Some(Modal::Notice(format!(
                "{} has no version for Minecraft {GAME}.",
                project.name
            )));
            return;
        };
        if project.kind == Kind::NativeMod {
            match self.home.queue_native(&project, &version) {
                Ok(()) => {
                    self.queue = self.home.native_queue();
                    self.news(
                        format!(
                            "{} is on the wish list: native mods arrive with app updates.",
                            project.name
                        ),
                        false,
                    );
                }
                Err(e) => self.news(e, true),
            }
            return;
        }
        if project.kind == Kind::Modpack {
            self.modal = Some(Modal::Notice(
                "Modpacks can't be installed on iPhone yet: install their mods one by one.".into(),
            ));
            return;
        }
        self.registry
            .lock()
            .unwrap()
            .jobs
            .insert(project.id.clone(), Job::Working);
        let shared = self.registry.clone();
        let home = self.home.clone();
        let instance = self.current().clone();
        std::thread::spawn(move || {
            let result = install(&home, &index, &project, &version).and_then(|path| {
                // A downloaded mod turns on in the instance it was got for.
                if project.kind == Kind::Mod {
                    let m = home
                        .library()
                        .into_iter()
                        .find(|m| m.path == path)
                        .ok_or("the mod can't be read after download")?;
                    home.set_mod(&instance, &m, true)?;
                }
                Ok(())
            });
            let mut r = shared.lock().unwrap();
            let (job, line) = match result {
                Ok(()) => (
                    Job::Done,
                    match project.kind {
                        Kind::Mod => format!("{} is installed and on in {}.", project.name, instance.name),
                        Kind::ResourcePack => format!(
                            "{} is in your resource packs: turn it on in Options > Resource Packs.",
                            project.name
                        ),
                        _ => format!(
                            "{} is in your shader packs: pick it in Video Settings > Shader Packs.",
                            project.name
                        ),
                    },
                ),
                Err(e) => (Job::Failed(e.clone()), format!("{}: {e}", project.name)),
            };
            let failed = matches!(job, Job::Failed(_));
            r.jobs.insert(project.id.clone(), job);
            r.news = Some((line, failed, Instant::now()));
        });
    }

    fn news(&mut self, line: String, failed: bool) {
        self.registry.lock().unwrap().news = Some((line, failed, Instant::now()));
    }

    // ---- input ----

    /// The pointer moved (dp).
    pub fn pointer_moved(&mut self, at: (f32, f32)) {
        let dy = at.1 - self.pointer.1;
        self.pointer = at;
        if let Some(down) = self.down {
            if !self.dragging && ((at.0 - down.0).powi(2) + (at.1 - down.1).powi(2)).sqrt() > 8.0 {
                self.dragging = true;
            }
            if self.dragging && matches!(self.modal, Some(Modal::Details { .. } | Modal::ModSettings { .. })) {
                let (offset, max) = &mut self.modal_scroll;
                *offset = (*offset - dy).clamp(0.0, *max);
            } else if self.dragging && self.modal.is_none() && inside(self.list_area, down) {
                let now = Instant::now();
                let s = self.scroll.entry(self.tab).or_default();
                s.offset = (s.offset - dy).clamp(-60.0, s.max + 60.0);
                if let Some((t, _)) = self.last_move {
                    let dt = now.duration_since(t).as_secs_f32().max(1.0 / 240.0);
                    s.velocity = s.velocity * 0.3 + (-dy / dt) * 0.7;
                }
                self.last_move = Some((now, dy));
            }
        }
    }

    pub fn pointer_down(&mut self, at: (f32, f32)) {
        if self.launching.is_some() {
            return;
        }
        self.pointer = at;
        self.down = Some(at);
        self.down_at = Some(Instant::now());
        self.dragging = false;
        self.last_move = None;
        self.scroll.entry(self.tab).or_default().velocity = 0.0;
    }

    /// The pointer went up: a tap when it didn't drag.
    pub fn pointer_up(&mut self, at: (f32, f32)) -> Option<Action> {
        self.pointer = at;
        if self.launching.is_some() {
            return None;
        }
        let down = self.down.take();
        let held = self.down_at.take().map_or(0.0, |t| t.elapsed().as_secs_f32());
        // The Paste bubble: a tap on it pastes, any other tap closes it.
        if let Some(r) = self.paste_bubble.take() {
            if !self.dragging && inside(r, at) && down.is_some_and(|d| inside(r, d)) {
                ui_sounds::play(Sfx::Tap);
                return Some(Action::Paste);
            }
        }
        // A long, still press while typing: Paste shows above the finger, as in iOS.
        // Not on a button (holding OK stays OK).
        let on_button = self
            .hits
            .iter()
            .any(|(r, h)| inside(*r, at) && !matches!(h, Hit::Search | Hit::Nothing));
        if !self.dragging && held >= HOLD_TO_PASTE && self.wants_keyboard() && !on_button {
            ui_sounds::play(Sfx::Tap);
            self.paste_bubble = Some([at.0 - 40.0, (at.1 - 58.0).max(4.0), 80.0, 38.0]);
            return None;
        }
        if self.dragging {
            self.dragging = false;
            // No fling when the finger rested before letting go.
            if self
                .last_move
                .is_none_or(|(t, _)| t.elapsed().as_secs_f32() > 0.08)
            {
                self.scroll.entry(self.tab).or_default().velocity = 0.0;
            }
            return None;
        }
        let down = down?;
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| inside(*r, at) && inside(*r, down))
            .map(|(_, h)| h.clone())?;
        self.tap(hit)
    }

    /// A wheel or trackpad scroll over the list (dp, positive = down).
    pub fn scroll_by(&mut self, amount: f32) {
        if matches!(self.modal, Some(Modal::Details { .. } | Modal::ModSettings { .. })) {
            let (offset, max) = &mut self.modal_scroll;
            *offset = (*offset + amount).clamp(0.0, *max);
            return;
        }
        let s = self.scroll.entry(self.tab).or_default();
        s.offset = (s.offset + amount).clamp(0.0, s.max);
    }

    fn tap(&mut self, hit: Hit) -> Option<Action> {
        if hit != Hit::Search {
            self.search_focused = false;
        }
        let sound = match &hit {
            Hit::Select(_) | Hit::Filter(_) | Hit::Retry | Hit::Get(_) => Some(Sfx::Tap),
            Hit::NewInstance | Hit::Rename | Hit::Delete | Hit::Details(_) => Some(Sfx::Open),
            Hit::Preset | Hit::SkinPick(_) | Hit::SkinArms | Hit::AppIcon(_) => Some(Sfx::Tap),
            Hit::SkinUpload => Some(Sfx::Play),
            Hit::SkinCancel => Some(Sfx::Close),
            Hit::SignIn | Hit::DownloadFiles | Hit::OpenSignIn(..) => Some(Sfx::Tap),
            Hit::SignOut => Some(Sfx::Close),
            Hit::Play => Some(Sfx::Play),
            Hit::Tab(tab) if *tab != self.tab => Some(Sfx::Tab),
            Hit::ToggleMod(_, on) | Hit::ToggleNative(_, on) => {
                Some(if *on { Sfx::ToggleOn } else { Sfx::ToggleOff })
            }
            Hit::Unqueue(_) | Hit::ModalCancel => Some(Sfx::Close),
            Hit::ModalOk => Some(Sfx::Tap),
            _ => None,
        };
        if let Some(sfx) = sound {
            ui_sounds::play(sfx);
        }
        match hit {
            Hit::Search => {
                self.search_focused = true;
            }
            Hit::Preset => {
                let dir = self.current().dir.clone();
                let next = next_preset(&dir);
                self.preset_cache = Some((self.selected.clone(), next));
            }
            Hit::Select(id) => {
                if self.selected != id {
                    self.selected = id.clone();
                    self.home.select(&id);
                    self.enabled = self.home.enabled(self.current());
                }
            }
            Hit::NewInstance => {
                self.modal = Some(Modal::Name {
                    rename: None,
                    text: String::new(),
                })
            }
            Hit::Rename => {
                let current = self.current();
                self.modal = Some(Modal::Name {
                    rename: Some(current.id.clone()),
                    text: current.name.clone(),
                })
            }
            Hit::Delete => self.modal = Some(Modal::ConfirmDelete(self.selected.clone())),
            Hit::Play if !game_files_present(&self.home.root) => {
                let _ = fs::create_dir_all(self.home.root.join("resources"));
                // Setup says what's missing and gets what it can.
                self.tab = Tab::Setup;
            }
            Hit::Play => {
                // The game starts once the Play animation has covered the screen (`take_action`).
                self.home.select(&self.selected);
                if self.launching.is_none() {
                    self.launching = Some((Instant::now(), self.current().clone(), self.play_at));
                    self.whooshed = false;
                }
            }
            Hit::Tab(tab) => {
                self.tab = tab;
                if tab != Tab::Mods {
                    self.load_registry();
                }
                if tab == Tab::Mods {
                    self.library = self.home.library();
                    self.enabled = self.home.enabled(self.current());
                }
            }
            Hit::Filter(f) => {
                self.filter = f;
                self.scroll.entry(Tab::Browse).or_default().offset = 0.0;
            }
            Hit::ToggleMod(i, on) => {
                if let Some(m) = self.library.get(i).cloned() {
                    let instance = self.current().clone();
                    match self.home.set_mod(&instance, &m, on) {
                        Ok(()) => self.enabled = self.home.enabled(&instance),
                        Err(e) => self.news(e, true),
                    }
                }
            }
            Hit::Get(id) => self.get(&id),
            Hit::Unqueue(id) => {
                let _ = self.home.unqueue_native(&id);
                self.queue = self.home.native_queue();
            }
            Hit::ToggleNative(id, on) => {
                let instance = self.current().clone();
                self.home.set_native(&instance, &id, on);
            }
            Hit::SignIn => crate::msa::start_sign_in(),
            Hit::SignOut => {
                crate::msa::sign_out();
                crate::skin_change::forget(&self.skin);
            }
            Hit::SkinPick(photos) => {
                if !crate::phone::ios::pick_image(photos) {
                    self.news("Picking a skin works in the iPhone app.".to_owned(), true);
                }
            }
            Hit::SkinArms => {
                let mut s = self.skin.lock().unwrap();
                s.slim = !s.slim;
            }
            Hit::SkinUpload => crate::skin_change::upload(&self.skin),
            Hit::Exit => {
                ui_sounds::play(Sfx::Close);
                return Some(Action::Quit);
            }
            Hit::SkinCancel => {
                let mut s = self.skin.lock().unwrap();
                s.picked = None;
                s.status = crate::skin_change::Status::Idle;
            }
            Hit::AppIcon(name) => {
                if !crate::phone::ios::set_app_icon(name) {
                    self.news("This device can't change the app's icon.".to_owned(), true);
                }
            }
            Hit::OpenSignIn(url, code) => {
                self.copied_code = Some(code.clone());
                // The code goes on the clipboard first, so it can be pasted on the page.
                self.pending_actions.push(Action::CopyText(code));
                return Some(Action::OpenUrl(url));
            }
            Hit::DownloadFiles => {
                crate::game_files::start(self.home.root.join("resources"), self.download.clone());
            }
            Hit::Details(id) => {
                self.modal = Some(self.details(&id));
                self.modal_scroll = (0.0, 0.0);
                self.details_id = Some(id);
            }
            Hit::ModSettings(id) => {
                let title = match &self.modal {
                    Some(Modal::Details { title, .. }) => title.clone(),
                    _ => id.clone(),
                };
                self.mod_settings = crate::mod_config::load(&self.current().dir, &id);
                self.modal = Some(Modal::ModSettings { id, title });
                self.modal_scroll = (0.0, 0.0);
            }
            Hit::SettingToggle(i) | Hit::SettingStep(i, _) => {
                if let Some(entry) = self.mod_settings.get_mut(i) {
                    let value = match (&entry.value, &hit_step(&hit)) {
                        (crate::mod_config::Value::Bool(b), _) => crate::mod_config::Value::Bool(!b),
                        (v, Some(up)) => v.stepped(*up),
                        (v, None) => v.clone(),
                    };
                    if let Err(e) = crate::mod_config::set(entry, value) {
                        self.news(format!("Couldn't save: {e}"), true);
                    }
                }
            }
            Hit::SettingEdit(i) => {
                if let (Some(entry), Some(Modal::ModSettings { id, title })) = (self.mod_settings.get(i), self.modal.clone()) {
                    let text = match &entry.value {
                        crate::mod_config::Value::Text(t) => t.clone(),
                        other => other.shown(),
                    };
                    self.modal = Some(Modal::SettingText { id, title, index: i, text });
                }
            }
            Hit::Retry => {
                self.registry.lock().unwrap().index = IndexState::NotLoaded;
                self.load_registry();
            }
            Hit::ModalOk => self.modal_ok(),
            Hit::ModalCancel => {
                self.modal = match self.modal.take() {
                    Some(Modal::SettingText { id, title, .. }) => Some(Modal::ModSettings { id, title }),
                    _ => None,
                };
            }
            Hit::Nothing => {}
            Hit::CompilerAddress => {
                ui_sounds::play(Sfx::Open);
                self.modal = Some(Modal::CompilerAddress(self.compiler_address()));
            }
            Hit::CompilerBuild => {
                ui_sounds::play(Sfx::Play);
                let built: BTreeSet<String> = built_in_natives().into_iter().map(|(id, _)| id).collect();
                let queue: Vec<QueuedNative> =
                    self.queue.iter().filter(|q| !built.contains(&q.id)).cloned().collect();
                if queue.is_empty() {
                    self.modal = Some(Modal::Notice(
                        "Your wish list is empty. Wish for native mods on Get mods › Native first; \
                         the compiler builds the app with them."
                            .into(),
                    ));
                } else {
                    let address = self.compiler_address();
                    crate::mod_compiler::build(&self.compiler, &address, queue, self.home.root.join("compiler"));
                }
            }
            Hit::CompilerInstall => {
                ui_sounds::play(Sfx::Tap);
                if let crate::mod_compiler::Stage::Ready(path) = self.compiler.lock().unwrap().stage.clone() {
                    self.modal = Some(Modal::Details {
                        title: "Install your build".into(),
                        badge: "Mod compiler".into(),
                        body: "In the share sheet pick LiveContainer (or SideStore / AltStore).\n\n\
                               LiveContainer: choose Replace, not Install as new, so your worlds and \
                               settings stay."
                            .into(),
                    });
                    return Some(Action::ShareFile(path));
                }
            }
            Hit::UpdateNow => return self.install_update(),
            Hit::UpdateLater => {
                ui_sounds::play(Sfx::Close);
                if let Some((version, _)) = &self.update_shown {
                    self.update_answered = Some(version.clone());
                    self.update_prefs.skip = Some(version.clone());
                    self.update_prefs.save(&self.home.root);
                }
            }
            Hit::CheckUpdate => {
                ui_sounds::play(Sfx::Tap);
                match crate::app_update::current_version() {
                    Some(version) => {
                        self.update_manual = true;
                        self.update_answered = None;
                        self.update_shown = None;
                        crate::app_update::start(self.update.clone(), version, self.update_prefs.channel);
                    }
                    None => self.news("Updates are checked in the iPhone app only.".into(), false),
                }
            }
            Hit::ToggleChannel => {
                ui_sounds::play(Sfx::Tap);
                self.update_prefs.channel = self.update_prefs.channel.other();
                self.update_prefs.save(&self.home.root);
                // Check the new line at once (quietly: the button beside Play shows the result).
                if let Some(version) = crate::app_update::current_version() {
                    self.update_answered = None;
                    self.update_shown = None;
                    crate::app_update::start(self.update.clone(), version, self.update_prefs.channel);
                }
            }
            Hit::ToggleAutoUpdate => {
                self.update_prefs.auto = !self.update_prefs.auto;
                ui_sounds::play(if self.update_prefs.auto { Sfx::ToggleOn } else { Sfx::ToggleOff });
                self.update_prefs.save(&self.home.root);
            }
            Hit::SendLog => {
                ui_sounds::play(Sfx::Tap);
                let version = crate::app_update::current_version()
                    .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
                match crate::log_bundle::write(&self.home.root, &self.current().dir.clone(), &version) {
                    Ok(path) => return Some(Action::ShareFile(path)),
                    Err(e) => self.news(e, true),
                }
            }
            Hit::ModrinthKind(kind) => {
                if self.modrinth_query.kind != kind {
                    // Groups belong to one kind.
                    self.modrinth_query.kind = kind;
                    self.modrinth_query.groups.clear();
                    self.modrinth_query.page = 0;
                }
                self.scroll.entry(Tab::Browse).or_default().offset = 0.0;
            }
            Hit::ModrinthRetry => {
                crate::modrinth::search(&self.modrinth, &self.modrinth_query);
            }
            Hit::ModrinthGet(id) => {
                ui_sounds::play(Sfx::Tap);
                let dir = self.home.root.join(self.modrinth_query.kind.folder());
                crate::modrinth::install(&self.modrinth, &id, dir);
            }
            hit @ (Hit::ModrinthSort(_)
            | Hit::ModrinthGroup(_)
            | Hit::ModrinthAnyGroup
            | Hit::ModrinthThisVersion
            | Hit::ModrinthGroups
            | Hit::ModrinthPage(_)
            | Hit::ModrinthPerPage) => {
                ui_sounds::play(Sfx::Tap);
                let q = &mut self.modrinth_query;
                let first = q.page * q.per_page;
                let page_turn = matches!(hit, Hit::ModrinthPage(_));
                let resize = hit == Hit::ModrinthPerPage;
                match hit {
                    Hit::ModrinthSort(sort) => q.sort = sort,
                    Hit::ModrinthGroup(tag) => {
                        if let Some(i) = q.groups.iter().position(|g| *g == tag) {
                            q.groups.remove(i);
                        } else {
                            q.groups.push(tag);
                        }
                    }
                    Hit::ModrinthAnyGroup => {
                        q.groups.clear();
                        q.this_version = false;
                    }
                    Hit::ModrinthThisVersion => q.this_version = !q.this_version,
                    Hit::ModrinthGroups => {
                        self.modrinth_groups = !self.modrinth_groups;
                        return None;
                    }
                    Hit::ModrinthPage(next) => {
                        q.page = if next { q.page + 1 } else { q.page.saturating_sub(1) };
                    }
                    Hit::ModrinthPerPage => {
                        let sizes = crate::modrinth::PAGE_SIZES;
                        let i = sizes.iter().position(|s| *s == q.per_page).unwrap_or(0);
                        q.per_page = sizes[(i + 1) % sizes.len()];
                    }
                    _ => {}
                }
                // A new page starts at its top; the other changes start from page one
                // (the page size keeps the first result shown).
                if resize {
                    q.page = first / q.per_page.max(1);
                } else if !page_turn {
                    q.page = 0;
                }
                self.scroll.entry(Tab::Browse).or_default().offset = 0.0;
            }
        }
        None
    }

    /// What the launcher knows about mod `id`: the built-in mods' list, the library's manifests
    /// and the registry's index (loaded, or the copy kept from last time).
    pub fn mod_info(&self, id: &str) -> ModInfo {
        let mut info = ModInfo {
            name: id.to_owned(),
            ..ModInfo::default()
        };
        if let Some((_, title, summary, description)) =
            crate::loading_screen::BUILT_IN.iter().find(|m| m.0 == id)
        {
            info.name = (*title).to_owned();
            info.summary = (*summary).to_owned();
            info.description = (*description).to_owned();
            info.authors = "LeSinclair".to_owned();
            return info;
        }
        if let Some(m) = native_credits().iter().find(|m| m["id"] == id) {
            let field = |k: &str| m[k].as_str().unwrap_or("").to_owned();
            info.name = field("name");
            info.version = field("version");
            info.summary = field("summary");
            info.description = field("description");
            info.license = field("license");
            info.source = field("source");
            info.authors = m["authors"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
        }
        if let Some(m) = self.library.iter().find(|m| m.id == id) {
            info.name = m.name.clone();
            info.version = m.version.clone();
            if info.summary.is_empty() {
                info.summary = m.description.clone();
            }
        }
        let index = match &self.registry.lock().unwrap().index {
            IndexState::Loaded(index) => Some(index.clone()),
            _ => self.kept_index.clone(),
        };
        if let Some(p) = index.as_ref().and_then(|i| i.projects.iter().find(|p| p.id == id)) {
            if info.name == id {
                info.name = p.name.clone();
            }
            if info.summary.is_empty() {
                info.summary = p.summary.clone();
            }
            if info.description.is_empty() {
                info.description = p.description.clone();
            }
            if info.authors.is_empty() {
                info.authors = p.authors.join(", ");
            }
            if info.license.is_empty() {
                info.license = p.license.clone();
            }
            if info.source.is_empty() {
                info.source = p.source.clone();
            }
            if info.version.is_empty()
                && let Some(index) = &index
            {
                info.version = pick(index, p).map(|v| v.version.clone()).unwrap_or_default();
            }
        }
        info
    }

    /// Mod `id`'s page.
    fn details(&self, id: &str) -> Modal {
        let info = self.mod_info(id);
        let badge = if crate::loading_screen::is_built_in(id) {
            "BUILT IN"
        } else if built_in_natives().iter().any(|(n, _)| n == id) {
            "NATIVE"
        } else if self.library.iter().any(|m| m.id == id) {
            "LIBRARY"
        } else {
            match self.index_kind(id) {
                Some(Kind::Mod) => "CONTENT",
                Some(Kind::ResourcePack) => "PACK",
                Some(Kind::Shader) => "SHADER",
                Some(Kind::NativeMod) => "NATIVE",
                Some(Kind::Modpack) => "MODPACK",
                _ => "MOD",
            }
        };
        let mut body = String::new();
        if !info.summary.is_empty() {
            body.push_str(&info.summary);
        }
        let description = plain_markdown(&info.description);
        // The description often starts by repeating the summary.
        if !description.is_empty() && description.trim() != info.summary.trim() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(&description);
        }
        if body.is_empty() {
            body.push_str("This mod has no description.");
        }
        let mut facts = Vec::new();
        if !info.authors.is_empty() {
            facts.push(format!("By {}", info.authors));
        }
        if !info.license.is_empty() {
            facts.push(info.license.clone());
        }
        if !info.source.is_empty() {
            facts.push(info.source.trim_start_matches("https://").to_owned());
        }
        if !facts.is_empty() {
            body.push_str("\n\n");
            body.push_str(&facts.join(" · "));
        }
        let title = if info.version.is_empty() || info.name.ends_with(&info.version) {
            info.name
        } else {
            format!("{}  {}", info.name, info.version)
        };
        Modal::Details {
            title,
            badge: badge.to_owned(),
            body,
        }
    }

    fn index_kind(&self, id: &str) -> Option<Kind> {
        let index = match &self.registry.lock().unwrap().index {
            IndexState::Loaded(index) => Some(index.clone()),
            _ => self.kept_index.clone(),
        };
        index?.projects.iter().find(|p| p.id == id).map(|p| p.kind.clone())
    }

    fn modal_ok(&mut self) {
        match self.modal.take() {
            Some(Modal::Name { rename: None, text }) => match self.home.create(&text) {
                Ok(instance) => {
                    self.selected = instance.id.clone();
                    self.home.select(&instance.id);
                    self.refresh();
                }
                Err(e) => {
                    self.modal = Some(Modal::Name { rename: None, text });
                    self.news(e, true);
                }
            },
            Some(Modal::Name {
                rename: Some(id),
                text,
            }) => {
                if let Some(instance) = self.instances.iter().find(|i| i.id == id).cloned()
                    && let Err(e) = self.home.rename(&instance, &text)
                {
                    self.news(e, true);
                }
                self.refresh();
            }
            // iOS has no relaunch: the app closes and the player taps its icon again.
            Some(Modal::Reopen(_)) => std::process::exit(0),
            Some(Modal::SettingText { id, title, index, text }) => {
                if let Some(entry) = self.mod_settings.get_mut(index)
                    && let Err(e) = crate::mod_config::set(entry, crate::mod_config::Value::Text(text))
                {
                    self.news(format!("Couldn't save: {e}"), true);
                }
                self.modal = Some(Modal::ModSettings { id, title });
            }
            Some(Modal::CompilerAddress(text)) => {
                let text = text.trim().to_owned();
                let text = if text.is_empty() { crate::mod_compiler::DEFAULT_ADDRESS.to_owned() } else { text };
                self.home.set_state("compiler", serde_json::Value::String(text.clone()));
                self.compiler_address = text;
            }
            Some(Modal::SafeStart) => {
                crate::safe_start::set_safe(true);
                self.news("Safe start: mods off and Battery Saver for this run".into(), false);
                self.tap(Hit::Play);
            }
            Some(Modal::ConfirmDelete(id)) => {
                if let Some(instance) = self.instances.iter().find(|i| i.id == id).cloned() {
                    match self.home.delete(&instance) {
                        Ok(()) => {
                            self.selected = DEFAULT.into();
                            self.refresh();
                            self.news(format!("{} was deleted. Its worlds are still there.", instance.name), false);
                        }
                        Err(e) => self.news(e, true),
                    }
                }
            }
            _ => {}
        }
    }

    /// Text typed (keyboard or the on-screen one).
    pub fn type_text(&mut self, text: &str) {
        if self.search_focused && self.modal.is_none() {
            if text == "\n" || text == "\r" {
                self.search_focused = false;
                return;
            }
            for c in text.chars().filter(|c| !c.is_control()) {
                if self.search.chars().count() < 40 {
                    self.search.push(c);
                }
            }
            self.scroll.entry(Tab::Native).or_default().offset = 0.0;
            return;
        }
        match text {
            "\n" | "\r" => return self.modal_ok(),
            _ => {}
        }
        if let Some(
            Modal::Name { text: field, .. } | Modal::SettingText { text: field, .. } | Modal::CompilerAddress(field),
        ) = &mut self.modal
        {
            for c in text.chars().filter(|c| !c.is_control()) {
                if field.chars().count() < 64 {
                    field.push(c);
                }
            }
        }
    }
    pub fn backspace(&mut self) {
        if self.search_focused && self.modal.is_none() {
            self.search.pop();
            return;
        }
        if let Some(Modal::Name { text, .. } | Modal::SettingText { text, .. } | Modal::CompilerAddress(text)) =
            &mut self.modal
        {
            text.pop();
        }
    }
    /// Enter: the dialog's OK, else Play.
    pub fn enter(&mut self) {
        if self.search_focused && self.modal.is_none() {
            self.search_focused = false;
        } else if self.modal.is_some() {
            self.modal_ok();
        } else {
            self.tap(Hit::Play);
        }
    }
    pub fn escape(&mut self) {
        self.search_focused = false;
        self.modal = None;
    }

    // ---- drawing ----

    pub fn draw(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        let dt = now.duration_since(self.frame).as_secs_f32().min(0.1);
        self.frame = now;
        let t = self.started.elapsed().as_secs_f32();
        // Fling and ease back inside the list.
        if self.down.is_none() {
            let s = self.scroll.entry(self.tab).or_default();
            s.offset += s.velocity * dt;
            s.velocity *= (-4.0 * dt).exp();
            if s.velocity.abs() < 5.0 {
                s.velocity = 0.0;
            }
            let target = s.offset.clamp(0.0, s.max);
            s.offset += (target - s.offset) * (1.0 - (-14.0 * dt).exp());
        }
        self.hits.clear();
        let (w, h) = (ui.w, ui.h);
        ui.rounded(0.0, 0.0, w, h, 0.0, color::BG());
        // A violet dusk over the top, the logo's horizon.
        ui.gradient(0.0, 0.0, w, h * 0.45, color::hex(0x2a2160, 140), color::hex(0x2a2160, 0));
        let narrow = w < 760.0;
        let sidebar = if narrow { (w * 0.36).max(200.0) } else { SIDEBAR };
        self.draw_sidebar(ui, sidebar, dt);
        self.draw_main(ui, sidebar, dt, t);
        self.draw_news(ui, sidebar);
        self.draw_update(ui, sidebar);
        if self.modal.is_some() {
            self.draw_modal(ui, t);
        }
        if let Some([x, y, w, h]) = self.paste_bubble {
            ui.rounded(x, y, w, h, h / 2.0, color::PLATE());
            ui.border(x, y, w, h, h / 2.0, color::BORDER());
            ui.text_line(Face::Medium, 15.0, h, x + (w - ui.measure(Face::Medium, 15.0, "Paste")) / 2.0, y, color::TEXT(), "Paste");
        }
        self.draw_launch(ui);
    }

    /// The Play animation: the night of the loading screen spreads out of the Play button in a
    /// circle with a violet rim, then Horizon's loading screen builds its logo on it, the same
    /// screen the game shows while it loads.
    fn draw_launch(&mut self, ui: &mut Ui) {
        let Some((at, _, origin)) = self.launching.as_ref() else {
            return;
        };
        let k = (at.elapsed().as_secs_f32() / LAUNCH).min(1.0);
        let (w, h) = (ui.w, ui.h);
        let spread = crate::intro::ease_in_out((k / 0.55).min(1.0));
        let far = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)]
            .iter()
            .map(|(x, y)| ((x - origin.0).powi(2) + (y - origin.1).powi(2)).sqrt())
            .fold(0.0f32, f32::max);
        let r = far * spread + 26.0 * (1.0 - spread);
        let to_gui = ui.batch.width / w;
        let c = (origin.0 * to_gui, origin.1 * to_gui);
        let bg = crate::intro::mix(0x000000, crate::intro::TILE, 0.55);
        // The rim, then the night inside it.
        disc(ui, c, (r + 10.0) * to_gui, crate::intro::col(crate::intro::VIOLET, 0.55 * (1.0 - spread * 0.7)));
        disc(ui, c, (r + 4.0) * to_gui, crate::intro::col(crate::intro::VIOLET_HOT, 0.8 * (1.0 - spread * 0.7)));
        disc(ui, c, r * to_gui, crate::intro::col(bg, 1.0));
        if k > 0.5 {
            if !std::mem::replace(&mut self.whooshed, true) {
                ui_sounds::play(Sfx::IntroWhoosh);
            }
            let reveal = ((k - 0.5) / 0.5).min(1.0);
            crate::loading_screen::draw_revealed(ui.atlas, ui.batch, "Starting Horizon", None, Some(reveal));
        }
    }

    fn draw_sidebar(&mut self, ui: &mut Ui, width: f32, dt: f32) {
        let h = ui.h;
        ui.rounded(0.0, 0.0, width, h, 0.0, color::with_alpha(color::SIDEBAR(), 0.78));
        ui.rounded(width - 1.0, 0.0, 1.0, h, 0.0, color::BORDER());
        // The logo: two bars over the violet line, and the wordmark.
        let (lx, ly) = (PAD, PAD + 4.0);
        ui.rounded(lx, ly, 5.0, 10.0, 1.0, color::TEXT());
        ui.rounded(lx + 12.0, ly, 5.0, 10.0, 1.0, color::TEXT());
        ui.rounded(lx - 3.0, ly + 12.0, 23.0, 2.0, 1.0, color::ACCENT());
        ui.rounded(lx, ly + 16.0, 5.0, 8.0, 1.0, color::with_alpha(color::TEXT(), 0.3));
        ui.rounded(lx + 12.0, ly + 16.0, 5.0, 8.0, 1.0, color::with_alpha(color::TEXT(), 0.3));
        ui.text(Face::SemiBold, 22.0, lx + 32.0, ly - 4.0, color::TEXT(), "Horizon");
        // Exit: closes the app (no swiping it away).
        let ew = ui.measure(Face::Medium, 13.0, "Exit") + 24.0;
        let er = [width - PAD - ew, ly - 6.0, ew, 28.0];
        if er[0] > lx + 32.0 + ui.measure(Face::SemiBold, 22.0, "Horizon") + 8.0 {
            small_button(ui, er, "Exit", inside(er, self.pointer) && self.down.is_some());
            self.hits.push((er, Hit::Exit));
        }
        let mut y = ly + 44.0;
        ui.text(Face::Mono, 11.0, PAD, y, color::MUTED(), "INSTANCES");
        y += 26.0;
        let list_top = y;
        let bottom = h - PAD - 44.0 - GAP;
        let start = ui.batch.vertices.len();
        // The selection's plate glides to the picked row.
        let index = self
            .instances
            .iter()
            .position(|i| i.id == self.selected)
            .unwrap_or(0);
        let target = list_top + index as f32 * (ROW - 8.0 + 4.0);
        let sy = self.select_anim.get_or_insert(target);
        *sy += (target - *sy) * (1.0 - (-16.0 * dt).exp());
        let sy = *sy;
        ui.rounded(12.0, sy, width - 24.0, ROW - 8.0, 12.0, color::RAISED());
        ui.rounded(12.0, sy + 14.0, 3.0, ROW - 36.0, 1.5, color::ACCENT());
        let rows: Vec<(String, String, bool)> = self
            .instances
            .iter()
            .map(|i| (i.id.clone(), i.name.clone(), i.is_default()))
            .collect();
        for (i, (id, name, default)) in rows.iter().enumerate() {
            let ry = list_top + i as f32 * (ROW - 8.0 + 4.0);
            if ry > bottom {
                break;
            }
            let r = [12.0, ry, width - 24.0, ROW - 8.0];
            if inside(r, self.pointer) && self.down.is_some() && *id != self.selected {
                ui.rounded(r[0], r[1], r[2], r[3], 12.0, color::with_alpha(color::RAISED(), 0.6));
            }
            let name = ellipsize(ui, Face::Medium, 15.0, name, width - 60.0);
            ui.text(Face::Medium, 15.0, 28.0, ry + 8.0, color::TEXT(), &name);
            let sub = if *default { "Default" } else { "Instance" };
            ui.text(Face::Regular, 12.0, 28.0, ry + 29.0, color::MUTED(), sub);
            self.hits.push((r, Hit::Select(id.clone())));
        }
        ui.clip_since(start, 0.0, list_top - 4.0, width, bottom - list_top + 4.0);
        let by = h - PAD - 44.0;
        let r = [PAD, by, width - 2.0 * PAD, 44.0];
        button(ui, r, "+  New instance", false, inside(r, self.pointer) && self.down.is_some());
        self.hits.push((r, Hit::NewInstance));
    }

    fn draw_main(&mut self, ui: &mut Ui, sidebar: f32, dt: f32, t: f32) {
        let (w, h) = (ui.w, ui.h);
        let x = sidebar + PAD + 8.0;
        let right = w - PAD - 8.0;
        let width = right - x;
        let current = self.current().clone();
        // Header: the instance, Check for updates (iPhone app) and Play.
        let play_w = 168.0;
        let check = self.update_button_label();
        let check_w = check.as_ref().map_or(0.0, |(label, _, _)| ui.measure(Face::Medium, 14.0, label) + 40.0);
        let play_w_all = play_w + if check.is_some() { check_w + 14.0 } else { 0.0 };
        let title = ellipsize(ui, Face::SemiBold, 30.0, &current.name, width - play_w_all - 24.0);
        ui.text(Face::SemiBold, 30.0, x, PAD + 2.0, color::TEXT(), &title);
        let mods_on = self.enabled.len();
        let sub = format!(
            "{} · {} mod{} on · worlds shared with every instance",
            if current.is_default() { "Default instance" } else { "Instance" },
            mods_on,
            if mods_on == 1 { "" } else { "s" }
        );
        let sub = ellipsize(ui, Face::Regular, 13.0, &sub, width - play_w_all - 24.0);
        ui.text(Face::Regular, 13.0, x, PAD + 46.0, color::MUTED(), &sub);
        // Play: the accent pill with a soft breathing glow.
        let pr = [right - play_w, PAD + 6.0, play_w, 52.0];
        self.play_at = (pr[0] + pr[2] / 2.0, pr[1] + pr[3] / 2.0);
        let pressed = inside(pr, self.pointer) && self.down.is_some();
        let glow = 0.18 + 0.08 * (t * 2.0).sin();
        ui.rounded(pr[0] - 6.0, pr[1] - 6.0, pr[2] + 12.0, pr[3] + 12.0, 32.0, color::with_alpha(color::ACCENT(), glow));
        ui.rounded(
            pr[0],
            pr[1],
            pr[2],
            pr[3],
            26.0,
            if pressed { color::with_alpha(color::ACCENT(), 0.8) } else { color::ACCENT() },
        );
        let lw = ui.measure(Face::SemiBold, 18.0, "Play");
        // A play triangle before the word.
        let tx = pr[0] + (pr[2] - lw - 22.0) / 2.0;
        let cy = pr[1] + pr[3] / 2.0;
        tri(ui, tx, cy, 12.0, color::ON_ACCENT());
        ui.text_line(Face::SemiBold, 18.0, pr[3], tx + 22.0, pr[1], color::ON_ACCENT(), "Play");
        self.hits.push((pr, Hit::Play));
        if let Some((label, hit, caption)) = check {
            let cr = [pr[0] - 14.0 - check_w, pr[1], check_w, pr[3]];
            let accent = hit == Hit::UpdateNow;
            button(ui, cr, &label, accent, inside(cr, self.pointer) && self.down.is_some());
            if accent {
                // The update waiting: a dot in the button's corner.
                disc(ui, (cr[0] + cr[2] - 12.0, cr[1] + 10.0), 4.0, color::ON_ACCENT());
            }
            let cw = ui.measure(Face::Regular, 11.0, &caption);
            ui.text(Face::Regular, 11.0, cr[0] + (cr[2] - cw) / 2.0, cr[1] + cr[3] + 4.0, color::MUTED(), &caption);
            self.hits.push((cr, hit));
        }
        // Rename / Delete.
        let mut bx = x;
        let by = PAD + 74.0;
        for (label, hit, show) in [
            ("Rename", Hit::Rename, true),
            ("Delete", Hit::Delete, !current.is_default()),
        ] {
            if !show {
                continue;
            }
            let bw = ui.measure(Face::Medium, 13.0, label) + 28.0;
            let r = [bx, by, bw, 30.0];
            small_button(ui, r, label, inside(r, self.pointer) && self.down.is_some());
            self.hits.push((r, hit));
            bx += bw + GAP;
        }
        // The instance's performance preset (iPhone page), written into its settings at Play.
        let preset = self.instance_preset(&current);
        let label = format!("Performance: {}", preset.label());
        let bw = ui.measure(Face::Medium, 13.0, &label) + 28.0;
        let r = [bx, by, bw, 30.0];
        small_button(ui, r, &label, inside(r, self.pointer) && self.down.is_some());
        self.hits.push((r, Hit::Preset));
        // Tabs with a gliding underline.
        let ty = by + 50.0;
        let mut tx = x;
        let mut under = (x, 0.0);
        for (label, tab) in [
            ("Setup", Tab::Setup),
            ("Mods", Tab::Mods),
            ("Get mods", Tab::Browse),
            ("Native mods", Tab::Native),
            ("About", Tab::About),
        ] {
            let lw = ui.measure(Face::Medium, 15.0, label);
            let r = [tx - 6.0, ty - 6.0, lw + 12.0, 34.0];
            let on = self.tab == tab;
            ui.text(
                Face::Medium,
                15.0,
                tx,
                ty,
                if on { color::TEXT() } else { color::MUTED() },
                label,
            );
            if on {
                under = (tx, lw);
            }
            self.hits.push((r, Hit::Tab(tab)));
            tx += lw + 28.0;
        }
        let anim = self.tab_anim.get_or_insert(under);
        let k = 1.0 - (-18.0 * dt).exp();
        anim.0 += (under.0 - anim.0) * k;
        anim.1 += (under.1 - anim.1) * k;
        ui.rounded(x, ty + 30.0, width, 1.0, 0.0, color::BORDER());
        ui.rounded(anim.0, ty + 28.0, anim.1, 3.0, 1.5, color::ACCENT());
        let top = ty + 44.0;
        let area = [x, top, width, h - top - PAD];
        self.list_area = area;
        match self.tab {
            Tab::Mods => self.draw_mods(ui, area),
            Tab::Browse => self.draw_browse(ui, area, t),
            Tab::Native => self.draw_native(ui, area),
            Tab::Setup => self.draw_setup(ui, area, t),
            Tab::About => self.draw_about(ui, area),
        }
    }

    /// `instance`'s performance preset, read once per selection.
    fn instance_preset(&mut self, instance: &Instance) -> crate::phone::PhonePreset {
        match &self.preset_cache {
            Some((id, preset)) if *id == instance.id => *preset,
            _ => {
                let preset = crate::phone::Phone::load(&instance.dir).preset;
                self.preset_cache = Some((instance.id.clone(), preset));
                preset
            }
        }
    }

    /// Rows inside `area`, scrolled; `rows` draws each at its y and returns the content height.
    fn list(&mut self, ui: &mut Ui, area: [f32; 4], content: f32, f: impl FnOnce(&mut Self, &mut Ui, f32)) {
        let max = (content - area[3]).max(0.0);
        let s = self.scroll.entry(self.tab).or_default();
        s.max = max;
        let offset = s.offset;
        let start = ui.batch.vertices.len();
        let hits_before = self.hits.len();
        f(self, ui, area[1] - offset);
        ui.clip_since(start, area[0] - 4.0, area[1], area[2] + 8.0, area[3]);
        // Taps outside the visible list don't reach its rows.
        let keep: Vec<_> = self.hits.drain(hits_before..).filter(|(r, _)| {
            r[1] + r[3] > area[1] && r[1] < area[1] + area[3]
        })
        .map(|(r, h)| {
            let y0 = r[1].max(area[1]);
            let y1 = (r[1] + r[3]).min(area[1] + area[3]);
            ([r[0], y0, r[2], y1 - y0], h)
        })
        .collect();
        self.hits.extend(keep);
        // The scroll bar.
        if max > 0.0 {
            let bar_h = (area[3] * area[3] / content).max(30.0);
            let by = area[1] + (area[3] - bar_h) * (offset / max).clamp(0.0, 1.0);
            ui.rounded(area[0] + area[2] + 2.0, by, 3.0, bar_h, 1.5, color::with_alpha(color::TEXT(), 0.25));
        }
    }

    fn draw_mods(&mut self, ui: &mut Ui, area: [f32; 4]) {
        let library = self.library.clone();
        let current = self.current().clone();
        let home = self.home.clone();
        let built_in = crate::loading_screen::BUILT_IN;
        let content = (library.len() + built_in.len()) as f32 * (ROW + GAP) + if library.is_empty() { 140.0 } else { 40.0 };
        self.list(ui, area, content, |me, ui, y0| {
            let mut y = y0;
            // Horizon's own built-in mods: on unless switched off for this instance.
            for (id, title, summary, _) in built_in {
                let on = home.native_on(&current, id);
                let r = [area[0], y, area[2], ROW];
                ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
                let bw = ui.measure(Face::Mono, 10.0, "BUILT IN") + 12.0;
                ui.rounded(r[0] + 16.0, y + 11.0, bw, 18.0, 5.0, color::hex(0x9a86ff, 50));
                ui.text_line(Face::Mono, 10.0, 18.0, r[0] + 22.0, y + 11.0, color::ACCENT(), "BUILT IN");
                ui.text(Face::Medium, 15.0, r[0] + 24.0 + bw, y + 8.0, color::TEXT(), title);
                let desc = ellipsize(ui, Face::Regular, 12.0, summary, area[2] - 110.0);
                ui.text(Face::Regular, 12.0, r[0] + 18.0, y + 34.0, color::MUTED(), &desc);
                let sw = [r[0] + r[2] - 70.0, y + (ROW - 28.0) / 2.0, 50.0, 28.0];
                switch(ui, sw, on);
                me.hits.push((r, Hit::Details(id.to_owned())));
                me.hits.push((grow(sw, 10.0), Hit::ToggleNative(id.to_owned(), !on)));
                y += ROW + GAP;
            }
            for (i, m) in library.iter().enumerate() {
                let on = me.enabled.contains(&m.id);
                let r = [area[0], y, area[2], ROW];
                ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
                let text_w = area[2] - 110.0;
                let title = ellipsize(ui, Face::Medium, 15.0, &format!("{}  {}", m.name, m.version), text_w);
                ui.text(Face::Medium, 15.0, r[0] + 18.0, y + 10.0, color::TEXT(), &title);
                let info = me.mod_info(&m.id);
                let desc = if !info.summary.is_empty() {
                    info.summary.as_str()
                } else if m.description.is_empty() {
                    m.id.as_str()
                } else {
                    m.description.as_str()
                };
                let desc = ellipsize(ui, Face::Regular, 12.0, desc, text_w);
                ui.text(Face::Regular, 12.0, r[0] + 18.0, y + 34.0, color::MUTED(), &desc);
                let sw = [r[0] + r[2] - 70.0, y + (ROW - 28.0) / 2.0, 50.0, 28.0];
                switch(ui, sw, on);
                me.hits.push((r, Hit::Details(m.id.clone())));
                me.hits.push((grow(sw, 10.0), Hit::ToggleMod(i, !on)));
                y += ROW + GAP;
            }
            if library.is_empty() {
                let lines = wrap(
                    ui,
                    Face::Regular,
                    13.0,
                    "No other mods yet. Get some on the Get mods tab, or put .hmod files in Files › On My iPhone › Horizon › mods.",
                    area[2] - 8.0,
                );
                for line in lines {
                    ui.text(Face::Regular, 13.0, area[0] + 4.0, y + 8.0, color::MUTED(), &line);
                    y += 20.0;
                }
            } else {
                ui.text(
                    Face::Regular,
                    12.0,
                    area[0] + 4.0,
                    y + 6.0,
                    color::MUTED(),
                    "A mod that's on here is copied into this instance. It loads when you press Play.",
                );
            }
        });
    }

    /// The Browse tab's filter chips along the top.
    fn browse_chips(&mut self, ui: &mut Ui, area: [f32; 4]) {
        // Filter chips.
        let mut cx = area[0];
        for (label, f) in [
            ("All", Filter::All),
            ("Content mods", Filter::Content),
            ("Resource packs", Filter::Packs),
            ("Shaders", Filter::Shaders),
            ("Native", Filter::Native),
            ("Modrinth", Filter::Modrinth),
        ] {
            let lw = ui.measure(Face::Medium, 12.0, label) + 24.0;
            let r = [cx, area[1], lw, 28.0];
            let on = self.filter == f;
            ui.rounded(r[0], r[1], r[2], r[3], 14.0, if on { color::ACCENT() } else { color::RAISED() });
            ui.text_line(Face::Medium, 12.0, 28.0, cx + 12.0, area[1], if on { color::ON_ACCENT() } else { color::TEXT() }, label);
            self.hits.push((r, Hit::Filter(f)));
            cx += lw + GAP;
        }
    }

    fn draw_browse(&mut self, ui: &mut Ui, area: [f32; 4], t: f32) {
        if self.filter == Filter::Modrinth {
            self.browse_chips(ui, area);
            let area = [area[0], area[1] + 40.0, area[2], area[3] - 40.0];
            return self.draw_modrinth(ui, area, t);
        }
        let (index, jobs) = {
            let r = self.registry.lock().unwrap();
            (r.index.clone(), r.jobs.clone())
        };
        let index = match index {
            IndexState::Loaded(index) => index,
            IndexState::Failed(e) => {
                empty(ui, area, "The mod list didn't load", &e);
                let r = [area[0] + area[2] / 2.0 - 60.0, area[1] + 150.0, 120.0, 36.0];
                small_button(ui, r, "Try again", false);
                self.hits.push((r, Hit::Retry));
                return;
            }
            _ => {
                spinner(ui, area[0] + area[2] / 2.0, area[1] + 80.0, t);
                ui.text_centered(Face::Regular, 13.0, area[0] + area[2] / 2.0, area[1] + 110.0, color::MUTED(), "Loading the official mod list…");
                return;
            }
        };
        self.browse_chips(ui, area);
        let area = [area[0], area[1] + 40.0, area[2], area[3] - 40.0];
        let filter = self.filter;
        let mut projects: Vec<Project> = index
            .projects
            .iter()
            .filter(|p| match filter {
                Filter::All => !matches!(p.kind, Kind::Other(_)),
                Filter::Content => p.kind == Kind::Mod || p.kind == Kind::Modpack,
                Filter::Packs => p.kind == Kind::ResourcePack,
                Filter::Shaders => p.kind == Kind::Shader,
                Filter::Native => p.kind == Kind::NativeMod,
                Filter::Modrinth => false,
            })
            .cloned()
            .collect();
        // What runs right away first, then by downloads.
        projects.sort_by_key(|p| (p.kind == Kind::NativeMod, std::cmp::Reverse(p.downloads)));
        if projects.is_empty() {
            empty(ui, area, "Nothing here yet", "The registry has nothing of this kind for now.");
            return;
        }
        let library: BTreeSet<String> = self.library.iter().map(|m| m.id.clone()).collect();
        let queued: BTreeSet<String> = self.queue.iter().map(|q| q.id.clone()).collect();
        let built: BTreeSet<String> = built_in_natives().into_iter().map(|(id, _)| id).collect();
        let home = self.home.clone();
        let row = ROW + 8.0;
        let content = projects.len() as f32 * (row + GAP);
        self.list(ui, area, content, |me, ui, y0| {
            let mut y = y0;
            for p in &projects {
                let r = [area[0], y, area[2], row];
                ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
                me.hits.push((r, Hit::Details(p.id.clone())));
                let (badge, badge_colour) = match p.kind {
                    Kind::Mod => ("CONTENT", 0x45c27a),
                    Kind::NativeMod => ("NATIVE", 0xe0a84f),
                    Kind::ResourcePack => ("PACK", 0x6fb3ff),
                    Kind::Shader | Kind::ShaderPack => ("SHADER", 0xc58bff),
                    Kind::DataPack => ("DATA", 0x6fd3c2),
                    Kind::Modpack => ("MODPACK", 0x8b8f9c),
                    Kind::Other(_) => ("?", 0x8b8f9c),
                };
                let bw = ui.measure(Face::Mono, 10.0, badge) + 12.0;
                ui.rounded(r[0] + 16.0, y + 13.0, bw, 18.0, 5.0, color::hex(badge_colour, 50));
                ui.text_line(Face::Mono, 10.0, 18.0, r[0] + 22.0, y + 13.0, color::hex(badge_colour, 255), badge);
                let text_w = area[2] - bw - 190.0;
                let version = pick(&index, p);
                let title = format!(
                    "{}  {}",
                    p.name,
                    version.map_or("", |v| v.version.as_str())
                );
                let title = ellipsize(ui, Face::Medium, 15.0, &title, text_w);
                ui.text(Face::Medium, 15.0, r[0] + 24.0 + bw, y + 10.0, color::TEXT(), &title);
                let summary = ellipsize(ui, Face::Regular, 12.0, &p.summary, area[2] - 190.0);
                ui.text(Face::Regular, 12.0, r[0] + 16.0, y + 40.0, color::MUTED(), &summary);
                // The button: what a tap does now.
                let installed = match p.kind {
                    Kind::Mod => library.contains(&p.id),
                    Kind::ResourcePack | Kind::Shader => version.is_some_and(|v| {
                        home.target_dir(&p.kind)
                            .is_some_and(|d| d.join(&v.file.name).exists())
                    }),
                    Kind::NativeMod => built.contains(&p.id),
                    _ => false,
                };
                let (label, active) = match (jobs.get(&p.id), &p.kind) {
                    (Some(Job::Working), _) => ("Getting…", false),
                    _ if version.is_none() => ("Not for 26.3", false),
                    (_, Kind::NativeMod) if installed => ("Built in", false),
                    (_, Kind::NativeMod) if queued.contains(&p.id) => ("Wished", false),
                    (_, Kind::NativeMod) => ("Wish", true),
                    (_, Kind::Modpack) => ("Not yet", false),
                    _ if installed => ("Installed", false),
                    (Some(Job::Failed(_)), _) => ("Retry", true),
                    _ => ("Get", true),
                };
                let lw = ui.measure(Face::Medium, 13.0, label) + 32.0;
                let b = [r[0] + r[2] - lw - 16.0, y + (row - 34.0) / 2.0, lw, 34.0];
                let pressed = active && inside(b, me.pointer) && me.down.is_some();
                if active {
                    ui.rounded(b[0], b[1], b[2], b[3], 17.0, if pressed { color::with_alpha(color::ACCENT(), 0.75) } else { color::ACCENT() });
                    ui.text_line(Face::Medium, 13.0, 34.0, b[0] + 16.0, b[1], color::ON_ACCENT(), label);
                    me.hits.push((b, Hit::Get(p.id.clone())));
                } else {
                    ui.border(b[0], b[1], b[2], b[3], 17.0, color::BORDER());
                    ui.text_line(Face::Medium, 13.0, 34.0, b[0] + 16.0, b[1], color::MUTED(), label);
                }
                y += row + GAP;
            }
        });
    }

    /// Browse › Modrinth: resource packs or shaders from modrinth.com: a search field, the
    /// order, groups (Modrinth's tags) and "26.3 only", pages, and each pack's icon and stats.
    fn draw_modrinth(&mut self, ui: &mut Ui, area: [f32; 4], t: f32) {
        use crate::modrinth::{self as mr, Job as MJob, PackKind, Search, Sort};
        let pressed = |me: &Self, r: [f32; 4]| inside(r, me.pointer) && me.down.is_some();
        // Resource packs | Shaders, then the search field.
        let mut x = area[0];
        for (label, kind) in [("Resource packs", PackKind::Resource), ("Shaders", PackKind::Shader)] {
            let w = ui.measure(Face::Medium, 13.0, label) + 32.0;
            let r = [x, area[1], w, 36.0];
            button(ui, r, label, self.modrinth_query.kind == kind, pressed(self, r));
            self.hits.push((r, Hit::ModrinthKind(kind)));
            x += w + GAP;
        }
        let field = [x, area[1], (area[0] + area[2] - x).max(120.0), 36.0];
        ui.rounded(field[0], field[1], field[2], field[3], 18.0, color::RAISED());
        if self.search_focused {
            ui.border(field[0], field[1], field[2], field[3], 18.0, color::ACCENT());
        }
        let (shown, shade) = if self.search.is_empty() {
            ("Search Modrinth", color::MUTED())
        } else {
            (self.search.as_str(), color::TEXT())
        };
        let tw = ui.text_line(Face::Regular, 14.0, 36.0, field[0] + 18.0, field[1], shade, shown);
        if self.search_focused && (self.started.elapsed().as_secs_f32() * 2.0) as i32 % 2 == 0 {
            let cx = field[0] + 18.0 + if self.search.is_empty() { 0.0 } else { tw } + 1.0;
            ui.rounded(cx, field[1] + 9.0, 1.5, 18.0, 0.0, color::ACCENT());
        }
        self.hits.push((field, Hit::Search));

        // Chips that wrap onto more lines: the order, then the groups.
        let q = self.modrinth_query.clone();
        let mut chips: Vec<(String, bool, Hit)> = Sort::ALL
            .iter()
            .map(|s| (s.label().to_owned(), q.sort == *s, Hit::ModrinthSort(*s)))
            .collect();
        chips.push((format!("{} only", mr::GAME_VERSION), q.this_version, Hit::ModrinthThisVersion));
        let groups_label = match q.groups.len() {
            0 => "Groups".to_owned(),
            n => format!("Groups · {n}"),
        };
        chips.push((
            format!("{groups_label} {}", if self.modrinth_groups { "▴" } else { "▾" }),
            !q.groups.is_empty(),
            Hit::ModrinthGroups,
        ));
        let mut y = area[1] + 46.0;
        y = self.chip_flow(ui, area, y, &chips);
        if self.modrinth_groups {
            let all = vec![("All groups".to_owned(), q.groups.is_empty() && !q.this_version, Hit::ModrinthAnyGroup)];
            y = self.chip_flow(ui, area, y, &all);
            for (heading, tags) in q.kind.groups() {
                ui.text(Face::Medium, 11.0, area[0] + 2.0, y, color::MUTED(), &heading.to_uppercase());
                y += 18.0;
                let chips: Vec<(String, bool, Hit)> = tags
                    .iter()
                    .map(|t| (mr::group_label(t), q.groups.iter().any(|g| g == t), Hit::ModrinthGroup((*t).to_owned())))
                    .collect();
                y = self.chip_flow(ui, area, y, &chips);
            }
        }
        let area = [area[0], y + 4.0, area[2], area[1] + area[3] - y - 4.0];

        // A new search as the words change (stale answers are dropped) or a chip changed it.
        let text = self.search.trim().to_owned();
        if text != self.modrinth_query.text {
            self.modrinth_query.text = text;
            self.modrinth_query.page = 0;
        }
        let q = self.modrinth_query.clone();
        let kind = q.kind;
        let (search, jobs) = {
            let s = self.modrinth.lock().unwrap_or_else(|e| e.into_inner());
            (s.search.clone(), s.jobs.clone())
        };
        if search.of() != Some(&q) {
            mr::search(&self.modrinth, &q);
        }
        let (projects, total) = match search {
            Search::Done { query, projects, total } if query == q => (projects, total),
            Search::Failed { error, .. } => {
                empty(ui, area, "Modrinth didn't answer", &error);
                let r = [area[0] + area[2] / 2.0 - 60.0, area[1] + 150.0, 120.0, 36.0];
                small_button(ui, r, "Try again", false);
                self.hits.push((r, Hit::ModrinthRetry));
                return;
            }
            _ => {
                spinner(ui, area[0] + area[2] / 2.0, area[1] + 80.0, t);
                ui.text_centered(Face::Regular, 13.0, area[0] + area[2] / 2.0, area[1] + 110.0, color::MUTED(), "Searching Modrinth…");
                return;
            }
        };
        if projects.is_empty() {
            let hint = if q.groups.is_empty() && !q.this_version { "Try other words." } else { "Try fewer groups." };
            empty(ui, area, "Nothing found", hint);
            return;
        }
        let done = jobs.values().filter(|j| matches!(j, MJob::Done(_))).count();
        if self.modrinth_installed.as_ref().is_none_or(|(k, n, _)| *k != kind || *n != done) {
            let dir = self.home.root.join(kind.folder());
            self.modrinth_installed = Some((kind, done, mr::installed(&dir)));
        }
        let installed = self.modrinth_installed.as_ref().map(|(_, _, i)| i.clone()).unwrap_or_default();
        let row = ROW + 22.0;
        let pages = q.pages(total);
        let content = projects.len() as f32 * (row + GAP) + 100.0;
        let state = self.modrinth.clone();
        self.list(ui, area, content, |me, ui, y0| {
            let mut y = y0;
            let mut slot = 0;
            for p in &projects {
                let r = [area[0], y, area[2], row];
                let visible = y + row > area[1] && y < area[1] + area[3];
                if !visible {
                    y += row + GAP;
                    continue;
                }
                ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
                // The icon, in one of the atlas's pack icon slots.
                let icon = [r[0] + 12.0, y + (row - 56.0) / 2.0, 56.0, 56.0];
                ui.rounded(icon[0], icon[1], icon[2], icon[3], 10.0, color::HOVER());
                if let Some(rgba) = p.icon_url.as_deref().and_then(|u| mr::icon(&state, u))
                    && slot < horizon_client_render::hud::PACK_ICON_SLOTS
                {
                    let name = format!("horizon/pack-icon{slot}");
                    if let Some(rect) = ui.atlas.sprites.get(&name).copied() {
                        ui.batch.patches.push(horizon_client_render::font::Patch {
                            x: (rect.u0 * ui.atlas.width as f32).round() as u32,
                            y: (rect.v0 * ui.atlas.height as f32).round() as u32,
                            width: mr::ICON_SIZE,
                            height: mr::ICON_SIZE,
                            rgba: rgba.to_vec(),
                        });
                        ui.sprite(&name, icon[0], icon[1], icon[2], icon[3]);
                        slot += 1;
                    }
                }
                let tx = icon[0] + icon[2] + 14.0;
                let text_w = r[0] + r[2] - tx - 140.0;
                let title = ellipsize(ui, Face::Medium, 15.0, &p.title, text_w);
                let tw = ui.measure(Face::Medium, 15.0, &title);
                ui.text(Face::Medium, 15.0, tx, y + 10.0, color::TEXT(), &title);
                if !p.author.is_empty() && tw + 40.0 < text_w {
                    let by = ellipsize(ui, Face::Regular, 12.0, &format!("by {}", p.author), text_w - tw - 10.0);
                    ui.text(Face::Regular, 12.0, tx + tw + 8.0, y + 13.0, color::MUTED(), &by);
                }
                let mut stats = format!(
                    "↓ {}   {} follows",
                    mr::short_count(p.downloads),
                    mr::short_count(p.follows)
                );
                let ago = mr::ago(&p.updated);
                if !ago.is_empty() {
                    stats.push_str(&format!("   updated {ago}"));
                }
                let stats = ellipsize(ui, Face::Mono, 11.0, &stats, text_w);
                let sw = ui.measure(Face::Mono, 11.0, &stats);
                ui.text(Face::Mono, 11.0, tx, y + 34.0, color::MUTED(), &stats);
                if p.for_this_version() && sw + 60.0 < text_w {
                    let badge = mr::GAME_VERSION;
                    let bw = ui.measure(Face::Mono, 10.0, badge) + 12.0;
                    ui.rounded(tx + sw + 10.0, y + 33.0, bw, 16.0, 5.0, color::hex(0x45c27a, 50));
                    ui.text_line(Face::Mono, 10.0, 16.0, tx + sw + 16.0, y + 33.0, color::hex(0x45c27a, 255), badge);
                }
                let mut summary = p.description.clone();
                if !p.groups.is_empty() {
                    let groups: Vec<String> = p.groups.iter().take(4).map(|g| mr::group_label(g)).collect();
                    summary = format!("{} · {summary}", groups.join(", "));
                }
                let summary = ellipsize(ui, Face::Regular, 12.0, &summary, r[0] + r[2] - tx - 130.0);
                ui.text(Face::Regular, 12.0, tx, y + 56.0, color::MUTED(), &summary);
                let (label, active) = match jobs.get(&p.id) {
                    Some(MJob::Working) => ("Getting…", false),
                    Some(MJob::Done(_)) => ("Installed", false),
                    _ if installed.contains_key(&p.id) => ("Installed", false),
                    Some(MJob::Failed(_)) => ("Retry", true),
                    None => ("Get", true),
                };
                let lw = ui.measure(Face::Medium, 13.0, label) + 32.0;
                let b = [r[0] + r[2] - lw - 16.0, y + (row - 34.0) / 2.0, lw, 34.0];
                let down = active && inside(b, me.pointer) && me.down.is_some();
                if active {
                    ui.rounded(b[0], b[1], b[2], b[3], 17.0, if down { color::with_alpha(color::ACCENT(), 0.75) } else { color::ACCENT() });
                    ui.text_line(Face::Medium, 13.0, 34.0, b[0] + 16.0, b[1], color::ON_ACCENT(), label);
                    me.hits.push((b, Hit::ModrinthGet(p.id.clone())));
                } else {
                    ui.border(b[0], b[1], b[2], b[3], 17.0, color::BORDER());
                    ui.text_line(Face::Medium, 13.0, 34.0, b[0] + 16.0, b[1], color::MUTED(), label);
                }
                y += row + GAP;
            }
            // Pages: ‹ Previous · page n of m · Next ›, and the page size.
            let cx = area[0] + area[2] / 2.0;
            let note = format!("{} packs · page {} of {}", group_digits(total), q.page + 1, group_digits(pages));
            ui.text_centered(Face::Regular, 12.0, cx, y + 6.0, color::MUTED(), &note);
            let by = y + 30.0;
            let prev = [cx - 200.0, by, 120.0, 36.0];
            let size = [cx - 60.0, by, 120.0, 36.0];
            let next = [cx + 80.0, by, 120.0, 36.0];
            if q.page > 0 {
                small_button(ui, prev, "‹ Previous", pressed(me, prev));
                me.hits.push((prev, Hit::ModrinthPage(false)));
            }
            small_button(ui, size, &format!("{} per page", q.per_page), pressed(me, size));
            me.hits.push((size, Hit::ModrinthPerPage));
            if q.page + 1 < pages {
                button(ui, next, "Next ›", true, pressed(me, next));
                me.hits.push((next, Hit::ModrinthPage(true)));
            }
            let note = "From modrinth.com. Turn packs on in Options › Resource Packs or Shader Packs.";
            ui.text(Face::Regular, 11.0, area[0] + 4.0, by + 48.0, color::MUTED(), note);
        });
    }

    /// Chips (label, on, tap) left to right from `y`, wrapping in `area`'s width; the y
    /// under the last line.
    fn chip_flow(&mut self, ui: &mut Ui, area: [f32; 4], y: f32, chips: &[(String, bool, Hit)]) -> f32 {
        let (mut x, mut y) = (area[0], y);
        for (label, on, hit) in chips {
            let lw = ui.measure(Face::Medium, 12.0, label) + 24.0;
            if x > area[0] && x + lw > area[0] + area[2] {
                x = area[0];
                y += 28.0 + 6.0;
            }
            let r = [x, y, lw, 28.0];
            let fill = if *on {
                color::ACCENT()
            } else if inside(r, self.pointer) && self.down.is_some() {
                color::HOVER()
            } else {
                color::RAISED()
            };
            ui.rounded(r[0], r[1], r[2], r[3], 14.0, fill);
            let ink = if *on { color::ON_ACCENT() } else { color::TEXT() };
            ui.text_line(Face::Medium, 12.0, 28.0, x + 12.0, y, ink, label);
            self.hits.push((r, hit.clone()));
            x += lw + 6.0;
        }
        y + 28.0 + 8.0
    }

    /// The mod compiler's address: typed last, else the default.
    fn compiler_address(&mut self) -> String {
        if self.compiler_address.is_empty() {
            self.compiler_address = self.home.state()["compiler"]
                .as_str()
                .unwrap_or(crate::mod_compiler::DEFAULT_ADDRESS)
                .to_owned();
        }
        self.compiler_address.clone()
    }

    /// The mod compiler's card: its address (tap to change), how the build goes, and its button.
    fn draw_compiler(&mut self, ui: &mut Ui, area: [f32; 4], wished: usize) {
        use crate::mod_compiler::Stage;
        let status = self.compiler.lock().unwrap().clone();
        let address = self.compiler_address();
        let r = [area[0], area[1], area[2], 64.0];
        ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
        let (label, active, hit) = match &status.stage {
            Stage::Working => ("Building…", false, Hit::Nothing),
            Stage::Ready(_) => ("Install", true, Hit::CompilerInstall),
            _ if wished == 0 => ("Build", false, Hit::CompilerBuild),
            Stage::Failed => ("Try again", true, Hit::CompilerBuild),
            Stage::Idle => ("Build with my mods", true, Hit::CompilerBuild),
        };
        let lw = ui.measure(Face::Medium, 13.0, label) + 32.0;
        let b = [r[0] + r[2] - lw - 14.0, r[1] + 15.0, lw, 34.0];
        let text_w = r[2] - lw - 50.0;
        let head = ellipsize(ui, Face::Medium, 14.0, &format!("Mod compiler  ·  {address}"), text_w);
        ui.text(Face::Medium, 14.0, r[0] + 18.0, r[1] + 10.0, color::TEXT(), &head);
        let line = match (&status.stage, wished) {
            (Stage::Idle, 0) => "Wish for native mods, then build the app with them".to_owned(),
            (Stage::Idle, n) => format!("{n} wished mod{} not in this app: build it with them", if n == 1 { "" } else { "s" }),
            _ if !status.left_out.is_empty() => format!("{}  ·  left out: {}", status.message, status.left_out.join(", ")),
            _ => status.message.clone(),
        };
        let line = ellipsize(ui, Face::Regular, 12.0, &line, text_w);
        let shade = if status.stage == Stage::Failed { color::hex(0xff6b6b, 255) } else { color::MUTED() };
        ui.text(Face::Regular, 12.0, r[0] + 18.0, r[1] + 36.0, shade, &line);
        self.hits.push(([r[0], r[1], text_w + 18.0, r[3]], Hit::CompilerAddress));
        if active {
            let pressed = inside(b, self.pointer) && self.down.is_some();
            ui.rounded(b[0], b[1], b[2], b[3], 17.0, if pressed { color::with_alpha(color::ACCENT(), 0.75) } else { color::ACCENT() });
            ui.text_line(Face::Medium, 13.0, 34.0, b[0] + 16.0, b[1], color::ON_ACCENT(), label);
            self.hits.push((b, hit));
        } else {
            ui.border(b[0], b[1], b[2], b[3], 17.0, color::BORDER());
            ui.text_line(Face::Medium, 13.0, 34.0, b[0] + 16.0, b[1], color::MUTED(), label);
        }
    }

    fn draw_native(&mut self, ui: &mut Ui, area: [f32; 4]) {
        let built = built_in_natives();
        let built_ids: BTreeSet<String> = built.iter().map(|(id, _)| id.clone()).collect();
        // Mods asked for on Get mods that this app doesn't have yet.
        let queue: Vec<QueuedNative> = self
            .queue
            .iter()
            .filter(|q| !built_ids.contains(&q.id))
            .cloned()
            .collect();
        let current = self.current().clone();
        let home = self.home.clone();
        self.draw_compiler(ui, area, queue.len());
        let area = [area[0], area[1] + 76.0, area[2], area[3] - 76.0];
        // The search field.
        let field = [area[0], area[1], area[2], 38.0];
        ui.rounded(field[0], field[1], field[2], field[3], 19.0, color::RAISED());
        if self.search_focused {
            ui.border(field[0], field[1], field[2], field[3], 19.0, color::ACCENT());
        }
        let (shown, shade) = if self.search.is_empty() {
            ("Search built-in mods", color::MUTED())
        } else {
            (self.search.as_str(), color::TEXT())
        };
        let tw = ui.text_line(Face::Regular, 14.0, 38.0, field[0] + 18.0, field[1], shade, shown);
        if self.search_focused && (self.started.elapsed().as_secs_f32() * 2.0) as i32 % 2 == 0 {
            let x = field[0] + 18.0 + if self.search.is_empty() { 0.0 } else { tw } + 1.0;
            ui.rounded(x, field[1] + 10.0, 1.5, 18.0, 0.0, color::ACCENT());
        }
        self.hits.push((field, Hit::Search));
        let area = [area[0], area[1] + 50.0, area[2], area[3] - 50.0];
        // Built-in mods by category, filtered by the search (name, summary, id or category).
        let needle = self.search.trim().to_lowercase();
        let mut groups: Vec<(&'static str, Vec<(String, String, ModInfo)>)> =
            CATEGORIES.iter().map(|c| (*c, Vec::new())).collect();
        for (id, version) in &built {
            let info = self.mod_info(id);
            let category = native_category(id);
            let hay = format!("{} {} {} {}", info.name, info.summary, id, category).to_lowercase();
            if needle.is_empty() || needle.split_whitespace().all(|w| hay.contains(w)) {
                if let Some(g) = groups.iter_mut().find(|(c, _)| *c == category) {
                    g.1.push((id.clone(), version.clone(), info));
                }
            }
        }
        for (_, mods) in &mut groups {
            mods.sort_by_key(|(_, _, info)| info.name.to_lowercase());
        }
        groups.retain(|(_, mods)| !mods.is_empty());
        let rows: usize = groups.iter().map(|(_, m)| m.len()).sum();
        let note = "Native mods are compiled into the app and arrive with app updates. \
                    Each one is off until you switch it on for this instance.";
        let lines = wrap(ui, Face::Regular, 13.0, note, area[2]);
        let note_h = lines.len() as f32 * 20.0 + 16.0;
        let content = note_h
            + groups.len() as f32 * 34.0
            + rows.max(1) as f32 * (ROW + GAP)
            + if queue.is_empty() { 0.0 } else { 30.0 + queue.len() as f32 * (ROW + GAP) };
        self.list(ui, area, content, |me, ui, y0| {
            let mut y = y0;
            for line in &lines {
                ui.text(Face::Regular, 13.0, area[0], y, color::MUTED(), line);
                y += 20.0;
            }
            y += 16.0;
            if groups.is_empty() {
                let text = if built.is_empty() { "None in this build." } else { "No built-in mod matches." };
                ui.text(Face::Regular, 13.0, area[0] + 4.0, y + 8.0, color::MUTED(), text);
                y += ROW + GAP;
            }
            for (category, mods) in &groups {
                let on_count = mods.iter().filter(|(id, _, _)| home.native_on(&current, id)).count();
                let head = format!("{}  ·  {on_count}/{} ON", category.to_uppercase(), mods.len());
                ui.text(Face::Mono, 11.0, area[0], y + 6.0, color::MUTED(), &head);
                y += 34.0;
                for (id, version, info) in mods {
                    let on = home.native_on(&current, id);
                    let r = [area[0], y, area[2], ROW];
                    ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
                    me.hits.push((r, Hit::Details(id.clone())));
                    let text_w = area[2] - 110.0;
                    let title = ellipsize(ui, Face::Medium, 15.0, &format!("{}  {version}", info.name), text_w);
                    ui.text(Face::Medium, 15.0, r[0] + 18.0, y + 10.0, color::TEXT(), &title);
                    let summary = if info.summary.is_empty() { id.as_str() } else { info.summary.as_str() };
                    let summary = ellipsize(ui, Face::Regular, 12.0, summary, text_w);
                    ui.text(Face::Regular, 12.0, r[0] + 18.0, y + 34.0, color::MUTED(), &summary);
                    let sw = [r[0] + r[2] - 70.0, y + (ROW - 28.0) / 2.0, 50.0, 28.0];
                    switch(ui, sw, on);
                    me.hits.push((grow(sw, 10.0), Hit::ToggleNative(id.clone(), !on)));
                    y += ROW + GAP;
                }
            }
            if !queue.is_empty() {
                ui.text(Face::Mono, 11.0, area[0], y + 6.0, color::MUTED(), "WISH LIST (NOT IN THIS BUILD YET)");
                y += 30.0;
            }
            for q in &queue {
                let r = [area[0], y, area[2], ROW];
                ui.rounded(r[0], r[1], r[2], r[3], 14.0, color::with_alpha(color::RAISED(), 0.7));
                ui.text(Face::Medium, 15.0, r[0] + 18.0, y + 10.0, color::TEXT(), &format!("{}  {}", q.name, q.version));
                ui.text(Face::Regular, 12.0, r[0] + 18.0, y + 34.0, color::MUTED(), "Comes with a later app update, or build it with the compiler above");
                let b = [r[0] + r[2] - 110.0, y + (ROW - 32.0) / 2.0, 92.0, 32.0];
                small_button(ui, b, "Remove", inside(b, me.pointer) && me.down.is_some());
                me.hits.push((b, Hit::Unqueue(q.id.clone())));
                y += ROW + GAP;
            }
        });
    }

    /// Setup: the Microsoft account (signed in here, checked to own Minecraft: Java Edition), and
    /// the game files: what Mojang serves comes straight from Mojang; what only a computer's
    /// preparer can make is explained.
    fn draw_setup(&mut self, ui: &mut Ui, area: [f32; 4], t: f32) {
        let content = self.setup_height;
        self.list(ui, area, content, |me, ui, y0| {
            me.setup_height = me.setup_body(ui, area, y0, t);
        });
    }

    /// Setup's cards from `y0` down; their height.
    fn setup_body(&mut self, ui: &mut Ui, area: [f32; 4], y0: f32, t: f32) -> f32 {
        use crate::game_files::{self, Download};
        use crate::msa::State;
        let resources = self.home.root.join("resources");
        let signed_in = crate::msa::saved_name();
        let state = crate::msa::state();
        let download = self.download.lock().unwrap().clone();
        let mojang = game_files::from_mojang_present(&resources);
        let missing = game_files::missing_from_computer(&resources);
        let ready = game_files_present(&self.home.root);
        let pressed = |me: &Self, r: [f32; 4]| inside(r, me.pointer) && me.down.is_some();
        let width = area[2];
        let mut y = y0;
        let card = |ui: &mut Ui, y: f32, h: f32| {
            ui.rounded(area[0], y, width, h, 14.0, color::with_alpha(color::RAISED(), 0.7));
        };
        let step = |ui: &mut Ui, n: &str, done: bool, y: f32| {
            let c = (area[0] + 30.0, y + 30.0);
            // `disc` draws in the GUI's pixels, the rest in dp.
            let k = ui.batch.width / ui.w;
            disc(ui, (c.0 * k, c.1 * k), 13.0 * k, if done { color::hex(0x45c27a, 255) } else { color::with_alpha(color::ACCENT(), 0.9) });
            // Green once that step is done.
            ui.text_centered(Face::SemiBold, 13.0, c.0, c.1 - 9.0, color::ON_ACCENT(), n);
        };
        let text_x = area[0] + 58.0;
        let text_w = width - 58.0 - 18.0;

        // 1. The account.
        let account_done = signed_in.is_some();
        let body: String = match (&signed_in, &state) {
            (_, State::Starting) => "Asking Microsoft for a code…".into(),
            (_, State::Code(code)) => format!(
                "Open {} and enter the code {}. It's copied for you: just paste it.",
                code.verification_uri.trim_start_matches("https://"),
                code.user_code
            ),
            (_, State::Finishing) => "Checking the account owns Minecraft: Java Edition…".into(),
            (_, State::Failed(e)) => e.clone(),
            (Some(name), _) => format!("Signed in as {name}. This account owns Minecraft: Java Edition."),
            (None, _) => "Sign in with the Microsoft account that owns Minecraft: Java Edition. It's used to play online and to get the game files from Mojang.".into(),
        };
        let lines = wrap(ui, Face::Regular, 13.0, &body, text_w - 150.0);
        let h = (58.0 + lines.len() as f32 * 19.0).max(84.0);
        card(ui, y, h);
        step(ui, "1", account_done, y);
        ui.text(Face::SemiBold, 16.0, text_x, y + 16.0, color::TEXT(), "Microsoft account");
        for (i, l) in lines.iter().enumerate() {
            let colour = if matches!(state, State::Failed(_)) { color::hex(0xf07a68, 255) } else { color::MUTED() };
            ui.text(Face::Regular, 13.0, text_x, y + 40.0 + i as f32 * 19.0, colour, l);
        }
        let b = [area[0] + width - 150.0, y + 18.0, 132.0, 36.0];
        match (&signed_in, &state) {
            (_, State::Code(code)) => {
                // The code, large, and the button that opens the page.
                button(ui, b, "Open sign-in", true, pressed(self, b));
                self.hits.push((b, Hit::OpenSignIn(code.link(), code.user_code.clone())));
                if self.copied_code.as_deref() == Some(code.user_code.as_str()) {
                    ui.text_centered(Face::Regular, 11.0, b[0] + b[2] / 2.0, b[1] + 42.0, color::MUTED(), "Code copied");
                }
            }
            (_, State::Starting | State::Finishing) => spinner(ui, b[0] + b[2] / 2.0, b[1] + 18.0, t),
            (Some(_), _) => {
                small_button(ui, b, "Sign out", pressed(self, b));
                self.hits.push((b, Hit::SignOut));
            }
            (None, _) => {
                button(ui, b, "Sign in", true, pressed(self, b));
                self.hits.push((b, Hit::SignIn));
            }
        }
        y += h + GAP;

        // 2. From Mojang.
        let (body, progress): (String, Option<f32>) = match &download {
            Download::Working { stage, done, total } => (
                format!(
                    "{stage}… {:.0} of {:.0} MB",
                    *done as f32 / 1e6,
                    (*total as f32 / 1e6).max(1.0)
                ),
                Some(if *total > 0 { *done as f32 / *total as f32 } else { 0.0 }),
            ),
            Download::Failed(e) => (format!("The download stopped: {e}"), None),
            _ if mojang => ("Textures, sounds, languages and world data are here.".into(), None),
            _ if !account_done => ("Textures, sounds, languages and world data (about 600 MB) download from Mojang once you've signed in.".into(), None),
            _ => ("Textures, sounds, languages and world data (about 600 MB) download straight from Mojang. Use Wi-Fi.".into(), None),
        };
        let lines = wrap(ui, Face::Regular, 13.0, &body, text_w - 150.0);
        let h = (58.0 + lines.len() as f32 * 19.0 + if progress.is_some() { 16.0 } else { 0.0 }).max(84.0);
        card(ui, y, h);
        step(ui, "2", mojang, y);
        ui.text(Face::SemiBold, 16.0, text_x, y + 16.0, color::TEXT(), "Game files from Mojang");
        for (i, l) in lines.iter().enumerate() {
            let colour = if matches!(download, Download::Failed(_)) { color::hex(0xf07a68, 255) } else { color::MUTED() };
            ui.text(Face::Regular, 13.0, text_x, y + 40.0 + i as f32 * 19.0, colour, l);
        }
        if let Some(p) = progress {
            let py = y + h - 20.0;
            let pw = text_w - 150.0;
            ui.rounded(text_x, py, pw, 6.0, 3.0, color::with_alpha(color::TEXT(), 0.12));
            ui.rounded(text_x, py, (pw * p.clamp(0.0, 1.0)).max(6.0), 6.0, 3.0, color::ACCENT());
        }
        let b = [area[0] + width - 150.0, y + 18.0, 132.0, 36.0];
        match &download {
            Download::Working { .. } => spinner(ui, b[0] + b[2] / 2.0, b[1] + 18.0, t),
            _ if account_done => {
                let label = if mojang { "Check again" } else if matches!(download, Download::Failed(_)) { "Try again" } else { "Download" };
                if mojang {
                    small_button(ui, b, label, pressed(self, b));
                } else {
                    button(ui, b, label, true, pressed(self, b));
                }
                self.hits.push((b, Hit::DownloadFiles));
            }
            _ => {}
        }
        y += h + GAP;

        // 3. From a computer.
        let body = if missing.is_empty() {
            "The files Horizon's preparer makes are here too.".to_owned()
        } else {
            "Some files can only be made by Minecraft's own Java code, which iPhones can't run. On a computer with the Horizon launcher, prepare 26.3 (it makes .local/horizon-client/26.3), then copy everything in that folder except assets and data into Files › On My iPhone › Horizon › resources. About 100 MB.".to_owned()
        };
        let lines = wrap(ui, Face::Regular, 13.0, &body, text_w);
        let h = 58.0 + lines.len() as f32 * 19.0;
        card(ui, y, h);
        step(ui, "3", missing.is_empty(), y);
        ui.text(Face::SemiBold, 16.0, text_x, y + 16.0, color::TEXT(), "Files made on a computer");
        for (i, l) in lines.iter().enumerate() {
            ui.text(Face::Regular, 13.0, text_x, y + 40.0 + i as f32 * 19.0, color::MUTED(), l);
        }
        y += h + GAP;
        if ready {
            ui.text(Face::Medium, 14.0, area[0] + 4.0, y + 8.0, color::hex(0x45c27a, 255), "Everything's ready: press Play.");
            y += 40.0;
        }
        y = self.skin_card(ui, area, y, t, signed_in.is_some());
        y + 40.0 - y0
    }

    /// The button beside Play (iPhone app only): its label, what it does, and the line under it
    /// (the update line and the last check's result).
    fn update_button_label(&self) -> Option<(String, Hit, String)> {
        use crate::app_update::State;
        crate::app_update::current_version()?;
        let line = self.update_prefs.channel.label();
        Some(match &*self.update.lock().unwrap() {
            State::Checking => ("Checking…".to_owned(), Hit::Nothing, format!("{line} updates")),
            State::Available(u) => (format!("Update to {}", u.version), Hit::UpdateNow, format!("{line} · new build")),
            State::Current => ("Check for updates".to_owned(), Hit::CheckUpdate, format!("{line} · up to date")),
            State::Failed(_) => ("Check for updates".to_owned(), Hit::CheckUpdate, format!("{line} · couldn't check")),
            State::Idle => ("Check for updates".to_owned(), Hit::CheckUpdate, format!("{line} updates")),
        })
    }

    /// The offered update, handed to SideStore/AltStore (or its page opened).
    fn install_update(&mut self) -> Option<Action> {
        let crate::app_update::State::Available(update) = self.update.lock().unwrap().clone() else {
            return None;
        };
        ui_sounds::play(Sfx::Tap);
        self.update_answered = Some(update.version.clone());
        if crate::app_update::in_livecontainer() {
            // SideStore would install a second Horizon beside LiveContainer: LiveContainer installs
            // it over its own copy instead (multitask mode: straight away; else from its + menu).
            if crate::app_update::in_liveprocess() {
                let link = format!("livecontainer://install?url={}", crate::modrinth::encode(&update.ipa));
                self.pending_actions.push(Action::OpenUrl(link));
            }
            self.modal = Some(Modal::Details {
                title: format!("Update to Horizon {}", update.version),
                badge: "LiveContainer".to_owned(),
                body: "The download link is copied.\n\n1. Go back to LiveContainer (close Horizon).\n2. Tap + at the top left, then Install from URL.\n3. Paste the link and tap OK.\n4. Pick Replace (not Install as new).\n\nYour worlds and settings stay.".to_owned(),
            });
            return Some(Action::CopyText(update.ipa));
        }
        self.news(format!("Installing Horizon {} through SideStore (or AltStore)…", update.version), false);
        Some(Action::InstallUpdate { ipa: update.ipa, page: update.page })
    }

    /// A newer app version: a card at the bottom with Update now and Later; with Auto-update on
    /// it counts down and installs by itself.
    fn draw_update(&mut self, ui: &mut Ui, sidebar: f32) {
        use crate::app_update::State;
        let state = self.update.lock().unwrap().clone();
        let update = match state {
            State::Available(u) => u,
            State::Current | State::Failed(_) if self.update_manual => {
                self.update_manual = false;
                let line = match state {
                    State::Failed(e) => format!("Couldn't check for updates: {e}"),
                    _ => "Horizon is up to date.".to_owned(),
                };
                let failed = line.starts_with("Couldn't");
                self.news(line, failed);
                return;
            }
            _ => return,
        };
        let skipped = self.update_prefs.skip.as_deref() == Some(update.version.as_str());
        if self.update_answered.as_deref() == Some(update.version.as_str())
            || (skipped && !self.update_manual)
            || self.launching.is_some()
            || self.modal.is_some()
        {
            return;
        }
        let since = match &self.update_shown {
            Some((v, at)) if *v == update.version => *at,
            _ => {
                let now = Instant::now();
                self.update_shown = Some((update.version.clone(), now));
                ui_sounds::play(Sfx::Done);
                now
            }
        };
        // LiveContainer needs the player's taps to install: no countdown there.
        let auto = self.update_prefs.auto && !self.update_manual && !crate::app_update::in_livecontainer();
        let left = UPDATE_COUNTDOWN - since.elapsed().as_secs_f32();
        if auto && left <= 0.0 {
            if let Some(action) = self.install_update() {
                self.pending_actions.push(action);
            }
            return;
        }
        let appear = (since.elapsed().as_secs_f32() * 4.0).min(1.0);
        let x = sidebar + PAD + 8.0;
        let width = (ui.w - x - PAD - 8.0).min(560.0);
        let x = ui.w - PAD - 8.0 - width;
        let h = 92.0;
        let y = ui.h - PAD - h + (1.0 - appear) * 16.0;
        ui.rounded(x, y, width, h, 14.0, color::with_alpha(color::PLATE(), appear * 0.98));
        ui.rounded(x, y, 4.0, h, 2.0, color::with_alpha(color::ACCENT(), appear));
        let text_w = width - 32.0 - 230.0;
        ui.text(Face::SemiBold, 15.0, x + 16.0, y + 14.0, color::with_alpha(color::TEXT(), appear),
            &format!("Horizon {} is out", update.version));
        let sub = if auto {
            format!("Updating in {} s · worlds and settings stay", left.ceil() as i32)
        } else if update.notes.is_empty() {
            "Worlds and settings stay.".to_owned()
        } else {
            update.notes.clone()
        };
        let sub = ellipsize(ui, Face::Regular, 13.0, &sub, text_w);
        ui.text(Face::Regular, 13.0, x + 16.0, y + 38.0, color::with_alpha(color::MUTED(), appear), &sub);
        let pressed = |me: &Self, r: [f32; 4]| inside(r, me.pointer) && me.down.is_some();
        let later = [x + width - 230.0, y + 28.0, 96.0, 36.0];
        let now = [x + width - 126.0, y + 28.0, 112.0, 36.0];
        button(ui, later, "Later", false, pressed(self, later));
        button(ui, now, "Update now", true, pressed(self, now));
        self.hits.push((later, Hit::UpdateLater));
        self.hits.push((now, Hit::UpdateNow));
        if auto {
            // The countdown, running out along the bottom.
            let f = (left / UPDATE_COUNTDOWN).clamp(0.0, 1.0);
            ui.rounded(x + 16.0, y + h - 12.0, (width - 32.0) * f, 3.0, 1.5, color::ACCENT());
        }
    }

    /// About's App icon row: the home screen icons, the one in use ringed. Its height.
    fn icon_row(&mut self, ui: &mut Ui, area: [f32; 4]) -> f32 {
        let now = crate::phone::ios::app_icon();
        ui.text(Face::SemiBold, 14.0, area[0] + 4.0, area[1], color::TEXT(), "App icon");
        let size = 52.0;
        let mut x = area[0] + 4.0;
        let y = area[1] + 26.0;
        for (name, colours) in APP_ICONS {
            if x + size > area[0] + area[2] {
                break;
            }
            let on = now.as_deref() == name;
            if on {
                ui.border(x - 4.0, y - 4.0, size + 8.0, size + 8.0, size * 0.3, color::ACCENT());
                ui.border(x - 3.0, y - 3.0, size + 6.0, size + 6.0, size * 0.28, color::ACCENT());
            }
            let r = [x, y, size, size];
            let lift = if inside(r, self.pointer) && self.down.is_some() { 2.0 } else { 0.0 };
            app_icon(ui, x + lift, y + lift, size - 2.0 * lift, colours);
            let label = name.unwrap_or("Horizon");
            ui.text_centered(Face::Regular, 11.0, x + size / 2.0, y + size + 6.0, color::MUTED(), label);
            self.hits.push((r, Hit::AppIcon(name)));
            x += size + 22.0;
        }
        26.0 + size + 30.0
    }

    /// Setup's Skin card at `y`: the skin spinning, and Photos / Files / Use this skin. Where the
    /// next card goes.
    fn skin_card(&mut self, ui: &mut Ui, area: [f32; 4], y: f32, t: f32, signed_in: bool) -> f32 {
        use crate::skin_change::{self as sc, Status};
        if let Some(result) = crate::phone::ios::take_picked_image() {
            sc::picked(&self.skin, result);
        }
        if signed_in {
            sc::fetch_current(&self.skin);
        }
        let pressed = |me: &Self, r: [f32; 4]| inside(r, me.pointer) && me.down.is_some();
        let s = self.skin.lock().unwrap();
        let (skin, slim, picked) = match &s.picked {
            Some((skin, _)) => (Some(skin.clone()), s.slim, true),
            None => (s.current.clone(), s.current_slim, false),
        };
        let status = s.status.clone();
        drop(s);
        let width = area[2];
        let h = 236.0;
        ui.rounded(area[0], y, width, h, 14.0, color::with_alpha(color::RAISED(), 0.7));
        // The preview, turning slowly (a picked skin turns faster).
        let preview_w = 150.0;
        let (cx, top) = (area[0] + 18.0 + preview_w / 2.0, y + 22.0);
        ui.rounded(area[0] + 18.0, y + 14.0, preview_w, h - 28.0, 12.0, color::with_alpha(color::BG(), 0.5));
        match &skin {
            Some(skin) => sc::draw(ui, skin, slim, cx, top + 6.0, 6.0, t * if picked { 1.1 } else { 0.6 }),
            None if status == Status::Loading => spinner(ui, cx, y + h / 2.0, t),
            None => ui.text_centered(Face::Regular, 12.0, cx, y + h / 2.0 - 8.0, color::MUTED(), "No skin yet"),
        }
        let tx = area[0] + 18.0 + preview_w + 22.0;
        let tw = width - (tx - area[0]) - 18.0;
        ui.text(Face::SemiBold, 16.0, tx, y + 16.0, color::TEXT(), "Skin");
        let (body, failed) = match (&status, signed_in, picked) {
            (_, false, _) => ("Sign in first (step 1) to change your skin.".to_owned(), false),
            (Status::Failed(e), ..) => (format!("That didn't work: {e}."), true),
            (Status::Uploading, ..) => ("Sending it to Mojang…".to_owned(), false),
            (Status::Done, _, false) => ("Done: it's your skin everywhere, on every server.".to_owned(), false),
            (_, _, true) => ("Here it is. Pick the arms that fit, then use it: it changes on every server you play on.".to_owned(), false),
            _ => ("Pick a 64×64 PNG skin from Photos or Files: it goes on your account, so you wear it everywhere.".to_owned(), false),
        };
        let lines = wrap(ui, Face::Regular, 13.0, &body, tw);
        for (i, l) in lines.iter().enumerate() {
            let colour = if failed { color::hex(0xf07a68, 255) } else { color::MUTED() };
            ui.text(Face::Regular, 13.0, tx, y + 40.0 + i as f32 * 19.0, colour, l);
        }
        if !signed_in {
            return y + h + GAP;
        }
        let by = y + h - 18.0 - 36.0;
        let mut bx = tx;
        let mut place = |ui: &mut Ui, me: &mut Self, label: &str, hit: Hit, accent: bool, small: bool| {
            let w = ui.measure(Face::Medium, 14.0, label) + 32.0;
            let r = [bx, by, w, 36.0];
            if small {
                small_button(ui, [r[0], r[1] + 3.0, r[2], 30.0], label, pressed(me, r));
            } else {
                button(ui, r, label, accent, pressed(me, r));
            }
            me.hits.push((r, hit));
            bx += w + GAP;
        };
        if status == Status::Uploading {
            spinner(ui, tx + 18.0, by + 18.0, t);
        } else if picked {
            place(ui, self, "Use this skin", Hit::SkinUpload, true, false);
            place(ui, self, if slim { "Arms: Slim" } else { "Arms: Classic" }, Hit::SkinArms, false, true);
            place(ui, self, "Cancel", Hit::SkinCancel, false, true);
        } else {
            place(ui, self, "From Photos", Hit::SkinPick(true), true, false);
            place(ui, self, "From Files", Hit::SkinPick(false), false, false);
        }
        y + h + GAP
    }

    fn draw_about(&mut self, ui: &mut Ui, area: [f32; 4]) {
        // The app's version, Check for updates and Auto-update (iPhone app only).
        let area = match crate::app_update::current_version() {
            Some(version) => {
                let pressed = |me: &Self, r: [f32; 4]| inside(r, me.pointer) && me.down.is_some();
                let status = match &*self.update.lock().unwrap() {
                    crate::app_update::State::Checking => "Checking for updates…".to_owned(),
                    crate::app_update::State::Available(u) => format!("Horizon {} is out", u.version),
                    crate::app_update::State::Current => "Up to date".to_owned(),
                    crate::app_update::State::Failed(_) => "Couldn't check for updates".to_owned(),
                    crate::app_update::State::Idle => String::new(),
                };
                ui.text(Face::SemiBold, 16.0, area[0] + 4.0, area[1] + 4.0, color::TEXT(), &format!("Horizon {version}"));
                ui.text(Face::Regular, 12.0, area[0] + 4.0, area[1] + 28.0, color::MUTED(), &status);
                let auto = [area[0] + area[2] - 170.0, area[1], 166.0, 36.0];
                // The update line: Release, or Nightly (every build). Check for updates is beside Play.
                let channel = [auto[0] - 178.0, area[1], 170.0, 36.0];
                let label = if self.update_prefs.auto { "Auto-update: On" } else { "Auto-update: Off" };
                let line = format!("Updates: {}", self.update_prefs.channel.label());
                let nightly = self.update_prefs.channel == crate::app_update::Channel::Nightly;
                button(ui, channel, &line, nightly, pressed(self, channel));
                button(ui, auto, label, self.update_prefs.auto, pressed(self, auto));
                self.hits.push((channel, Hit::ToggleChannel));
                self.hits.push((auto, Hit::ToggleAutoUpdate));
                let log = [channel[0] - 118.0, area[1], 110.0, 36.0];
                button(ui, log, "Send log", false, pressed(self, log));
                self.hits.push((log, Hit::SendLog));
                let used = 56.0 + self.icon_row(ui, [area[0], area[1] + 56.0, area[2], area[3]]);
                [area[0], area[1] + used, area[2], area[3] - used]
            }
            None => {
                // Elsewhere: Send log alone (the zip's folder opens).
                let log = [area[0] + area[2] - 114.0, area[1], 110.0, 36.0];
                let down = inside(log, self.pointer) && self.down.is_some();
                button(ui, log, "Send log", false, down);
                self.hits.push((log, Hit::SendLog));
                [area[0], area[1] + 48.0, area[2], area[3] - 48.0]
            }
        };
        let mut lines: Vec<(Face, f32, u32, String)> = Vec::new();
        let width = area[2] - 8.0;
        for (kind, text) in credits() {
            let (face, size, colour, gap) = match kind {
                Credit::Heading => (Face::SemiBold, 16.0, color::TEXT(), 14.0),
                Credit::Line => (Face::Regular, 13.0, color::TEXT(), 0.0),
                Credit::Note => (Face::Regular, 12.0, color::MUTED(), 0.0),
            };
            if gap > 0.0 {
                lines.push((face, gap, 0, String::new()));
            }
            for l in wrap(ui, face, size, &text, width) {
                lines.push((face, size, colour, l));
            }
        }
        let content: f32 = lines.iter().map(|(_, size, colour, _)| if *colour == 0 { *size } else { size * 1.5 }).sum::<f32>() + 20.0;
        self.list(ui, area, content, |_, ui, y0| {
            let mut y = y0;
            for (face, size, colour, text) in &lines {
                if *colour == 0 {
                    y += size;
                    continue;
                }
                ui.text(*face, *size, area[0] + 4.0, y, *colour, text);
                y += size * 1.5;
            }
        });
    }

    fn draw_news(&mut self, ui: &mut Ui, sidebar: f32) {
        let news = self.registry.lock().unwrap().news.clone();
        let Some((line, failed, at)) = news else {
            return;
        };
        if self.heard != Some(at) {
            self.heard = Some(at);
            let queued = line.contains("is queued");
            ui_sounds::play(match (failed, queued) {
                (true, _) => Sfx::Error,
                (false, true) => Sfx::Queue,
                _ => Sfx::Done,
            });
        }
        let age = at.elapsed().as_secs_f32();
        let life = 5.0;
        if age > life {
            return;
        }
        let a = (age * 4.0).min(1.0) * ((life - age) * 2.0).min(1.0);
        let x = sidebar + PAD + 8.0;
        let width = ui.w - x - PAD - 8.0;
        let lines = wrap(ui, Face::Medium, 13.0, &line, width - 32.0);
        let h = lines.len() as f32 * 20.0 + 20.0;
        let y = ui.h - PAD - h + (1.0 - a) * 12.0;
        let plate = if failed { color::hex(0x5a1f1a, 240) } else { color::with_alpha(color::PLATE(), 0.96) };
        ui.rounded(x, y, width, h, 12.0, color::with_alpha(plate, a));
        ui.rounded(x, y, 4.0, h, 2.0, color::with_alpha(if failed { color::hex(0xf07a68, 255) } else { color::ACCENT() }, a));
        for (i, l) in lines.iter().enumerate() {
            ui.text(Face::Medium, 13.0, x + 16.0, y + 10.0 + i as f32 * 20.0, color::with_alpha(color::TEXT(), a), l);
        }
    }

    fn draw_modal(&mut self, ui: &mut Ui, t: f32) {
        let (w, h) = (ui.w, ui.h);
        // Everything under the modal stops taking taps.
        self.hits.clear();
        ui.rounded(0.0, 0.0, w, h, 0.0, color::hex(0x000000, 150));
        let cw = 440.0f32.min(w - 48.0);
        if let Some(Modal::Details { title, badge, body }) = self.modal.clone() {
            self.draw_details(ui, &title, &badge, &body);
            return;
        }
        if let Some(Modal::ModSettings { title, .. }) = self.modal.clone() {
            self.draw_mod_settings(ui, &title);
            return;
        }
        let (title, body, ok, field) = match self.modal.clone() {
            Some(Modal::Name { rename, text }) => (
                if rename.is_some() { "Rename instance" } else { "New instance" }.to_owned(),
                if rename.is_some() {
                    String::new()
                } else {
                    "It starts with your current settings and no mods. Worlds are shared.".to_owned()
                },
                if rename.is_some() { "Rename" } else { "Create" },
                Some(text),
            ),
            Some(Modal::ConfirmDelete(id)) => {
                let name = self
                    .instances
                    .iter()
                    .find(|i| i.id == id)
                    .map_or(id.clone(), |i| i.name.clone());
                (
                    format!("Delete {name}?"),
                    "Its settings and mods go. Worlds are shared, so they stay.".into(),
                    "Delete",
                    None,
                )
            }
            Some(Modal::Notice(text)) if text == GAME_FILES_HELP => ("Game files needed".into(), text, "OK", None),
            Some(Modal::Notice(text)) => ("Can't do that".into(), text, "OK", None),
            Some(Modal::Reopen(text)) => ("Reopen Horizon".into(), text, "Close Horizon", None),
            Some(Modal::SettingText { index, text, .. }) => (
                self.mod_settings.get(index).map_or_else(String::new, |e| e.label()),
                String::new(),
                "Save",
                Some(text),
            ),
            Some(Modal::CompilerAddress(text)) => (
                "Mod compiler".into(),
                "The compiler's address and port, like 192.168.1.162:26840. Empty = that one.".into(),
                "Save",
                Some(text),
            ),
            Some(Modal::SafeStart) => (
                "Horizon stopped last time".into(),
                "It closed while you were playing. Start once with every mod off and the Battery \
                 Saver preset? If it keeps happening, About › Send log makes a zip for a bug report."
                    .into(),
                "Start safely",
                None,
            ),
            Some(Modal::Details { .. } | Modal::ModSettings { .. }) | None => return,
        };
        let lines = wrap(ui, Face::Regular, 14.0, &body, cw - 48.0);
        let ch = 24.0 + 36.0 + lines.len() as f32 * 22.0 + if field.is_some() { 56.0 } else { 0.0 } + 24.0 + 40.0 + 24.0;
        // Keep it above the on-screen keyboard (the lower part of the screen).
        let cy = if field.is_some() { (h * 0.08).max(16.0) } else { (h - ch) / 2.0 };
        let cx = (w - cw) / 2.0;
        ui.rounded(cx, cy, cw, ch, 18.0, color::SURFACE());
        ui.border(cx, cy, cw, ch, 18.0, color::BORDER());
        self.hits.push(([cx, cy, cw, ch], Hit::Nothing));
        let mut y = cy + 24.0;
        ui.text(Face::SemiBold, 20.0, cx + 24.0, y, color::TEXT(), &title);
        y += 36.0;
        for l in &lines {
            ui.text(Face::Regular, 14.0, cx + 24.0, y, color::MUTED(), l);
            y += 22.0;
        }
        if let Some(text) = &field {
            let r = [cx + 24.0, y + 4.0, cw - 48.0, 40.0];
            ui.rounded(r[0], r[1], r[2], r[3], 10.0, color::RAISED());
            ui.border(r[0], r[1], r[2], r[3], 10.0, color::ACCENT());
            let shown = if text.is_empty() { "Name" } else { text.as_str() };
            let tw = ui.text_line(
                Face::Regular,
                15.0,
                40.0,
                r[0] + 14.0,
                r[1],
                if text.is_empty() { color::MUTED() } else { color::TEXT() },
                shown,
            );
            if (t * 2.0).fract() < 0.55 {
                let caret_x = r[0] + 14.0 + if text.is_empty() { 0.0 } else { tw } + 1.0;
                ui.rounded(caret_x, r[1] + 10.0, 2.0, 20.0, 1.0, color::ACCENT());
            }
            y += 56.0;
        }
        y += 24.0;
        let notice = matches!(self.modal, Some(Modal::Notice(_)));
        let ow = ui.measure(Face::Medium, 14.0, ok) + 40.0;
        let o = [cx + cw - 24.0 - ow, y, ow, 40.0];
        let danger = matches!(self.modal, Some(Modal::ConfirmDelete(_)));
        let pressed = inside(o, self.pointer) && self.down.is_some();
        let plate = if danger { color::hex(0xf07a68, 255) } else { color::ACCENT() };
        ui.rounded(o[0], o[1], o[2], o[3], 20.0, if pressed { color::with_alpha(plate, 0.8) } else { plate });
        ui.text_line(Face::Medium, 14.0, 40.0, o[0] + 20.0, o[1], color::ON_ACCENT(), ok);
        self.hits.push((o, Hit::ModalOk));
        if !notice {
            let cancel = if matches!(self.modal, Some(Modal::SafeStart)) { "Normal start" } else { "Cancel" };
            let cw2 = ui.measure(Face::Medium, 14.0, cancel) + 40.0;
            let c = [o[0] - GAP - cw2, y, cw2, 40.0];
            small_button(ui, c, cancel, inside(c, self.pointer) && self.down.is_some());
            self.hits.push((c, Hit::ModalCancel));
        }
    }
}

impl Launcher {
    /// A mod's page: its kind, name and whole description in a card that scrolls when long,
    /// with Close under it.
    fn draw_details(&mut self, ui: &mut Ui, title: &str, badge: &str, body: &str) {
        let (w, h) = (ui.w, ui.h);
        let cw = 520.0f32.min(w - 48.0);
        let text_w = cw - 48.0;
        let mut lines: Vec<String> = Vec::new();
        for paragraph in body.split('\n') {
            if paragraph.trim().is_empty() {
                lines.push(String::new());
            } else {
                lines.extend(wrap(ui, Face::Regular, 14.0, paragraph, text_w));
            }
        }
        let title_lines = wrap(ui, Face::SemiBold, 20.0, title, text_w);
        let head = 24.0 + 26.0 + title_lines.len() as f32 * 28.0 + 8.0;
        let foot = 24.0 + 40.0 + 24.0;
        let body_h: f32 = lines.iter().map(|l| if l.is_empty() { 10.0 } else { 22.0 }).sum();
        let ch = (head + body_h + foot).min(h - 32.0);
        let view = ch - head - foot;
        self.modal_scroll.1 = (body_h - view).max(0.0);
        self.modal_scroll.0 = self.modal_scroll.0.clamp(0.0, self.modal_scroll.1);
        let (cx, cy) = ((w - cw) / 2.0, (h - ch) / 2.0);
        ui.rounded(cx, cy, cw, ch, 18.0, color::SURFACE());
        ui.border(cx, cy, cw, ch, 18.0, color::BORDER());
        self.hits.push(([cx, cy, cw, ch], Hit::Nothing));
        let colour = match badge {
            "CONTENT" => 0x45c27a,
            "NATIVE" => 0xe0a84f,
            "PACK" => 0x6fb3ff,
            "SHADER" => 0xc58bff,
            _ => 0x9a86ff,
        };
        let bw = ui.measure(Face::Mono, 10.0, badge) + 12.0;
        ui.rounded(cx + 24.0, cy + 24.0, bw, 18.0, 5.0, color::hex(colour, 50));
        ui.text_line(Face::Mono, 10.0, 18.0, cx + 30.0, cy + 24.0, color::hex(colour, 255), badge);
        let mut y = cy + 24.0 + 26.0;
        for l in &title_lines {
            ui.text(Face::SemiBold, 20.0, cx + 24.0, y, color::TEXT(), l);
            y += 28.0;
        }
        y += 8.0;
        let top = y;
        let start = ui.batch.vertices.len();
        let mut ly = top - self.modal_scroll.0;
        for l in &lines {
            if l.is_empty() {
                ly += 10.0;
                continue;
            }
            if ly + 22.0 > top - 22.0 && ly < top + view + 22.0 {
                ui.text(Face::Regular, 14.0, cx + 24.0, ly, color::MUTED(), l);
            }
            ly += 22.0;
        }
        ui.clip_since(start, cx, top, cw, view);
        if self.modal_scroll.1 > 0.0 {
            let bar_h = (view * view / body_h).max(24.0);
            let by = top + (view - bar_h) * (self.modal_scroll.0 / self.modal_scroll.1);
            ui.rounded(cx + cw - 12.0, by, 3.0, bar_h, 1.5, color::with_alpha(color::TEXT(), 0.25));
        }
        let ow = ui.measure(Face::Medium, 14.0, "Close") + 40.0;
        let o = [cx + cw - 24.0 - ow, cy + ch - 24.0 - 40.0, ow, 40.0];
        let pressed = inside(o, self.pointer) && self.down.is_some();
        ui.rounded(o[0], o[1], o[2], o[3], 20.0, if pressed { color::with_alpha(color::ACCENT(), 0.8) } else { color::ACCENT() });
        ui.text_line(Face::Medium, 14.0, 40.0, o[0] + 20.0, o[1], color::ON_ACCENT(), "Close");
        self.hits.push((o, Hit::ModalCancel));
        // Mod settings on touch: when the mod has settings in this instance.
        if let Some(id) = self.details_id.clone()
            && !crate::mod_config::load(&self.current().dir, &id).is_empty()
        {
            let sw = ui.measure(Face::Medium, 14.0, "Settings") + 40.0;
            let r = [o[0] - GAP - sw, o[1], sw, 40.0];
            small_button(ui, r, "Settings", inside(r, self.pointer) && self.down.is_some());
            self.hits.push((r, Hit::ModSettings(id)));
        }
    }

    /// A mod's settings as rows: a switch for true/false, − and + for numbers, a field for
    /// text; each change is saved at once.
    fn draw_mod_settings(&mut self, ui: &mut Ui, title: &str) {
        let (w, h) = (ui.w, ui.h);
        let cw = 560.0f32.min(w - 48.0);
        let row_h = 52.0;
        let head = 24.0 + 28.0 + 26.0;
        let foot = 24.0 + 40.0 + 24.0;
        let body_h = (self.mod_settings.len().max(1)) as f32 * row_h;
        let ch = (head + body_h + foot).min(h - 32.0);
        let view = ch - head - foot;
        self.modal_scroll.1 = (body_h - view).max(0.0);
        self.modal_scroll.0 = self.modal_scroll.0.clamp(0.0, self.modal_scroll.1);
        let (cx, cy) = ((w - cw) / 2.0, (h - ch) / 2.0);
        ui.rounded(cx, cy, cw, ch, 18.0, color::SURFACE());
        ui.border(cx, cy, cw, ch, 18.0, color::BORDER());
        self.hits.push(([cx, cy, cw, ch], Hit::Nothing));
        let shown = ellipsize(ui, Face::SemiBold, 20.0, &format!("{title} settings"), cw - 48.0);
        ui.text(Face::SemiBold, 20.0, cx + 24.0, cy + 24.0, color::TEXT(), &shown);
        ui.text(Face::Regular, 12.0, cx + 24.0, cy + 52.0, color::MUTED(), "Saved at once; most mods read them when a world opens.");
        let top = cy + head;
        let start = ui.batch.vertices.len();
        if self.mod_settings.is_empty() {
            ui.text(Face::Regular, 14.0, cx + 24.0, top + 14.0, color::MUTED(), "No settings yet: play once with the mod on.");
        }
        let pressed = |me: &Self, r: [f32; 4]| inside(r, me.pointer) && me.down.is_some();
        for i in 0..self.mod_settings.len() {
            let y = top + i as f32 * row_h - self.modal_scroll.0;
            if y + row_h < top || y > top + view {
                continue;
            }
            let entry = self.mod_settings[i].clone();
            if i > 0 {
                ui.rounded(cx + 24.0, y, cw - 48.0, 1.0, 0.0, color::BORDER());
            }
            let right = cx + cw - 24.0;
            let control_w = match entry.value {
                crate::mod_config::Value::Bool(_) => 52.0,
                crate::mod_config::Value::Number(..) => 150.0,
                crate::mod_config::Value::Text(_) => 180.0,
            };
            let label = ellipsize(ui, Face::Regular, 14.0, &entry.label(), cw - 48.0 - control_w - 12.0);
            ui.text_line(Face::Regular, 14.0, row_h, cx + 24.0, y, color::TEXT(), &label);
            let visible = |r: [f32; 4]| r[1] >= top - 1.0 && r[1] + r[3] <= top + view + 1.0;
            match &entry.value {
                crate::mod_config::Value::Bool(on) => {
                    let r = [right - 52.0, y + 12.0, 52.0, 28.0];
                    let plate = if *on { color::ACCENT() } else { color::RAISED() };
                    ui.rounded(r[0], r[1], r[2], r[3], 14.0, plate);
                    let knob = if *on { r[0] + 26.0 } else { r[0] + 2.0 };
                    ui.rounded(knob, r[1] + 2.0, 24.0, 24.0, 12.0, color::TEXT());
                    if visible(r) {
                        self.hits.push((r, Hit::SettingToggle(i)));
                    }
                }
                crate::mod_config::Value::Number(..) => {
                    let minus = [right - 150.0, y + 8.0, 40.0, 36.0];
                    let plus = [right - 40.0, y + 8.0, 40.0, 36.0];
                    small_button(ui, minus, "\u{2212}", pressed(self, minus));
                    small_button(ui, plus, "+", pressed(self, plus));
                    let v = entry.value.shown();
                    let vw = ui.measure(Face::Medium, 14.0, &v);
                    ui.text_line(Face::Medium, 14.0, row_h, right - 95.0 - vw / 2.0, y, color::TEXT(), &v);
                    if visible(minus) {
                        self.hits.push((minus, Hit::SettingStep(i, false)));
                        self.hits.push((plus, Hit::SettingStep(i, true)));
                    }
                }
                crate::mod_config::Value::Text(t) => {
                    let r = [right - 180.0, y + 8.0, 180.0, 36.0];
                    ui.rounded(r[0], r[1], r[2], r[3], 10.0, if pressed(self, r) { color::HOVER() } else { color::RAISED() });
                    let shown = ellipsize(ui, Face::Regular, 13.0, if t.is_empty() { "(empty)" } else { t }, 160.0);
                    ui.text_line(Face::Regular, 13.0, 36.0, r[0] + 10.0, r[1], color::TEXT(), &shown);
                    if visible(r) {
                        self.hits.push((r, Hit::SettingEdit(i)));
                    }
                }
            }
        }
        ui.clip_since(start, cx, top, cw, view);
        if self.modal_scroll.1 > 0.0 {
            let bar_h = (view * view / body_h).max(24.0);
            let by = top + (view - bar_h) * (self.modal_scroll.0 / self.modal_scroll.1);
            ui.rounded(cx + cw - 12.0, by, 3.0, bar_h, 1.5, color::with_alpha(color::TEXT(), 0.25));
        }
        let ow = ui.measure(Face::Medium, 14.0, "Done") + 40.0;
        let o = [cx + cw - 24.0 - ow, cy + ch - 24.0 - 40.0, ow, 40.0];
        ui.rounded(o[0], o[1], o[2], o[3], 20.0, if pressed(self, o) { color::with_alpha(color::ACCENT(), 0.8) } else { color::ACCENT() });
        ui.text_line(Face::Medium, 14.0, 40.0, o[0] + 20.0, o[1], color::ON_ACCENT(), "Done");
        self.hits.push((o, Hit::ModalCancel));
    }
}

/// A setting's − (false) or + (true).
fn hit_step(hit: &Hit) -> Option<bool> {
    match hit {
        Hit::SettingStep(_, up) => Some(*up),
        _ => None,
    }
}

// ---- credits ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Credit {
    Heading,
    Line,
    Note,
}

/// The native mods built in, as `ios/native_mods.py` lists them for the credits
/// (`HORIZON_NATIVE_CREDITS`: id, name, version, authors, license, source, modified).
pub fn native_credits() -> Vec<serde_json::Value> {
    static PARSED: std::sync::OnceLock<Vec<serde_json::Value>> = std::sync::OnceLock::new();
    PARSED
        .get_or_init(|| {
            option_env!("HORIZON_NATIVE_CREDITS")
                .and_then(|t| serde_json::from_str::<Vec<serde_json::Value>>(t).ok())
                .unwrap_or_default()
        })
        .clone()
}

/// The About tab: who made what is in this app, under which license.
pub fn credits() -> Vec<(Credit, String)> {
    use Credit::*;
    let mut out = vec![
        (Heading, "Horizon".to_owned()),
        (Line, "Minecraft: Java Edition 26.3 rewritten in Rust, by Ludovic Marie and the Horizon contributors. MIT License. github.com/horizon-rust/horizon".to_owned()),
        (Line, "iPhone and iPad port, launcher, touch controls and mod touch support: LeSinclair, on Horizon's MIT License.".to_owned()),
        (Note, "Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft. The game files come from your own copy of Minecraft: Java Edition; this app includes none of them.".to_owned()),
    ];
    let mods = native_credits();
    if !mods.is_empty() {
        out.push((Heading, format!("Built-in mods ({})", mods.len())));
        for m in &mods {
            let field = |k: &str| m[k].as_str().unwrap_or("").to_owned();
            let authors: Vec<&str> = m["authors"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            let modified = if m["modified"].as_bool().unwrap_or(false) {
                " Modified for this build (API fixes; see the source)."
            } else {
                ""
            };
            out.push((
                Line,
                format!(
                    "{} {} by {}. {}. {}{}",
                    field("name"),
                    field("version"),
                    if authors.is_empty() { "its author".to_owned() } else { authors.join(", ") },
                    field("license"),
                    field("source"),
                    modified
                ),
            ));
        }
        out.push((Note, "From Horizon's mod registry (github.com/horizon-rust/horizon-mods). The GPL and LGPL mods' licenses cover their code in this app; its complete source comes with the release.".to_owned()));
    }
    out.extend([
        (Heading, "Sounds, fonts and art".to_owned()),
        (Line, "Interface Sounds by Kenney (kenney.nl), CC0 1.0.".to_owned()),
        (Line, "Geist and Geist Mono by The Geist Project Authors (Vercel); Pixelify Sans by The Pixelify Sans Project Authors; Bricolage Grotesque by The Bricolage Grotesque Project Authors: SIL Open Font License 1.1.".to_owned()),
        (Line, "Pixelarticons by Gerrit Halfmann, MIT License.".to_owned()),
        (Line, "Frame generation shaders ported from the AMD FidelityFX SDK, MIT License. AMD and FidelityFX are AMD's trademarks.".to_owned()),
        (Line, "wgpu and naga by the gfx-rs developers, MIT or Apache-2.0.".to_owned()),
        (Heading, "Open source".to_owned()),
        (Line, "Horizon is built from hundreds of Rust crates. Their licenses and notices are in Files › On My iPhone › Horizon › Credits, with these credits.".to_owned()),
    ]);
    out
}

// ---- widgets ----

/// `r` with `by` more room on every side (a small control's tap target).
fn grow(r: [f32; 4], by: f32) -> [f32; 4] {
    [r[0] - by, r[1] - by, r[2] + 2.0 * by, r[3] + 2.0 * by]
}

fn inside(r: [f32; 4], (x, y): (f32, f32)) -> bool {
    x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
}

fn button(ui: &mut Ui, r: [f32; 4], label: &str, accent: bool, pressed: bool) {
    let plate = match (accent, pressed) {
        (true, false) => color::ACCENT(),
        (true, true) => color::with_alpha(color::ACCENT(), 0.8),
        (false, false) => color::RAISED(),
        (false, true) => color::HOVER(),
    };
    ui.rounded(r[0], r[1], r[2], r[3], r[3] / 2.0, plate);
    let lw = ui.measure(Face::Medium, 14.0, label);
    let ink = if accent { color::ON_ACCENT() } else { color::TEXT() };
    ui.text_line(Face::Medium, 14.0, r[3], r[0] + (r[2] - lw) / 2.0, r[1], ink, label);
}

/// 12345 → "12,345".
fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A filled circle (GUI px).
fn disc(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, colour: u32) {
    if r <= 0.0 || colour >> 24 == 0 {
        return;
    }
    const STEPS: usize = 64;
    let at = |i: usize| {
        let a = std::f32::consts::TAU * i as f32 / STEPS as f32;
        [cx + r * a.cos(), cy + r * a.sin()]
    };
    for i in 0..STEPS {
        let (p, q) = (at(i), at(i + 1));
        ui.batch.fill_shaded(ui.atlas, [[cx, cy], [cx, cy], p, q], [colour; 4]);
    }
}

fn small_button(ui: &mut Ui, r: [f32; 4], label: &str, pressed: bool) {
    ui.rounded(r[0], r[1], r[2], r[3], r[3] / 2.0, if pressed { color::HOVER() } else { color::RAISED() });
    let lw = ui.measure(Face::Medium, 13.0, label);
    ui.text_line(Face::Medium, 13.0, r[3], r[0] + (r[2] - lw) / 2.0, r[1], color::TEXT(), label);
}

fn switch(ui: &mut Ui, r: [f32; 4], on: bool) {
    ui.rounded(r[0], r[1], r[2], r[3], r[3] / 2.0, if on { color::ACCENT() } else { color::HOVER() });
    let k = r[3] - 6.0;
    let kx = if on { r[0] + r[2] - 3.0 - k } else { r[0] + 3.0 };
    ui.rounded(kx, r[1] + 3.0, k, k, k / 2.0, if on { color::ON_ACCENT() } else { color::TEXT() });
}

/// A right-pointing triangle `size` tall, its left side at `x`.
fn tri(ui: &mut Ui, x: f32, cy: f32, size: f32, colour: u32) {
    // Stacked strips make the triangle (Ui draws rectangles).
    let steps = (size * 2.0) as i32;
    for i in 0..steps {
        let f = i as f32 / steps as f32;
        let y = cy - size / 2.0 + f * size;
        let half = 1.0 - (f - 0.5).abs() * 2.0;
        ui.rounded(x, y, size * 0.9 * half, size / steps as f32 + 0.5, 0.0, colour);
    }
}

/// Three dots pulsing in turn.
fn spinner(ui: &mut Ui, cx: f32, cy: f32, t: f32) {
    for i in 0..3 {
        let phase = (t * 3.0 - i as f32 * 0.35).sin() * 0.5 + 0.5;
        let r = 4.0 + 3.0 * phase;
        let x = cx + (i as f32 - 1.0) * 18.0;
        ui.rounded(x - r, cy - r, r * 2.0, r * 2.0, r, color::with_alpha(color::ACCENT(), 0.4 + 0.6 * phase));
    }
}

fn empty(ui: &mut Ui, area: [f32; 4], title: &str, body: &str) {
    let cx = area[0] + area[2] / 2.0;
    ui.text_centered(Face::SemiBold, 18.0, cx, area[1] + 50.0, color::TEXT(), title);
    let lines = wrap(ui, Face::Regular, 13.0, body, (area[2] - 40.0).min(520.0));
    for (i, l) in lines.iter().enumerate() {
        ui.text_centered(Face::Regular, 13.0, cx, area[1] + 84.0 + i as f32 * 20.0, color::MUTED(), l);
    }
}

/// `text` cut to `max` dp with an ellipsis.
fn ellipsize(ui: &Ui, face: Face, size: f32, text: &str, max: f32) -> String {
    if ui.measure(face, size, text) <= max {
        return text.to_owned();
    }
    let mut out: String = text.to_owned();
    while !out.is_empty() && ui.measure(face, size, &format!("{out}…")) > max {
        out.pop();
    }
    format!("{}…", out.trim_end())
}

fn wrap(ui: &Ui, face: Face, size: f32, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && ui.measure(face, size, &candidate) > width {
            lines.push(std::mem::take(&mut line));
            line = word.to_owned();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The next performance preset for the instance in `dir`: saved in its `horizon-phone.txt`,
/// to be written into its settings when the game next starts (Custom leaves them).
fn next_preset(dir: &Path) -> crate::phone::PhonePreset {
    use crate::phone::{Phone, PhonePreset};
    let mut phone = Phone::load(dir);
    let all = PhonePreset::ALL;
    let i = all.iter().position(|p| *p == phone.preset).unwrap_or(0);
    phone.preset = all[(i + 1) % all.len()];
    phone.apply_at_start = phone.preset != PhonePreset::Custom;
    if let Err(e) = fs::write(dir.join(crate::phone::FILE), phone.serialize()) {
        log::warn!("couldn't save the performance preset: {e}");
    }
    phone.preset
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("horizon-launcher-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_performance_button_cycles_presets_for_the_next_start() {
        use crate::phone::{Phone, PhonePreset};
        let dir = temp("preset");
        assert_eq!(next_preset(&dir), PhonePreset::Battery);
        let phone = Phone::load(&dir);
        assert!(phone.apply_at_start && phone.preset == PhonePreset::Battery);
        for want in [PhonePreset::Balanced, PhonePreset::Smooth, PhonePreset::Max] {
            assert_eq!(next_preset(&dir), want);
        }
        assert_eq!(next_preset(&dir), PhonePreset::Custom);
        assert!(!Phone::load(&dir).apply_at_start, "Custom keeps the settings");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn instances_share_worlds_and_keep_their_own_settings() {
        let root = temp("instances");
        fs::write(root.join("options.txt"), "fov:0.5\n").unwrap();
        fs::create_dir_all(root.join("saves/World")).unwrap();
        let home = Home::new(&root);
        assert_eq!(home.instances().len(), 1);
        assert!(home.instances()[0].is_default());
        let a = home.create("Modded Fun!").unwrap();
        assert_eq!(a.id, "modded-fun");
        let b = home.create("Modded Fun!").unwrap();
        assert_eq!(b.id, "modded-fun-2");
        // Settings copied, worlds shared through the link.
        assert_eq!(fs::read_to_string(a.dir.join("options.txt")).unwrap(), "fov:0.5\n");
        assert!(a.dir.join("saves/World").is_dir());
        fs::create_dir_all(a.dir.join("saves/New")).unwrap();
        assert!(root.join("saves/New").is_dir());
        let names: Vec<String> = home.instances().iter().map(|i| i.name.clone()).collect();
        assert_eq!(names, ["Horizon", "Modded Fun!", "Modded Fun!"]);
        home.rename(&a, "Creative").unwrap();
        assert!(home.instances().iter().any(|i| i.name == "Creative"));
        // Deleting keeps the shared worlds.
        home.select(&a.id);
        home.delete(&a).unwrap();
        assert!(root.join("saves/World").is_dir() && root.join("saves/New").is_dir());
        assert_eq!(home.selected(), DEFAULT);
        assert!(home.delete(&home.instances()[0]).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn library_mods_turn_on_per_instance() {
        let root = temp("mods");
        let home = Home::new(&root);
        let lib = root.join(LIBRARY).join("cool_mod");
        fs::create_dir_all(&lib).unwrap();
        fs::write(
            lib.join("horizon-mod.toml"),
            "id = \"cool_mod\"\nname = \"Cool\"\nversion = \"1.0.0\"\napi = \"0.2\"\nside = \"both\"\ncapabilities = [\"registries\"]\n",
        )
        .unwrap();
        let library = home.library();
        assert_eq!(library.len(), 1, "{library:?}");
        let inst = home.create("Test").unwrap();
        home.set_mod(&inst, &library[0], true).unwrap();
        assert!(home.enabled(&inst).contains("cool_mod"));
        assert!(inst.dir.join("horizon-mods/cool_mod/horizon-mod.toml").is_file());
        // The default instance doesn't have it.
        assert!(!home.enabled(&home.instances()[0]).contains("cool_mod"));
        home.set_mod(&inst, &library[0], false).unwrap();
        assert!(!home.enabled(&inst).contains("cool_mod"));
        assert!(!inst.dir.join("horizon-mods/cool_mod").exists());
        // Built-in natives switch per instance.
        assert!(home.native_on(&inst, "zoom"));
        home.set_native(&inst, "zoom", false);
        assert!(!home.native_on(&inst, "zoom"));
        assert!(home.native_on(&home.instances()[0], "zoom"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_long_press_while_typing_offers_paste_and_exit_quits() {
        crate::ui_sounds::mute();
        let root = temp("paste");
        let mut launcher = Launcher::new(&root);
        // Not typing: a long press is no Paste.
        launcher.pointer_down((500.0, 500.0));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(launcher.pointer_up((500.0, 500.0)), None);
        assert!(launcher.paste_bubble.is_none());
        launcher.modal = Some(Modal::Name { rename: None, text: String::new() });
        launcher.pointer_down((500.0, 500.0));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(launcher.pointer_up((500.0, 500.0)), None);
        let r = launcher.paste_bubble.expect("Paste shows");
        let at = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        launcher.pointer_down(at);
        assert_eq!(launcher.pointer_up(at), Some(Action::Paste));
        assert!(launcher.paste_bubble.is_none());
        launcher.type_text("pasted");
        assert!(matches!(&launcher.modal, Some(Modal::Name { text, .. }) if text == "pasted"));
        launcher.modal = None;
        assert_eq!(launcher.tap(Hit::Exit), Some(Action::Quit));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_launcher_draws_every_tab_and_taps_switch_them() {
        crate::ui_sounds::mute();
        crate::ui_theme::reset_atlas();
        let root = temp("draw");
        let atlas = crate::hud::HudAtlas::boot();
        let mut launcher = Launcher::new(&root);
        for tab in [Tab::Setup, Tab::Mods, Tab::Browse, Tab::Native] {
            launcher.tab = tab;
            let mut batch = crate::hud::HudBatch::new([2532, 1170]);
            let mut ui = Ui::new(&atlas, &mut batch, (0.0, 0.0));
            launcher.draw(&mut ui);
            ui.finish();
            assert!(!batch.vertices.is_empty());
        }
        // A tap on New instance opens the name field; typing and Enter makes it.
        let r = launcher.hits.iter().find(|(_, h)| *h == Hit::NewInstance).unwrap().0;
        let at = (r[0] + 5.0, r[1] + 5.0);
        launcher.pointer_down(at);
        assert_eq!(launcher.pointer_up(at), None);
        assert!(launcher.wants_keyboard());
        launcher.type_text("Survival");
        launcher.enter();
        assert_eq!(launcher.current().name, "Survival");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_built_in_mods_search_takes_the_keyboard_and_every_release_mod_has_a_section() {
        crate::ui_sounds::mute();
        crate::ui_theme::reset_atlas();
        let root = temp("search");
        let atlas = crate::hud::HudAtlas::boot();
        let mut launcher = Launcher::new(&root);
        launcher.tab = Tab::Native;
        let mut batch = crate::hud::HudBatch::new([2532, 1170]);
        let mut ui = Ui::new(&atlas, &mut batch, (0.0, 0.0));
        launcher.draw(&mut ui);
        ui.finish();
        let r = launcher.hits.iter().find(|(_, h)| *h == Hit::Search).unwrap().0;
        let at = (r[0] + 5.0, r[1] + 5.0);
        launcher.pointer_down(at);
        launcher.pointer_up(at);
        assert!(launcher.wants_keyboard());
        launcher.type_text("zoomx");
        launcher.backspace();
        assert_eq!(launcher.search, "zoom");
        launcher.enter();
        assert!(!launcher.wants_keyboard());
        let release: serde_json::Value =
            serde_json::from_str(include_str!("../../../ios/release-mods.json")).unwrap();
        for m in release.as_array().unwrap() {
            let id = m["id"].as_str().unwrap();
            assert_ne!(native_category(id), "Other", "{id} needs a section in native_category");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_mods_row_opens_its_whole_description() {
        crate::ui_sounds::mute();
        crate::ui_theme::reset_atlas();
        let root = temp("details");
        let atlas = crate::hud::HudAtlas::boot();
        let mut launcher = Launcher::new(&root);
        launcher.tab = Tab::Mods;
        let draw = |launcher: &mut Launcher| {
            let mut batch = crate::hud::HudBatch::new([2532, 1170]);
            let mut ui = Ui::new(&atlas, &mut batch, (0.0, 0.0));
            launcher.draw(&mut ui);
            ui.finish();
        };
        draw(&mut launcher);
        let id = crate::loading_screen::TRANSITIONS_ID.to_owned();
        let r = launcher.hits.iter().find(|(_, h)| *h == Hit::Details(id.clone())).unwrap().0;
        let at = (r[0] + 30.0, r[1] + r[3] - 6.0);
        launcher.pointer_down(at);
        launcher.pointer_up(at);
        match &launcher.modal {
            Some(Modal::Details { body, badge, .. }) => {
                assert_eq!(badge, "BUILT IN");
                assert!(body.contains("splits along the horizon"));
            }
            other => panic!("no details: {other:?}"),
        }
        draw(&mut launcher);
        // Its switch still switches, without opening the page.
        launcher.modal = None;
        draw(&mut launcher);
        let sw = launcher.hits.iter().rev().find(|(_, h)| matches!(h, Hit::ToggleNative(..))).unwrap().0;
        let at = (sw[0] + sw[2] / 2.0, sw[1] + sw[3] / 2.0);
        launcher.pointer_down(at);
        launcher.pointer_up(at);
        assert!(launcher.modal.is_none());
        assert!(!launcher.home.native_on(&launcher.current().clone(), &id));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn markdown_reads_as_plain_text() {
        let md = "# Zoom\n\nPress **C** to [zoom](https://x.y).\n\n\n- one\n* two\n```\ncode\n```\n![img](a.png)";
        assert_eq!(plain_markdown(md), "Zoom\n\nPress C to zoom.\n\n• one\n• two\ncode");
    }

    /// Downloads from the real registry: `cargo test -- --ignored registry_install`.
    #[test]
    #[ignore]
    fn registry_install_checks_and_turns_the_mod_on() {
        let root = temp("registry");
        let home = Home::new(&root);
        let index = load_index(&home).unwrap();
        let content: Vec<&Project> = index.projects.iter().filter(|p| p.kind == Kind::Mod).collect();
        assert!(!content.is_empty());
        let project = content[0];
        let version = pick(&index, project).expect("a 26.3 version");
        let path = install(&home, &index, project, version).unwrap();
        assert!(path.starts_with(root.join(LIBRARY)));
        let lib = home.library();
        assert!(lib.iter().any(|m| m.id == project.id), "{lib:?}");
        let inst = home.create("Mods").unwrap();
        let m = lib.iter().find(|m| m.id == project.id).unwrap();
        home.set_mod(&inst, m, true).unwrap();
        assert!(home.enabled(&inst).contains(&project.id));
        // A native mod queues.
        let native = index.projects.iter().find(|p| p.kind == Kind::NativeMod).unwrap();
        home.queue_native(native, pick(&index, native).unwrap()).unwrap();
        assert_eq!(home.native_queue()[0].id, native.id);
        // A resource pack lands in the shared folder.
        if let Some(pack) = index.projects.iter().find(|p| p.kind == Kind::ResourcePack)
            && let Some(v) = pick(&index, pack)
        {
            let path = install(&home, &index, pack, v).unwrap();
            assert!(inst.dir.join("resourcepacks").join(path.file_name().unwrap()).is_file());
        }
        let _ = fs::remove_dir_all(&root);
    }
}
