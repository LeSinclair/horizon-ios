// Animatica: OptiFine's custom animations. Each `optifine/anim/**/*.properties` (or
// `mcpatcher/anim`) names a texture (`to`), a rectangle of it (`x`, `y`, `w`, `h`) and a strip of
// frames (`from`: as wide as the rectangle, frames one below the other). It plays the strip's
// tiles in order for `duration` ticks each (1 by default), or the order `tile.N` gives with
// `duration.N`, blending from one to the next with `interpolate=true`. Several animations of one
// texture keep their own timing.
//
// The texture's frames are made here: one per distinct moment of the combined cycle (the least
// common multiple of the animations' cycles, shortened when that grows too long), with the
// frame list an `.mcmeta` would give, so the sprite plays like any animated one.
//
// Written from OptiFine's documentation (custom_animations.txt); no mod source read.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

/// The most distinct frames one texture gets.
const MAX_FRAMES: usize = 256;
/// The longest combined cycle, in ticks.
const MAX_TICKS: u64 = 4096;

struct Anim {
    /// The strip's tiles, each `w` x `h` RGBA.
    tiles: Vec<Vec<u8>>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// (tile, ticks) in play order.
    sequence: Vec<(usize, u32)>,
    interpolate: bool,
}

impl Anim {
    fn cycle(&self) -> u64 {
        self.sequence.iter().map(|s| u64::from(s.1)).sum::<u64>().max(1)
    }
    /// At tick `t`: the tile, the next one, and how far towards it (0..=255).
    fn at(&self, t: u64, blend: bool) -> (usize, usize, u8) {
        let mut t = t % self.cycle();
        for (i, &(tile, ticks)) in self.sequence.iter().enumerate() {
            if t < u64::from(ticks) {
                let next = self.sequence[(i + 1) % self.sequence.len()].0;
                let f = if blend && self.interpolate && ticks > 1 {
                    (t * 256 / u64::from(ticks)) as u8
                } else {
                    0
                };
                return (tile, next, f);
            }
            t -= u64::from(ticks);
        }
        (self.sequence[0].0, self.sequence[0].0, 0)
    }
}

