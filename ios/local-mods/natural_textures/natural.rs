// OptiFine's Natural Textures and Better Grass for the terrain mesher.
//
// Natural Textures (`optifine/natural.properties`, `<texture> = <code>`): a block face whose sprite
// is listed shows it turned and/or flipped, chosen by the block's position: `4` any quarter turn,
// `2` none or a half turn, `F` mirrored or not, `4F`/`2F` both, `0` never. Without the file,
// OptiFine's default list. Only whole faces (UVs over the whole sprite): a slab's half stays.
//
// Better Grass (`optifine/bettergrass.properties`): the side of a grass block (path, mycelium,
// podzol, nylium) whose neighbour down the slope (beside it, one lower) is the same block shows the
// top texture: grass's tinted overlay becomes the top and its dirt side goes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::{RenderAssets, TerrainVertex, TileLayer, UV_STEPS};

const DEFAULTS: &str = "grass_block_side = F\ngrass_block_side_overlay = F\ngrass_block_snow = F\n\
mycelium_side = F\nmycelium_top = 4F\ndirt_path_top = 4\ndirt_path_side = F\nsnow = 4F\n\
coarse_dirt = 4F\npodzol_top = 4F\npodzol_side = F\nfarmland = 2F\nfarmland_moist = 2F\n\
granite = 2F\ndiorite = 2F\nandesite = 2F\nsandstone_top = 4\nsandstone_bottom = 4F\n\
stone_slab_top = F\nend_stone = 4\ngravel = 2\nclay = 4F\noak_log = 2F\nspruce_log = 2F\n\
birch_log = F\njungle_log = 2F\nacacia_log = 2F\ndark_oak_log = 2F\noak_log_top = 4F\n\
spruce_log_top = 4F\nbirch_log_top = 4F\njungle_log_top = 4F\nacacia_log_top = 4F\n\
dark_oak_log_top = 4F\noak_leaves = 2F\nspruce_leaves = 2F\nbirch_leaves = 2F\njungle_leaves = 2\n\
dark_oak_leaves = 2F\nacacia_leaves = 2F\ngold_ore = 2F\niron_ore = 2F\ncoal_ore = 2F\n\
diamond_ore = 2F\nredstone_ore = 2F\nlapis_ore = 2F\nnetherrack = 4F\nnether_quartz_ore = 2\n\
soul_sand = 4F\nglowstone = 4\nredstone_lamp_on = 4F\nredstone_lamp = 4F\nprismarine = 4F\n\
obsidian = 4F\ncactus_side = 2F\n";

/// The pack's settings, by sprite name (`minecraft:block/x`).
#[derive(Default)]
struct Settings {
    /// Sprite -> (turns: 1, 2 or 4; mirrored too).
    natural: HashMap<String, (u8, bool)>,
    /// Side sprite -> what it becomes (`None`: dropped).
    sides: Vec<(String, Option<String>)>,
}

/// By sprite layer, for one load of the block sprites.
struct Tables {
    generation: u64,
    natural: HashMap<u32, (u8, bool)>,
    sides: HashMap<u32, Option<u32>>,
}

static SETTINGS: Mutex<Option<Arc<Settings>>> = Mutex::new(None);
static TABLES: Mutex<Option<Arc<Tables>>> = Mutex::new(None);

thread_local! {
    static LOCAL: RefCell<Option<Arc<Tables>>> = const { RefCell::new(None) };
    /// The face being meshed continues down its slope (Better Grass).
    static SLOPE: Cell<bool> = const { Cell::new(false) };
    /// The section being meshed: its first block.
    static ORIGIN: Cell<[i32; 3]> = const { Cell::new([0; 3]) };
}

fn sprite(name: &str) -> String {
    let name = name.trim().trim_end_matches(".png");
    let name = name.strip_prefix("textures/").unwrap_or(name);
    if name.contains(':') {
        name.replacen(":textures/", ":", 1)
    } else if name.contains('/') {
        format!("minecraft:{name}")
    } else {
        format!("minecraft:block/{name}")
    }
}

fn read(root: &Path, file: &str) -> Option<horizon_optifine::Properties> {
    ["optifine", "mcpatcher"].iter().find_map(|top| {
        let bytes = std::fs::read(root.join(format!("assets/minecraft/{top}/{file}"))).ok()?;
        let text = String::from_utf8(bytes)
            .unwrap_or_else(|e| e.into_bytes().iter().map(|&b| char::from(b)).collect());
        Some(horizon_optifine::Properties::parse(&text))
    })
}

/// Reads the pack at `root`'s files (the block sprites are loading from it).
pub fn load(root: &Path) {
    let mut settings = Settings::default();
    let natural = read(root, "natural.properties")
        .unwrap_or_else(|| horizon_optifine::Properties::parse(DEFAULTS));
    for (name, code) in &natural.entries {
        let code = code.trim().to_ascii_uppercase();
        let flip = code.contains('F');
        let turns = match code.trim_end_matches('F') {
            "4" => 4,
            "2" => 2,
            "" => 1,
            _ => continue,
        };
        if turns > 1 || flip {
            settings.natural.insert(sprite(name), (turns, flip));
        }
    }
    let grass = read(root, "bettergrass.properties").unwrap_or_default();
    let on = |key: &str| grass.get(key).map_or(true, |v| !v.trim().eq_ignore_ascii_case("false"));
    let tex = |key: &str, default: &str| sprite(grass.get(key).unwrap_or(default));
    if on("grass") {
        let side = tex("texture.grass_side", "block/grass_block_side");
        settings.sides.push((side, None));
        settings.sides.push((
            sprite("block/grass_block_side_overlay"),
            Some(tex("texture.grass", "block/grass_block_top")),
        ));
    }
    for (key, side, top) in [
        ("dirt_path", "texture.dirt_path_side", "block/dirt_path_top"),
        ("mycelium", "", "block/mycelium_top"),
        ("podzol", "", "block/podzol_top"),
        ("crimson_nylium", "", "block/crimson_nylium"),
        ("warped_nylium", "", "block/warped_nylium"),
    ] {
        if !on(key) {
            continue;
        }
        let side = match side {
            "" => sprite(&format!("block/{key}_side")),
            k => tex(k, "block/dirt_path_side"),
        };
        settings.sides.push((side, Some(tex(&format!("texture.{key}"), top))));
    }
    *SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(settings));
}

