// Custom lightmaps: the 16x16 light texture read from a pack's palette instead of vanilla's
// formula. OptiFine's palettes (`optifine/lightmap/world-1|0|1.png`, `world0_rain`,
// `world0_thunder`): 32 rows (sky light 0-15, then torch light 0-15) or 64 (then the same for
// night vision), any width; the sky row's column follows the time of day (night on the left,
// day on the right, the last column for lightning flashes), the torch row's follows the torch
// flicker, and a level's colour is the two added. Polytone's texture lightmaps
// (`polytone/lightmaps/<dimension>.png`, `_rain`/`_thunder` beside it, a `.json` with `targets`,
// `sky_getter` and `lightning_strike_columns`) use the same rows (16 to 64 of them).
//
// Also Polytone's dimension modifiers (`polytone/dimension_modifiers/`): their constant-valued
// layers applied to the sky state of their dimension, the `rain`/`thunder` groups as far as it
// rains or thunders. Expressions and colormap arguments are left out.
//
// Written from OptiFine's documentation (custom_lightmaps.txt) and the Polytone wiki; no mod
// source read.

use std::path::Path;
use std::sync::Mutex;

use glam::Vec3;
use serde_json::Value;

use crate::environment::Sky;

struct Palette {
    width: usize,
    rows: usize,
    rgb: Vec<Vec3>,
}

impl Palette {
    fn load(path: &Path) -> Option<Self> {
        let (w, h, rgba) = crate::hud::decode(path).ok()?;
        let (width, rows) = (w as usize, h as usize);
        if width == 0 || !matches!(rows, 16 | 32 | 48 | 64) {
            log::warn!("lightmap {} is {w}x{h}: it needs 16 to 64 rows", path.display());
            return None;
        }
        let rgb = rgba
            .chunks_exact(4)
            .map(|p| Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 255.0)
            .collect();
        Some(Self { width, rows, rgb })
    }
    /// Row `row` at `x` (0..1 across the columns), between the two nearest columns.
    fn at(&self, row: usize, x: f32) -> Option<Vec3> {
        if row >= self.rows {
            return None;
        }
        let x = x.clamp(0.0, 1.0) * (self.width - 1) as f32;
        let (left, t) = (x.floor() as usize, x.fract());
        let right = (left + 1).min(self.width - 1);
        let line = &self.rgb[row * self.width..(row + 1) * self.width];
        Some(line[left].lerp(line[right], t))
    }
}

#[derive(Clone, Copy)]
enum Getter {
    Default,
    Smooth,
    Linear,
    Default2,
    Smooth2,
    Linear2,
}

struct Lightmap {
    main: Palette,
    rain: Option<Palette>,
    thunder: Option<Palette>,
    sky: Getter,
    lightning: bool,
}

#[derive(Clone, Copy)]
enum Op {
    Override,
    Add,
    Subtract,
    Multiply,
    Minimum,
    Maximum,
    AlphaBlend,
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Always,
    Rain,
    Thunder,
}

#[derive(Clone)]
struct Change {
    group: Group,
    attribute: String,
    op: Op,
    value: [f32; 4],
}

#[derive(Clone, Copy, Default)]
struct Frame {
    world: i32,
    rain: f32,
    thunder: f32,
    lightning: bool,
    day_time: i64,
}

