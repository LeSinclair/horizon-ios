// OptiFine's Custom GUIs: container screens drawn with a pack's textures. The rules come from
// `optifine/gui/container/**/*.properties`; their textures are packed into the GUI atlas (named
// by their path under `assets/minecraft/textures`, so `../optifine/gui/...` for those beside
// the rules); while a container screen draws, the first rule that matches it swaps the vanilla
// textures' atlas entries for its own (and puts them back on the next frame).
//
// Written from OptiFine's public documentation (custom_guis.properties); no OptiFine code read.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use horizon_optifine::{Name, Properties, RangeList};

struct Rule {
    container: String,
    /// (vanilla atlas name, the pack's atlas name).
    textures: Vec<(String, String)>,
    name: Option<Name>,
    biomes: Option<Vec<String>>,
    heights: Option<RangeList>,
    large: Option<bool>,
    trapped: Option<bool>,
    christmas: Option<bool>,
    ender: Option<bool>,
    levels: Option<RangeList>,
    variants: Option<Vec<String>>,
    colors: Option<Vec<String>>,
    /// Conditions on mobs Horizon's screens can't tell yet (villager professions, horse
    /// variants, llama colours): such a rule never matches rather than show the wrong texture.
    unknown: bool,
}

/// What the open screen is.
pub struct Context<'a> {
    /// OptiFine's container name (`chest`, `furnace`, `inventory`...), empty for others.
    pub container: &'a str,
    /// The container's block, without `minecraft:`.
    pub block: &'a str,
    pub name: Option<String>,
    pub biome: Option<String>,
    pub y: Option<i32>,
    pub large: bool,
    pub levels: Option<i32>,
}

#[derive(Default)]
struct State {
    rules: Vec<Rule>,
    /// The pack's texture files (resource paths).
    files: Vec<String>,
    /// The atlas the swaps were made in, and what they replaced.
    revision: u64,
    saved: Vec<(String, Option<super::Rect>)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    rules: Vec::new(),
    files: Vec::new(),
    revision: 0,
    saved: Vec::new(),
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The vanilla texture a container's `texture=` replaces.
fn default_texture(container: &str) -> Option<&'static str> {
    Some(match container {
        "anvil" => "gui/container/anvil",
        "beacon" => "gui/container/beacon",
        "brewing_stand" => "gui/container/brewing_stand",
        "chest" | "barrel" => "gui/container/generic_54",
        "crafting" => "gui/container/crafting_table",
        "dispenser" => "gui/container/dispenser",
        "enchantment" => "gui/container/enchanting_table",
        "furnace" => "gui/container/furnace",
        "blast_furnace" => "gui/container/blast_furnace",
        "smoker" => "gui/container/smoker",
        "hopper" => "gui/container/hopper",
        "horse" => "gui/container/horse",
        "villager" => "gui/container/villager",
        "shulker_box" => "gui/container/shulker_box",
        "inventory" => "gui/container/inventory",
        "grindstone" => "gui/container/grindstone",
        "stonecutter" => "gui/container/stonecutter",
        "loom" => "gui/container/loom",
        "cartography_table" => "gui/container/cartography_table",
        "smithing" => "gui/container/smithing",
        "crafter" => "gui/container/crafter",
        _ => return None,
    })
}

/// The atlas name of a texture file in `assets/minecraft/`, `None` for other namespaces.
fn atlas_name(resource: &str) -> Option<String> {
    let rest = resource.strip_prefix("assets/minecraft/")?.strip_suffix(".png")?;
    Some(match rest.strip_prefix("textures/") {
        Some(inside) => inside.to_owned(),
        None => format!("../{rest}"),
    })
}