fn tables(render: &RenderAssets) -> Option<Arc<Tables>> {
    LOCAL.with(|local| {
        let mut local = local.borrow_mut();
        if let Some(t) = local.as_ref().filter(|t| t.generation == render.generation) {
            return Some(t.clone());
        }
        let mut shared = TABLES.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = match shared.as_ref().filter(|t| t.generation == render.generation) {
            Some(t) => t.clone(),
            None => {
                let settings = SETTINGS.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
                let layer = |name: &str| render.sprite_layers.get(name).copied();
                let t = Arc::new(Tables {
                    generation: render.generation,
                    natural: settings
                        .natural
                        .iter()
                        .filter_map(|(name, code)| Some((layer(name)?, *code)))
                        .collect(),
                    sides: settings
                        .sides
                        .iter()
                        .filter_map(|(side, top)| {
                            let top = match top {
                                Some(top) => Some(layer(top)?),
                                None => None,
                            };
                            Some((layer(side)?, top))
                        })
                        .collect(),
                });
                *shared = Some(t.clone());
                t
            }
        };
        *local = Some(fresh.clone());
        Some(fresh)
    })
}

/// Before a section is meshed: where it is, and the tables for its sprites.
pub fn section(render: &RenderAssets, origin: [i32; 3]) {
    ORIGIN.with(|o| o.set(origin));
    let _ = tables(render);
}

/// Before a face's smooth light: whether the block at `pos` (in the section) has the same block
/// beside it, one lower, on the side `facing` (down, up, north, south, west, east).
pub fn slope(blocks: &[u32], pos: [i32; 3], facing: usize) {
    let side = match facing {
        2 => Some([0, 0, -1]),
        3 => Some([0, 0, 1]),
        4 => Some([-1, 0, 0]),
        5 => Some([1, 0, 0]),
        _ => None,
    };
    let at = |p: [i32; 3]| blocks.get(super::pi(p[0], p[1], p[2])).copied();
    let slope = side.is_some_and(|[x, _, z]| {
        let own = at(pos);
        own.is_some_and(|b| b != 0) && own == at([pos[0] + x, pos[1] - 1, pos[2] + z])
    });
    SLOPE.with(|s| s.set(slope));
}

/// A quad of that face: `None` to draw it as it is (`v` maybe turned), `Some(None)` to drop it,
/// `Some(Some(tile))` to draw it with another sprite.
pub fn quad(tile: TileLayer, v: &mut [TerrainVertex; 4], by_sprite: bool) -> Option<Option<TileLayer>> {
    let TileLayer::Layer { layer, .. } = tile else { return None };
    if !by_sprite {
        return None;
    }
    let better = SLOPE.with(|s| s.replace(false));
    let tables = LOCAL.with(|l| l.borrow().clone())?;
    if better && let Some(top) = tables.sides.get(&u32::from(layer)) {
        return Some(top.map(|top| TileLayer::Layer {
            layer: top as u16,
            translucent: false,
            opaque: true,
        }));
    }
    let &(turns, flip) = tables.natural.get(&u32::from(layer))?;
    // Whole faces only.
    let full = UV_STEPS as u16;
    let span = |i: usize| {
        let (lo, hi) = v.iter().fold((u16::MAX, 0), |(lo, hi), x| (lo.min(x.uv[i]), hi.max(x.uv[i])));
        lo == 0 && hi == full
    };
    if !span(0) || !span(1) {
        return None;
    }
    // The seed: the face's centre in the world (a grass side's two quads share it).
    let origin = ORIGIN.with(Cell::get);
    let centre = |k: usize| {
        let sum: f32 = v.iter().map(|x| x.pos[k]).sum();
        (sum * 0.5).round() as i32 + origin[k] * 2
    };
    let seed = (centre(0) as u32).wrapping_mul(0x9E37_79B1)
        ^ (centre(1) as u32).wrapping_mul(0x85EB_CA77)
        ^ (centre(2) as u32).wrapping_mul(0xC2B2_AE3D);
    let seed = (seed ^ seed >> 15).wrapping_mul(0x2C1B_3C6D);
    let seed = seed ^ seed >> 13;
    let pick = seed % (u32::from(turns) * if flip { 2 } else { 1 });
    let (turn, mirror) = (pick % u32::from(turns), pick >= u32::from(turns));
    // A quarter turn per `turn` step of 4 (a half turn per step of 2).
    let quarters = if turns == 2 { turn * 2 } else { turn };
    for vertex in v.iter_mut() {
        let [mut u, mut w] = vertex.uv;
        if mirror {
            u = full - u;
        }
        for _ in 0..quarters {
            (u, w) = (full - w, u);
        }
        vertex.uv = [u, w];
    }
    None
}