#[derive(Default)]
struct State {
    /// By world: the Nether, the overworld, the End.
    lightmaps: [Option<Lightmap>; 3],
    changes: [Vec<Change>; 3],
    frame: Frame,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

const WORLDS: [&str; 3] = ["minecraft:the_nether", "minecraft:overworld", "minecraft:the_end"];

fn index(world: i32) -> usize {
    (world.clamp(-1, 1) + 1) as usize
}

/// Every file under `dir` ending in `ending`, as paths relative to it (`/`-separated).
fn files(dir: &Path, ending: &str) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, ending: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, &format!("{prefix}{name}/"), ending, out);
            } else if name.ends_with(ending) {
                out.push(format!("{prefix}{name}"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, "", ending, &mut out);
    out.sort();
    out
}

fn namespaces(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(root.join("assets"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// A `targets` field's ids (a string or a list of them; tags and patterns are left out), else
/// the file's own id.
fn targets(json: Option<&Value>, own: &str) -> Vec<String> {
    let field = json.and_then(|j| j.get("targets"));
    let list: Vec<String> = match field {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    };
    let list: Vec<String> = list
        .into_iter()
        .filter(|t| !t.starts_with('#'))
        .map(|t| if t.contains(':') { t } else { format!("minecraft:{t}") })
        .collect();
    if list.is_empty() { vec![own.to_owned()] } else { list }
}

fn getter(json: Option<&Value>) -> Getter {
    match json.and_then(|j| j["sky_getter"].as_str()) {
        Some("smooth") => Getter::Smooth,
        Some("linear") => Getter::Linear,
        Some("default_2") => Getter::Default2,
        Some("smooth_2") => Getter::Smooth2,
        Some("linear_2") => Getter::Linear2,
        _ => Getter::Default,
    }
}

fn color(text: &str) -> Option<[f32; 4]> {
    let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if !matches!(hex.len(), 6 | 8) {
        return None;
    }
    let packed = u32::from_str_radix(hex, 16).ok()?;
    let argb = if hex.len() == 6 { 0xFF00_0000 | packed } else { packed };
    let c = |shift: u32| ((argb >> shift) & 0xFF) as f32 / 255.0;
    Some([c(16), c(8), c(0), c(24)])
}

fn change(group: Group, attribute: &str, layer: &Value) -> Option<Change> {
    let (op, argument) = match layer.as_object().filter(|o| o.contains_key("modifier")) {
        Some(o) => {
            let op = match o["modifier"].as_str()?.to_ascii_lowercase().as_str() {
                "override" => Op::Override,
                "add" => Op::Add,
                "subtract" => Op::Subtract,
                "multiply" => Op::Multiply,
                "minimum" => Op::Minimum,
                "maximum" => Op::Maximum,
                "alpha_blend" => Op::AlphaBlend,
                _ => return None,
            };
            (op, o.get("argument")?)
        }
        None => (Op::Override, layer),
    };
    let value = match argument {
        Value::Number(n) => [n.as_f64()? as f32; 4],
        Value::String(s) => color(s)?,
        _ => return None,
    };
    let attribute = if attribute.contains(':') {
        attribute.to_owned()
    } else {
        format!("minecraft:{attribute}")
    };
    Some(Change { group, attribute, op, value })
}

fn modifier_changes(json: &Value) -> Vec<Change> {
    let Some(groups) = json.get("attributes_modifiers").and_then(Value::as_object) else {
        return Vec::new();
    };
    let named = ["base", "post_process", "rain", "thunder"];
    let mut out = Vec::new();
    let mut add = |group: Group, map: &serde_json::Map<String, Value>| {
        for (attribute, layer) in map {
            out.extend(change(group, attribute, layer));
        }
    };
    if !groups.keys().any(|k| named.contains(&k.as_str())) {
        add(Group::Always, groups);
        return out;
    }
    for (key, map) in groups {
        let group = match key.as_str() {
            "rain" => Group::Rain,
            "thunder" => Group::Thunder,
            _ => Group::Always,
        };
        if let Some(map) = map.as_object() {
            add(group, map);
        }
    }
    out
}

/// Read the pack's palettes and modifiers from the resource root `root`.
pub fn load(root: &Path) {
    let mut state = State::default();
    // Polytone's first, then OptiFine's over them; a `minecraft:default` one fills the rest.
    let mut default = None;
    for ns in namespaces(root) {
        let dir = root.join(format!("assets/{ns}/polytone/lightmaps"));
        for file in files(&dir, ".png") {
            let stem = file.trim_end_matches(".png");
            if stem.ends_with("_rain") || stem.ends_with("_thunder") {
                continue;
            }
            if Palette::load(&dir.join(&file)).is_none() {
                continue;
            }
            let json = read_json(&dir.join(format!("{stem}.json")));
            let make = |main: Palette| Lightmap {
                main,
                rain: Palette::load(&dir.join(format!("{stem}_rain.png"))),
                thunder: Palette::load(&dir.join(format!("{stem}_thunder.png"))),
                sky: getter(json.as_ref()),
                lightning: json
                    .as_ref()
                    .and_then(|j| j["lightning_strike_columns"].as_bool())
                    .unwrap_or(true),
            };
            for target in targets(json.as_ref(), &format!("{ns}:{stem}")) {
                if target == "minecraft:default" {
                    default = Some(dir.join(&file));
                } else if let Some(i) = WORLDS.iter().position(|w| *w == target)
                    && let Some(main) = Palette::load(&dir.join(&file))
                {
                    state.lightmaps[i] = Some(make(main));
                }
            }
        }
    }
    let optifine = root.join("assets/minecraft/optifine/lightmap");
    for world in -1..=1 {
        if let Some(main) = Palette::load(&optifine.join(format!("world{world}.png"))) {
            let weather = |kind: &str| {
                (world == 0)
                    .then(|| Palette::load(&optifine.join(format!("world0_{kind}.png"))))
                    .flatten()
            };
            state.lightmaps[index(world)] = Some(Lightmap {
                main,
                rain: weather("rain"),
                thunder: weather("thunder"),
                sky: Getter::Default,
                lightning: true,
            });
        }
    }
    if let Some(path) = default {
        for slot in &mut state.lightmaps {
            if slot.is_none()
                && let Some(main) = Palette::load(&path)
            {
                *slot = Some(Lightmap {
                    main,
                    rain: None,
                    thunder: None,
                    sky: Getter::Default,
                    lightning: true,
                });
            }
        }
    }
    // Dimension modifiers, by priority (higher last, so it wins).
    let mut modifiers: Vec<(i64, Vec<String>, Vec<Change>)> = Vec::new();
    for ns in namespaces(root) {
        let dir = root.join(format!("assets/{ns}/polytone/dimension_modifiers"));
        for file in files(&dir, ".json") {
            let Some(json) = read_json(&dir.join(&file)) else {
                continue;
            };
            if json["polytone_ignore"].as_bool() == Some(true) {
                continue;
            }
            let own = format!("{ns}:{}", file.trim_end_matches(".json"));
            let changes = modifier_changes(&json);
            if !changes.is_empty() {
                let priority = json["priority"].as_i64().unwrap_or(0);
                modifiers.push((priority, targets(Some(&json), &own), changes));
            }
        }
    }
    modifiers.sort_by_key(|m| m.0);
    for (_, targets, changes) in modifiers {
        for (i, world) in WORLDS.iter().enumerate() {
            if targets.iter().any(|t| t == world) {
                state.changes[i].extend(changes.iter().cloned());
            }
        }
    }
    let palettes = state.lightmaps.iter().flatten().count();
    let changes: usize = state.changes.iter().map(Vec::len).sum();
    if palettes + changes > 0 {
        log::info!("Custom lightmaps: {palettes} palettes, {changes} dimension attribute changes");
    }
    let mut slot = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.frame = slot.as_ref().map(|s| s.frame).unwrap_or_default();
    *slot = Some(state);
}

/// The frame about to be drawn: its world (-1 the Nether, 0 the overworld, 1 the End), weather
/// levels, whether lightning flashes, and the time of day in ticks.
pub fn frame(world: i32, rain: f32, thunder: f32, lightning: bool, day_time: i64) {
    let mut slot = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(state) = slot.as_mut() {
        state.frame = Frame { world, rain, thunder, lightning, day_time };
    }
}

/// Whether the pack has dimension modifiers at all.
pub fn has_modifiers() -> bool {
    let slot = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    slot.as_ref().is_some_and(|s| s.changes.iter().any(|c| !c.is_empty()))
}

/// The light texture from the current world's palette, `None` without one. The effects
/// (darkness, a boss's darkening, night vision without its own rows) and the brightness
/// setting apply as in vanilla's.
pub fn pixels(
    sky: &Sky,
    darkness: f32,
    gamma: f32,
    night_vision: f32,
    flicker: f32,
    boss_darken: f32,
) -> Option<[u8; 16 * 16 * 4]> {
    let slot = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let state = slot.as_ref()?;
    let f = state.frame;
    let lightmap = state.lightmaps[index(f.world)].as_ref()?;
    // The sky column: vanilla's day/night curve (sky light factor, 0.24 at night to 1 by day),
    // or a Polytone getter of the time of day (0 at midnight, 0.5 at noon).
    let vanilla = ((sky.sky_light_factor - 0.24) / 0.76).clamp(0.0, 1.0);
    let midnight = (f.day_time - 18_000).rem_euclid(24_000) as f32 / 24_000.0;
    let smooth = 0.5 - 0.5 * (std::f32::consts::TAU * midnight).cos();
    let linear = 1.0 - (1.0 - 2.0 * midnight).abs();
    let two_way = |v: f32| if midnight < 0.5 { 0.5 * v } else { 1.0 - 0.5 * v };
    let x = match lightmap.sky {
        Getter::Default => vanilla,
        Getter::Smooth => smooth,
        Getter::Linear => linear,
        Getter::Default2 => two_way(vanilla),
        Getter::Smooth2 => two_way(smooth),
        Getter::Linear2 => midnight,
    };
    let sky_x = |p: &Palette| {
        if !lightmap.lightning || p.width < 2 {
            x
        } else if f.lightning {
            1.0
        } else {
            // Short of the last column, the lightning's.
            x * (p.width - 2) as f32 / (p.width - 1) as f32
        }
    };
    let torch_x = (0.5 + flicker * 2.5).clamp(0.0, 1.0);
    let palettes = [
        (Some(&lightmap.main), 1.0),
        (lightmap.rain.as_ref(), f.rain),
        (lightmap.thunder.as_ref(), f.thunder),
    ];
    // A row's colour: the palettes' blended by the weather.
    let row = |r: usize, torch: bool| -> Option<Vec3> {
        let mut out: Option<Vec3> = None;
        for (palette, weight) in palettes {
            let Some(p) = palette else { continue };
            let x = if torch { torch_x } else { sky_x(p) };
            let Some(c) = p.at(r, x) else { continue };
            out = Some(match out {
                None => c,
                Some(o) => o.lerp(c, weight.clamp(0.0, 1.0)),
            });
        }
        out
    };
    let brightness = |level: f32| level / (4.0 - 3.0 * level);
    let mut pixels = [0u8; 16 * 16 * 4];
    for s in 0..16 {
        for b in 0..16 {
            let vanilla_torch = || {
                let level = b as f32 / 15.0;
                let parabolic = (2.0 * level - 1.0).powi(2);
                Vec3::from(sky.block_light_tint).lerp(Vec3::ONE, 0.9 * parabolic)
                    * brightness(level)
                    * (1.4 + flicker)
            };
            let sun = row(s, false).unwrap_or(Vec3::ZERO);
            let torch = row(16 + b, true).unwrap_or_else(vanilla_torch);
            let mut color = (sun + torch).min(Vec3::ONE);
            if night_vision > 0.0 {
                let own = row(32 + s, false).map(|sun| sun + row(48 + b, true).unwrap_or(torch));
                let seen = own.unwrap_or_else(|| {
                    let max = color.max_element().max(1e-6);
                    color / max
                });
                color = color.lerp(seen.min(Vec3::ONE), night_vision.clamp(0.0, 1.0));
            }
            color = color.lerp(color * Vec3::new(0.7, 0.6, 0.6), boss_darken);
            color -= Vec3::splat(darkness);
            color = color.clamp(Vec3::ZERO, Vec3::ONE);
            let max = color.max_element().max(1e-6);
            let scaled = 1.0 - (1.0 - max).powi(4);
            color = color.lerp(color * (scaled / max), gamma);
            let i = (s * 16 + b) * 4;
            pixels[i] = (color.x * 255.0) as u8;
            pixels[i + 1] = (color.y * 255.0) as u8;
            pixels[i + 2] = (color.z * 255.0) as u8;
            pixels[i + 3] = 255;
        }
    }
    Some(pixels)
}

fn apply(op: Op, old: [f32; 4], arg: [f32; 4], n: usize) -> [f32; 4] {
    let mut out = old;
    for i in 0..n {
        out[i] = match op {
            Op::Override => arg[i],
            Op::Add => old[i] + arg[i],
            Op::Subtract => old[i] - arg[i],
            Op::Multiply => old[i] * arg[i],
            Op::Minimum => old[i].min(arg[i]),
            Op::Maximum => old[i].max(arg[i]),
            Op::AlphaBlend => old[i] + (arg[i] - old[i]) * arg[3],
        };
    }
    out
}

/// The current world's dimension modifiers on a sky state.
pub fn modify(sky: &mut Sky) {
    let slot = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(state) = slot.as_ref() else {
        return;
    };
    let f = state.frame;
    for c in &state.changes[index(f.world)] {
        let weight = match c.group {
            Group::Always => 1.0,
            Group::Rain => f.rain,
            Group::Thunder => f.thunder,
        };
        if weight <= 0.0 {
            continue;
        }
        let blend = |old: [f32; 4], n: usize| {
            let new = apply(c.op, old, c.value, n);
            std::array::from_fn(|i| old[i] + (new[i] - old[i]) * weight)
        };
        let rgb = |v: &mut [f32; 3]| {
            let out: [f32; 4] = blend([v[0], v[1], v[2], 1.0], 3);
            *v = [out[0], out[1], out[2]];
        };
        let one = |v: &mut f32| *v = blend([*v; 4], 1)[0];
        match c.attribute.as_str() {
            "minecraft:visual/sky_color" => rgb(&mut sky.sky_color),
            "minecraft:visual/fog_color" => rgb(&mut sky.fog_color),
            "minecraft:visual/sky_light_color" => rgb(&mut sky.sky_light_color),
            "minecraft:visual/block_light_tint" => rgb(&mut sky.block_light_tint),
            "minecraft:visual/ambient_light_color" => rgb(&mut sky.ambient_light_color),
            "minecraft:visual/cloud_color" => sky.cloud_color = blend(sky.cloud_color, 4),
            "minecraft:visual/sky_light_factor" => one(&mut sky.sky_light_factor),
            "minecraft:visual/star_brightness" => one(&mut sky.star_brightness),
            "minecraft:visual/fog_start_distance" => one(&mut sky.fog_start),
            "minecraft:visual/fog_end_distance" => one(&mut sky.fog_end),
            "minecraft:visual/cloud_fog_end_distance" => one(&mut sky.cloud_fog_end),
            "minecraft:visual/cloud_height" => one(&mut sky.cloud_height),
            "minecraft:gameplay/sky_light_level" => {
                let mut level = sky.sky_light_level * 15.0;
                one(&mut level);
                sky.sky_light_level = level / 15.0;
            }
            _ => {}
        }
    }
}