fn bool_of(props: &Properties, key: &str) -> Option<bool> {
    props.get(key).map(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn list(props: &Properties, key: &str) -> Option<Vec<String>> {
    props.get(key).map(|v| {
        v.split_whitespace()
            .map(|b| b.strip_prefix("minecraft:").unwrap_or(b).to_owned())
            .collect()
    })
}

fn parse(path: &str, props: &Properties) -> Option<Rule> {
    let container = props.get("container")?.trim().to_owned();
    let texture = |value: &str| {
        let value = value.trim();
        let value = if value.ends_with(".png") {
            value.to_owned()
        } else {
            format!("{value}.png")
        };
        atlas_name(&horizon_optifine::resolve(path, &value)?)
    };
    let mut textures = Vec::new();
    if let (Some(value), Some(vanilla)) = (props.get("texture"), default_texture(&container))
        && let Some(own) = texture(value)
    {
        textures.push((vanilla.to_owned(), own));
    }
    for (key, value) in props.with_prefix("texture.") {
        if let Some(own) = texture(value) {
            textures.push((format!("gui/{}", key.trim_end_matches(".png")), own));
        }
    }
    if textures.is_empty() {
        return None;
    }
    let unknown = props.get("professions").is_some()
        || (container != "dispenser" && props.get("variants").is_some())
        || (container != "shulker_box" && props.get("colors").is_some());
    Some(Rule {
        container,
        textures,
        name: props.get("name").and_then(Name::parse),
        biomes: list(props, "biomes"),
        heights: props.get("heights").and_then(RangeList::parse),
        large: bool_of(props, "large"),
        trapped: bool_of(props, "trapped"),
        christmas: bool_of(props, "christmas"),
        ender: bool_of(props, "ender"),
        levels: props.get("levels").and_then(RangeList::parse),
        variants: list(props, "variants"),
        colors: list(props, "colors"),
        unknown,
    })
}

/// Read the rules of the resource root `root`.
pub fn scan(root: &Path) {
    let mut rules = Vec::new();
    let mut files = Vec::new();
    for path in horizon_optifine::properties_files(root, "gui/container") {
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else {
            continue;
        };
        if let Some(rule) = parse(&path, &Properties::parse(&text)) {
            for (_, own) in &rule.textures {
                if let Some(rest) = own.strip_prefix("../") {
                    files.push(format!("assets/minecraft/{rest}.png"));
                }
            }
            rules.push(rule);
        }
    }
    files.sort();
    files.dedup();
    if !rules.is_empty() {
        log::info!("Custom GUIs: {} rules", rules.len());
    }
    let mut state = state();
    state.rules = rules;
    state.files = files;
}

/// The rules' textures outside `textures/`, for the walk of the GUI folder `dir` to pack: as
/// `textures/../<path>`, so the atlas names them `../<path>`.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    if !dir.ends_with("assets/minecraft/textures/gui") {
        return Vec::new();
    }
    let Some(textures) = dir.parent() else {
        return Vec::new();
    };
    let Some(root) = textures.parent().and_then(Path::parent).and_then(Path::parent) else {
        return Vec::new();
    };
    state()
        .files
        .iter()
        .filter(|f| root.join(f).is_file())
        .filter_map(|f| Some(textures.join("..").join(f.strip_prefix("assets/minecraft/")?)))
        .collect()
}

/// Whether today is 24 to 26 December (UTC), when vanilla's chests are Christmas presents.
fn christmas() -> bool {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    month == 12 && (24..=26).contains(&day)
}

impl Rule {
    fn matches(&self, c: &Context<'_>) -> bool {
        let wants = |want: Option<bool>, is: bool| want.is_none_or(|w| w == is);
        let in_list = |list: &Option<Vec<String>>, value: &str| {
            list.as_ref().is_none_or(|l| l.iter().any(|v| v == value))
        };
        let colour = c
            .block
            .strip_suffix("_shulker_box")
            .unwrap_or(if c.block == "shulker_box" { "" } else { c.block });
        !self.unknown
            && self.container == c.container
            && self
                .name
                .as_ref()
                .is_none_or(|n| c.name.as_deref().is_some_and(|name| n.matches(name)))
            && self.biomes.as_ref().is_none_or(|list| {
                c.biome.as_deref().is_some_and(|b| {
                    let b = b.strip_prefix("minecraft:").unwrap_or(b);
                    list.iter().any(|v| v == b)
                })
            })
            && self
                .heights
                .as_ref()
                .is_none_or(|h| c.y.is_some_and(|y| h.contains(y)))
            && wants(self.large, c.large)
            && wants(self.trapped, c.block == "trapped_chest")
            && wants(self.ender, c.block == "ender_chest")
            && wants(self.christmas, self.christmas.is_some() && christmas())
            && self
                .levels
                .as_ref()
                .is_none_or(|l| c.levels.is_some_and(|n| l.contains(n)))
            && (self.container != "dispenser" || in_list(&self.variants, c.block))
            && (self.container != "shulker_box" || in_list(&self.colors, colour))
    }
}

/// Before a container screen draws: put back last frame's swaps, then swap in the textures of
/// the first rule that matches `context`.
pub fn apply(atlas: &mut super::HudAtlas, context: &Context<'_>) {
    let mut state = state();
    if state.rules.is_empty() && state.saved.is_empty() {
        return;
    }
    let saved = std::mem::take(&mut state.saved);
    if state.revision == atlas.revision {
        for (key, old) in saved.into_iter().rev() {
            match old {
                Some(rect) => atlas.sprites.insert(key, rect),
                None => atlas.sprites.remove(&key),
            };
        }
    }
    state.revision = atlas.revision;
    let State { rules, saved, .. } = &mut *state;
    let Some(rule) = rules.iter().find(|r| r.matches(context)) else {
        return;
    };
    for (vanilla, own) in &rule.textures {
        let Some(mut rect) = atlas.sprites.get(own).copied() else {
            continue;
        };
        let old = atlas.sprites.get(vanilla).copied();
        // The screens lay the texture out in vanilla's pixels: an HD texture covers the same.
        if let Some(old) = old {
            rect.w = old.w;
            rect.h = old.h;
        }
        saved.push((vanilla.clone(), old));
        atlas.sprites.insert(vanilla.clone(), rect);
    }
}