#[derive(Default)]
struct State {
    /// By sprite name (`minecraft:entity/creeper/creeper`).
    anims: HashMap<String, Vec<Anim>>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `assets/<ns>/textures/<path>.png` as the sprite name `<ns>:<path>`.
fn sprite_name(resource: &str) -> Option<(String, String)> {
    let rest = resource.strip_prefix("assets/")?;
    let (ns, path) = rest.split_once('/')?;
    let path = path.strip_prefix("textures/")?.strip_suffix(".png")?;
    Some((format!("{ns}:{path}"), resource.to_owned()))
}

fn number(props: &horizon_optifine::Properties, key: &str) -> Option<u32> {
    props.get(key)?.trim().parse().ok()
}

/// Nearest-resample an RGBA image.
fn resample(pixels: &[u8], w: u32, h: u32, to_w: u32, to_h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((to_w * to_h * 4) as usize);
    for y in 0..to_h {
        let sy = y * h / to_h;
        for x in 0..to_w {
            let sx = x * w / to_w;
            let i = ((sy * w + sx) * 4) as usize;
            out.extend_from_slice(&pixels[i..i + 4]);
        }
    }
    out
}

fn parse(root: &Path, path: &str) -> Option<(String, String, Anim)> {
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let props = horizon_optifine::Properties::parse(&text);
    let png = |v: &str| {
        let v = v.trim();
        if v.ends_with(".png") { v.to_owned() } else { format!("{v}.png") }
    };
    let to = horizon_optifine::resolve(path, &png(props.get("to")?))?;
    let from = horizon_optifine::resolve(path, &png(props.get("from")?))?;
    let (name, resource) = sprite_name(&to)?;
    let (x, y) = (number(&props, "x")?, number(&props, "y")?);
    let (w, h) = (number(&props, "w")?, number(&props, "h")?);
    if w == 0 || h == 0 {
        return None;
    }
    let (sw, sh, strip) = crate::hud::decode(&root.join(&from)).ok()?;
    // An HD strip is wider than the rectangle: its tiles are as much taller.
    let tile_h = (u64::from(h) * u64::from(sw) / u64::from(w)) as u32;
    if sw == 0 || tile_h == 0 || sh < tile_h {
        return None;
    }
    let count = (sh / tile_h) as usize;
    let tile_bytes = (sw * tile_h * 4) as usize;
    let tiles: Vec<Vec<u8>> = (0..count)
        .map(|i| {
            let raw = &strip[i * tile_bytes..(i + 1) * tile_bytes];
            if sw == w && tile_h == h { raw.to_vec() } else { resample(raw, sw, tile_h, w, h) }
        })
        .collect();
    let default = number(&props, "duration").unwrap_or(1).max(1);
    let mut sequence = Vec::new();
    while let Some(tile) = number(&props, &format!("tile.{}", sequence.len())) {
        let ticks = number(&props, &format!("duration.{}", sequence.len()))
            .unwrap_or(default)
            .max(1);
        sequence.push(((tile as usize).min(count - 1), ticks));
    }
    if sequence.is_empty() {
        sequence = (0..count).map(|i| (i, default)).collect();
    }
    let interpolate = props
        .get("interpolate")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
    Some((name, resource, Anim { tiles, x, y, w, h, sequence, interpolate }))
}

/// Read the animations of the resource root `root`.
pub fn scan(root: &Path) {
    let mut anims: HashMap<String, Vec<Anim>> = HashMap::new();
    let mut targets: HashMap<String, String> = HashMap::new();
    for path in horizon_optifine::properties_files(root, "anim") {
        match parse(root, &path) {
            Some((name, resource, anim)) => {
                targets.insert(name.clone(), resource);
                anims.entry(name).or_default().push(anim);
            }
            None => log::warn!("Animatica: skipped {path}"),
        }
    }
    let mut meta = Vec::new();
    for (name, resource) in &targets {
        match crate::hud::decode(&root.join(resource)) {
            Ok((w, h, _)) => meta.push((resource.clone(), w, h)),
            Err(_) => {
                anims.remove(name);
            }
        }
    }
    if !anims.is_empty() {
        log::info!("Animatica: {} animated textures", anims.len());
    }
    horizon_core::prepared_files::hz_animatica_meta::set(meta);
    *state() = Some(State { anims });
}

/// Whether the sprite `name` has custom animations.
pub fn animates(name: &str) -> bool {
    state().as_ref().is_some_and(|s| s.anims.contains_key(name))
}

/// Give the decoded texture at `path` (the sprite `name`) its animation's frames.
pub(super) fn animate(path: &Path, name: &str, decoded: &mut crate::sprite_cache::Decoded) {
    let guard = state();
    let Some(anims) = guard.as_ref().and_then(|s| s.anims.get(name)) else {
        return;
    };
    // A texture with its own animation keeps it.
    if decoded.frames.len() > 1 {
        return;
    }
    let Ok((w, h, base)) = crate::hud::decode(path) else {
        return;
    };
    let gcd = |mut a: u64, mut b: u64| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let cycle = anims.iter().map(Anim::cycle).fold(1, |l, c| {
        let lcm = l / gcd(l, c) * c;
        if lcm > MAX_TICKS { l.max(c) } else { lcm }
    });
    // The moments of the cycle (blended first; without blending if that makes too many).
    let moments = |blend: bool| -> Vec<Vec<(usize, usize, u8)>> {
        (0..cycle)
            .map(|t| anims.iter().map(|a| a.at(t, blend)).collect())
            .collect()
    };
    let mut timeline = moments(true);
    let distinct = |timeline: &[Vec<(usize, usize, u8)>]| {
        let mut seen = std::collections::HashSet::new();
        timeline.iter().filter(|m| seen.insert(*m)).count()
    };
    if distinct(&timeline) > MAX_FRAMES {
        timeline = moments(false);
    }
    let mut index: HashMap<&Vec<(usize, usize, u8)>, usize> = HashMap::new();
    let mut physical: Vec<&Vec<(usize, usize, u8)>> = Vec::new();
    let mut frames: Vec<(usize, u32)> = Vec::new();
    for moment in &timeline {
        let i = *index.entry(moment).or_insert_with(|| {
            physical.push(moment);
            physical.len() - 1
        });
        match frames.last_mut() {
            Some((last, time)) if *last == i => *time += 1,
            _ => frames.push((i, 1)),
        }
        if physical.len() > MAX_FRAMES {
            break;
        }
    }
    if physical.len() <= 1 {
        return;
    }
    let side = decoded.side;
    decoded.frames = physical
        .iter()
        .map(|moment| {
            let mut image = base.clone();
            for (anim, &(tile, next, f)) in anims.iter().zip(moment.iter()) {
                let (a, b) = (&anim.tiles[tile], &anim.tiles[next]);
                for row in 0..anim.h {
                    let ty = anim.y + row;
                    if ty >= h {
                        break;
                    }
                    for col in 0..anim.w {
                        let tx = anim.x + col;
                        if tx >= w {
                            break;
                        }
                        let s = ((row * anim.w + col) * 4) as usize;
                        let d = ((ty * w + tx) * 4) as usize;
                        for c in 0..4 {
                            let (pa, pb) = (u32::from(a[s + c]), u32::from(b[s + c]));
                            image[d + c] = ((pa * (256 - u32::from(f)) + pb * u32::from(f)) / 256) as u8;
                        }
                    }
                }
            }
            resample(&image, w, h, side, side)
        })
        .collect();
    let list: Vec<String> = frames
        .iter()
        .map(|(i, t)| format!(r#"{{"index":{i},"time":{t}}}"#))
        .collect();
    decoded.animation = Some(format!(r#"{{"frametime":1,"frames":[{}]}}"#, list.join(",")));
    // Animated tiles may add see-through pixels the still image lacks.
    let pixels = || decoded.frames.iter().flat_map(|f| f.as_chunks::<4>().0.iter());
    decoded.has_transparent = pixels().any(|p| p[3] == 0);
    decoded.opaque = pixels().all(|p| p[3] == 255);
    decoded.translucent = pixels().any(|p| p[3] != 0 && p[3] != 255);
}

/// Forget the last load's animations.
pub fn forget() {
    *state() = None;
    horizon_core::prepared_files::hz_animatica_meta::set(Vec::new());
}
