//! Horizon's own loading screens, in place of Minecraft's (the Mojang Studios overlay, the
//! terrain screen's chunk map, the plain progress lines): the startup intro's logo resting on
//! its horizon, the line filling out to the screen's edges as the work gets done (a light running
//! along it while there's no progress to show), sparks drifting off it, and the stage's line
//! under it.
//!
//! **Horizon Loading Screens** is a built-in mod (Options > Mods or the launcher's Mods tab,
//! `mod.loading_screens:false`): off, Minecraft's own screens come back. `loadingScreens:vanilla`
//! in horizon.txt still forces them too.
//!
//! **Screen Transitions** (a built-in mod, on unless switched off in Options > Mods or the
//! launcher, `mod.screen_transitions:false`) animates between them: a loading screen builds its
//! logo when it appears, its words cross-fade and its progress glides when the stage changes,
//! and when loading ends the screen splits along the horizon, the halves sliding away to show
//! what comes next. Leaving a server runs it the other way first: the halves close over the
//! world along the horizon, the game leaves behind them, and they open on the server list.
use crate::hud::{Blend, HudAtlas, HudBatch};
use crate::intro::{
    INK, TILE, VIOLET, VIOLET_DEEP, VIOLET_HOT, col, ease_in_out, glow, hash, mix, radial_glow,
    smooth, soft_band, soft_glow,
};
use crate::ui_theme::{self, Face, Ui};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// The built-in mod's id: its `mod.<id>` line and its row in Options > Mods.
pub const TRANSITIONS_ID: &str = "screen_transitions";
pub const TRANSITIONS_TITLE: &str = "Screen Transitions 1.0.0";
pub const TRANSITIONS_DESCRIPTION: &str =
    "Built in. Animates Horizon's loading screens: the logo builds itself, the words cross-fade, \
     and the screen splits along the horizon when loading is done. Leaving a server closes the \
     screen over the world along the horizon, then opens it on the server list.";

/// The loading screens' own built-in mod.
pub const LOADING_ID: &str = "loading_screens";
pub const LOADING_TITLE: &str = "Horizon Loading Screens 1.0.0";
pub const LOADING_DESCRIPTION: &str =
    "Built in. Horizon's own loading screens in place of Minecraft's: the logo resting on its \
     horizon, the line filling out as the work gets done, sparks drifting off it. Switched off, \
     Minecraft's loading screens come back (and Screen Transitions has nothing to animate).";

/// Horizon's built-in mods: id, title, one-line summary, description.
pub const BUILT_IN: [(&str, &str, &str, &str); 2] = [
    (
        LOADING_ID,
        LOADING_TITLE,
        "Horizon's own loading screens instead of Minecraft's",
        LOADING_DESCRIPTION,
    ),
    (
        TRANSITIONS_ID,
        TRANSITIONS_TITLE,
        "Animated transitions between the loading screens",
        TRANSITIONS_DESCRIPTION,
    ),
];

/// Whether `id` is one of Horizon's built-in mods.
pub fn is_built_in(id: &str) -> bool {
    BUILT_IN.iter().any(|m| m.0 == id)
}

static TRANSITIONS: AtomicBool = AtomicBool::new(true);
static LOADING: AtomicBool = AtomicBool::new(true);

/// Switch the built-in mods from a mod list's switched-off ids.
pub fn set_built_ins(disabled: &impl Fn(&str) -> bool) {
    LOADING.store(!disabled(LOADING_ID), Ordering::Relaxed);
    TRANSITIONS.store(!disabled(TRANSITIONS_ID), Ordering::Relaxed);
}

/// Turn the transitions on or off (the mod's switch; the game sets it from its mod list).
pub fn set_transitions(on: bool) {
    TRANSITIONS.store(on, Ordering::Relaxed);
}
pub fn transitions() -> bool {
    TRANSITIONS.load(Ordering::Relaxed)
}

/// How long the logo takes to build, the words to cross-fade, the split to open.
const REVEAL: f32 = 0.45;
const CROSSFADE: f32 = 0.35;
const SPLIT: f32 = 0.6;
/// A loading screen not drawn for this long has ended (frames come at least this often).
const GONE: f32 = 0.3;
/// Leaving a server: how long the halves take to close, and how long they stay closed at least.
const CLOSE: f32 = 0.45;
const HOLD: f32 = 0.25;
/// A leave the game never finished lets go of the screen after this long.
const LEAVE_TIMEOUT: f32 = 4.0;

/// What the transitions remember between frames (the render thread's).
#[derive(Default)]
struct Shown {
    /// A loading screen was drawn in the frame being built.
    this_frame: bool,
    /// When a loading screen was last on screen, and since when it has been without a break.
    last: Option<Instant>,
    since: Option<Instant>,
    line: String,
    /// The words before the last change, and when they changed.
    previous: Option<(String, Instant)>,
    /// The progress as shown (gliding to the real one), None while there is none.
    progress: Option<f32>,
    /// The split after the last loading screen: when it started, and what that screen showed.
    split: Option<(Instant, String, Option<f32>)>,
    frame: Option<Instant>,
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
}

/// Whether Horizon's screens replace Minecraft's: the built-in mod is on and horizon.txt
/// (beside options.txt, read once) doesn't ask for `loadingScreens:vanilla`.
pub fn enabled() -> bool {
    static FORCED_VANILLA: OnceLock<bool> = OnceLock::new();
    LOADING.load(Ordering::Relaxed)
        && !*FORCED_VANILLA.get_or_init(|| {
            let dir = std::env::current_dir().unwrap_or_default();
            ui_theme::preference(&dir, "loadingScreens").as_deref() == Some("vanilla")
        })
}

/// Seconds since the first loading screen: the animations run on one clock, so a screen
/// following another carries on where it was.
fn now() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// The terrain screen's words.
pub fn terrain_line() -> String {
    crate::lang::get_or("multiplayer.downloadingTerrain", "Loading terrain...")
}

/// A loading screen over the whole frame: `line` says what is happening, `progress` how far
/// (None: it can't tell, and a light runs along the horizon instead).
pub fn draw(atlas: &HudAtlas, batch: &mut HudBatch, line: &str, progress: Option<f32>) {
    draw_revealed(atlas, batch, line, progress, None);
}

/// [`draw`] with the logo built only `reveal` of the way (0 to 1; None: as the transitions say).
/// The launcher's Play animation ends in it, so the loading screen after it carries on.
pub fn draw_revealed(
    atlas: &HudAtlas,
    batch: &mut HudBatch,
    line: &str,
    progress: Option<f32>,
    reveal: Option<f32>,
) {
    let now_at = Instant::now();
    let on = transitions();
    let look = SHOWN.with_borrow_mut(|s| {
        let dt = s
            .frame
            .map_or(0.0, |f| now_at.duration_since(f).as_secs_f32().min(0.1));
        s.frame = Some(now_at);
        s.this_frame = true;
        // Back after a break (or a first time): it builds itself again.
        let fresh = s
            .last
            .is_none_or(|l| now_at.duration_since(l).as_secs_f32() > GONE);
        if fresh {
            s.since = Some(now_at);
            s.previous = None;
            s.progress = progress;
            s.split = None;
        } else if s.line != line {
            s.previous = Some((std::mem::take(&mut s.line), now_at));
        }
        s.last = Some(now_at);
        s.line = line.to_owned();
        // The progress glides; a screen without it shows none.
        s.progress = match (progress, s.progress) {
            (Some(p), Some(shown)) if on => Some(shown + (p - shown) * (1.0 - (-8.0 * dt).exp())),
            (p, _) => p,
        };
        let since = s.since.map_or(1.0, |t| now_at.duration_since(t).as_secs_f32());
        let fade = s
            .previous
            .as_ref()
            .map(|(_, at)| now_at.duration_since(*at).as_secs_f32() / CROSSFADE)
            .filter(|k| *k < 1.0 && on);
        Look {
            line: s.line.clone(),
            previous: fade.and_then(|k| Some((s.previous.as_ref()?.0.clone(), 1.0 - k))),
            progress: s.progress,
            reveal: reveal.unwrap_or(if on { (since / REVEAL).min(1.0) } else { 1.0 }),
        }
    });
    paint(atlas, batch, now(), &look);
}

// Leaving a server is asked on the game's thread and drawn on it too; the state is shared so a
// splitscreen guest's or a test's thread sees the same.
static LEAVE: std::sync::Mutex<Option<(Instant, String, bool)>> = std::sync::Mutex::new(None);

/// Leaving a server starts: the halves close over the frames that follow (Screen Transitions
/// on and Horizon's screens in use; else nothing happens and [`leave_closed`] is true at once).
pub fn start_leaving(line: &str) {
    if !enabled() || !transitions() {
        return;
    }
    let mut leave = LEAVE.lock().unwrap();
    if leave.is_none() {
        *leave = Some((Instant::now(), line.to_owned(), false));
    }
}

/// The halves have closed (or there is no leave animation): the game can leave now.
pub fn leave_closed() -> bool {
    LEAVE
        .lock()
        .unwrap()
        .as_ref()
        .is_none_or(|(at, _, _)| at.elapsed().as_secs_f32() >= CLOSE)
}

/// The game left: once the halves have stayed closed a moment, they open on what it shows.
pub fn left() {
    if let Some(leave) = LEAVE.lock().unwrap().as_mut() {
        leave.2 = true;
    }
}

/// A leave animation is running.
pub fn leaving() -> bool {
    LEAVE.lock().unwrap().is_some()
}

/// The end of a frame that drew no loading screen of its own after the others (the game's
/// frames, the startup menu's): a loading screen that just ended splits open over it.
pub fn after_frame(atlas: &HudAtlas, batch: &mut HudBatch) {
    let now_at = Instant::now();
    // Leaving a server: the halves close, stay closed until the game has left, then split open.
    let closing = {
        let mut leave = LEAVE.lock().unwrap();
        match leave.clone() {
            Some((at, line, gone)) => {
                let t = now_at.duration_since(at).as_secs_f32();
                if (gone && t >= CLOSE + HOLD) || t >= LEAVE_TIMEOUT || !transitions() {
                    *leave = None;
                    SHOWN.with_borrow_mut(|s| {
                        s.this_frame = false;
                        s.last = None;
                        s.split = Some((now_at, line, None));
                    });
                    None
                } else {
                    Some((t / CLOSE, line))
                }
            }
            None => None,
        }
    };
    if let Some((k, line)) = closing {
        SHOWN.with_borrow_mut(|s| s.this_frame = false);
        paint_split(atlas, batch, 1.0 - k.min(1.0), &line, None);
        return;
    }
    let split = SHOWN.with_borrow_mut(|s| {
        if std::mem::take(&mut s.this_frame) {
            return None;
        }
        let recent = s
            .last
            .is_some_and(|l| now_at.duration_since(l).as_secs_f32() <= GONE);
        if recent && s.split.is_none() && transitions() {
            s.split = Some((now_at, s.line.clone(), s.progress));
            s.last = None;
        }
        let (at, line, progress) = s.split.clone()?;
        let k = now_at.duration_since(at).as_secs_f32() / SPLIT;
        if k >= 1.0 {
            s.split = None;
            return None;
        }
        Some((k, line, progress))
    });
    if let Some((k, line, progress)) = split {
        paint_split(atlas, batch, k, &line, progress);
    }
}

/// A frame drew a loading screen and nothing over it (the screens drawn on their own).
pub fn frame_done() {
    SHOWN.with_borrow_mut(|s| s.this_frame = false);
}

/// The last loading screen, split along its horizon: the top half slides up, the bottom down.
fn paint_split(atlas: &HudAtlas, batch: &mut HudBatch, k: f32, line: &str, progress: Option<f32>) {
    let (w, h) = (batch.width, batch.height);
    let seam = (h * 0.44).round();
    let open = ease_in_out(k.clamp(0.0, 1.0));
    let look = Look {
        line: line.to_owned(),
        previous: None,
        progress,
        reveal: 1.0,
    };
    for (top, distance) in [(true, seam), (false, h - seam)] {
        let shift = distance * open * if top { -1.0 } else { 1.0 };
        let start = batch.vertices.len();
        let blends = batch.blends.len();
        paint(atlas, batch, now(), &look);
        for v in &mut batch.vertices[start..] {
            v.pos[1] += shift;
        }
        let (y0, y1) = if top { (0.0, seam + shift) } else { (seam + shift, h) };
        if y1 > y0 {
            batch.clip_since(start, 0.0, y0, w, y1);
        } else {
            batch.vertices.truncate(start);
            batch.blends.truncate(blends);
        }
    }
    // The seam's light, fading as it opens.
    let start = batch.vertices.len();
    let glow_k = (1.0 - open) * 0.9;
    soft_glow(batch, atlas, 0.0, w, seam, (h * 0.03).max(4.0), w * 0.25, glow(VIOLET_HOT, glow_k));
    batch.blend_since(start, Blend::Additive);
}

struct Look {
    line: String,
    /// The words before, still fading out (and their opacity).
    previous: Option<(String, f32)>,
    progress: Option<f32>,
    /// How built the logo is (0 to 1).
    reveal: f32,
}

fn paint(atlas: &HudAtlas, batch: &mut HudBatch, t: f32, look: &Look) {
    let progress = look.progress;
    let line = look.line.as_str();
    let built = smooth(look.reveal.clamp(0.0, 1.0));
    let (w, h) = (batch.width, batch.height);
    let u = (h * 0.022).min(w * 0.026).max(1.0);
    let (cx, line_y) = (w / 2.0, (h * 0.44).round());
    // The night sky, as the intro leaves it.
    batch.fill(atlas, 0.0, 0.0, w, h, col(mix(0x000000, TILE, 0.55), 1.0));
    let sky = 0.85 + 0.15 * (t * 1.3).sin();
    let sky_h = h * 0.32;
    batch.fill_gradient(atlas, (0.0, line_y - sky_h, w, sky_h), col(VIOLET_DEEP, 0.0), col(VIOLET_DEEP, 0.28 * sky));
    batch.fill_gradient(atlas, (0.0, line_y, w, sky_h * 0.6), col(VIOLET_DEEP, 0.16 * sky), col(VIOLET_DEEP, 0.0));

    let thick = (u * 0.5).max(1.0);
    let logo_half = 8.0 * u;
    // The faint horizon across the screen, and the lit part: the logo's width, growing to the
    // edges with the progress.
    soft_band(batch, atlas, 0.0, w, line_y - thick / 2.0, thick, w * 0.3, col(VIOLET, 0.25));
    let shown = progress.map(|p| p.clamp(0.0, 1.0));
    let half = match shown {
        Some(p) => logo_half + (w / 2.0 - logo_half) * smooth(p),
        None => logo_half,
    } * smooth((built * 1.6).min(1.0));
    soft_band(batch, atlas, cx - half, cx + half, line_y - thick / 2.0, thick, u * 2.0, col(VIOLET, 1.0));
    // The bars, with a slow breath, and their reflections.
    let gap = (u * 0.5).max(1.0);
    let bars: Vec<(f32, f32, f32)> = [-4.0f32, 2.0]
        .iter()
        .enumerate()
        .map(|(i, dx)| {
            let breath = 1.0 + 0.04 * (t * 2.0 + i as f32 * 0.9).sin();
            // Building: each bar rises out of the line, the second a beat later.
            let rise = smooth(((built - 0.3 - i as f32 * 0.15) / 0.5).clamp(0.0, 1.0));
            (cx + dx * u, 2.0 * u, 4.0 * u * breath * rise)
        })
        .collect();
    for &(x, bw, bh) in &bars {
        let top = line_y - thick / 2.0 - gap - bh;
        batch.fill(atlas, x, top, bw, bh, col(INK, 1.0));
        let ry = line_y + thick / 2.0 + gap;
        batch.fill_gradient(atlas, (x, ry, bw, bh), col(INK, 0.36), col(INK, 0.12));
    }

    let start = batch.vertices.len();
    let breathe = 0.75 + 0.25 * (t * 2.2).sin();
    soft_band(batch, atlas, cx - half, cx + half, line_y - thick * 0.25, thick * 0.5, u * 3.0, glow(VIOLET_HOT, 0.6));
    for (spread, k) in [(1.5, 0.35), (3.5, 0.16), (7.0, 0.07)] {
        let gh = thick + spread * u * 2.0;
        soft_glow(batch, atlas, cx - half - spread * u, cx + half + spread * u, line_y, gh, (spread * 2.0 + 2.0) * u, glow(VIOLET, k * 1.6 * breathe));
    }
    match shown {
        // The ends of the lit line, where it grows.
        Some(p) if p < 0.999 => {
            for side in [-1.0f32, 1.0] {
                let hx = cx + side * half;
                for (s, k) in [(1.5, 0.9), (4.0, 0.4), (8.0, 0.15)] {
                    let r = u * 1.1 * s;
                    radial_glow(batch, atlas, (hx, line_y), (r * 1.6, r * 0.6), glow(VIOLET_HOT, k * (0.8 + 0.2 * breathe)));
                }
            }
        }
        Some(_) => {}
        // No progress to tell: a light runs out from the logo to one edge and back, then the other.
        None => {
            let cycle = (t / 1.6).fract();
            let side = if ((t / 1.6) as i64) % 2 == 0 { 1.0 } else { -1.0 };
            let reach = (w / 2.0 - logo_half) * ease_in_out((cycle * 2.0).min(2.0 - cycle * 2.0));
            let hx = cx + side * (logo_half + reach);
            let fade = 1.0 - (reach / (w / 2.0)).powi(2) * 0.5;
            for (s, k) in [(1.0, 0.9), (3.0, 0.35), (7.0, 0.12)] {
                let r = u * 1.1 * s;
                radial_glow(batch, atlas, (hx, line_y), (r * 1.8, r * 0.55), glow(VIOLET_HOT, k * fade));
            }
        }
    }
    // A glint over the bars now and then.
    let sweep = ((t - 0.5) / 3.0).fract() / 0.3;
    if sweep < 1.0 {
        let x = cx - 7.0 * u + 14.0 * u * ease_in_out(sweep);
        for &(bx, bw, bh) in &bars {
            let d = (bx + bw / 2.0 - x) / (1.6 * u);
            let k = (-d * d).exp() * 0.55;
            if k > 0.01 {
                let top = line_y - thick / 2.0 - gap - bh;
                batch.fill(atlas, bx, top, bw, bh, glow(VIOLET_HOT, k));
            }
        }
    }
    // Sparks off the lit line.
    for i in 0..22u32 {
        let period = 1.8 + hash(i, 1) * 1.8;
        let phase = (t / period + hash(i, 2)).fract();
        let x = cx + (hash(i, 3) - 0.5) * 2.0 * (half + 2.0 * u)
            + (phase * 6.0 + hash(i, 4) * 6.0).sin() * u * 0.6;
        let y = line_y - phase * (h * 0.16 + hash(i, 5) * h * 0.1);
        let life = (phase * std::f32::consts::PI).sin();
        let size = (u * (0.25 + hash(i, 6) * 0.35)).max(0.5);
        let tint = if hash(i, 7) > 0.6 { INK } else { VIOLET_HOT };
        batch.fill(atlas, x - size / 2.0, y - size / 2.0, size, size, glow(tint, life * 0.7 * built));
    }
    batch.blend_since(start, Blend::Additive);

    // What is happening, and how far along.
    let mut ui = Ui::new(atlas, batch, (0.0, 0.0));
    let k = ui.w / w;
    let size = (u * 1.6 * k).clamp(13.0, 22.0);
    let y = (line_y + 7.5 * u) * k;
    let words = built.clamp(0.0, 1.0);
    let (now_a, before) = match &look.previous {
        Some((old, a)) => (1.0 - a, Some((old.as_str(), *a))),
        None => (1.0, None),
    };
    if let Some((old, a)) = before {
        ui.text_centered(Face::Medium, size, ui.w / 2.0, y - size * 0.4 * (1.0 - a), col(INK, 0.92 * a * words), old.trim_end_matches("..."));
    }
    ui.text_centered(Face::Medium, size, ui.w / 2.0, y + size * 0.4 * (1.0 - now_a), col(INK, 0.92 * now_a * words), line.trim_end_matches("..."));
    if let Some(p) = shown.filter(|_| words > 0.0) {
        ui.text_centered(
            Face::Mono,
            (size * 0.75).max(ui_theme::MICRO),
            ui.w / 2.0,
            y + size * 1.6,
            col(0x8b8f9c, words),
            &format!("{:.0}%", p * 100.0),
        );
    }
    ui.finish();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests switch the transitions, which every test shares.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn every_loading_screen_paints_inside_the_frame() {
        ui_theme::reset_atlas();
        let atlas = HudAtlas::boot();
        for progress in [None, Some(0.0), Some(0.4), Some(1.0)] {
            for step in 0..20 {
                let mut batch = HudBatch::new([2532, 1170]);
                let look = Look {
                    line: "Loading terrain...".into(),
                    previous: Some(("Connecting".into(), 0.5)),
                    progress,
                    reveal: step as f32 / 19.0,
                };
                paint(&atlas, &mut batch, step as f32 * 0.37, &look);
                assert!(batch.vertices[..6].iter().all(|v| v.color >> 24 == 0xFF));
                assert!(batch.vertices.iter().all(|v| v.pos[0].is_finite() && v.pos[1].is_finite()));
                assert_eq!(batch.blends.len(), 1);
            }
        }
    }

    #[test]
    fn leaving_a_server_closes_waits_for_the_game_then_opens() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_theme::reset_atlas();
        let atlas = HudAtlas::boot();
        set_transitions(true);
        start_leaving("Leaving server");
        assert!(leaving());
        assert!(!leave_closed());
        // Closing: something covers the frame, inside its height.
        let mut batch = HudBatch::new([1280, 720]);
        after_frame(&atlas, &mut batch);
        assert!(!batch.vertices.is_empty());
        assert!(batch.vertices.iter().all(|v| v.pos[1] >= -1.0 && v.pos[1] <= 721.0));
        // Closed: the game may leave; until it has, the halves stay.
        LEAVE.lock().unwrap().as_mut().unwrap().0 -= std::time::Duration::from_secs(1);
        assert!(leave_closed());
        let mut batch = HudBatch::new([1280, 720]);
        after_frame(&atlas, &mut batch);
        assert!(leaving());
        left();
        let mut batch = HudBatch::new([1280, 720]);
        after_frame(&atlas, &mut batch);
        assert!(!leaving());
        // Then it splits open like the end of a loading screen.
        assert!(SHOWN.with_borrow(|s| s.split.is_some()));
        SHOWN.with_borrow_mut(|s| s.split = None);
    }

    #[test]
    fn a_loading_screen_that_ends_splits_open_then_goes() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_theme::reset_atlas();
        let atlas = HudAtlas::boot();
        set_transitions(true);
        let mut batch = HudBatch::new([1280, 720]);
        draw(&atlas, &mut batch, "Loading terrain...", Some(0.5));
        // Same frame: nothing over it.
        let n = batch.vertices.len();
        after_frame(&atlas, &mut batch);
        assert_eq!(batch.vertices.len(), n);
        // The next frame has no loading screen: the split draws over it.
        let mut next = HudBatch::new([1280, 720]);
        after_frame(&atlas, &mut next);
        assert!(!next.vertices.is_empty());
        // Halves stay inside the frame's height while opening.
        assert!(next.vertices.iter().all(|v| v.pos[1] >= -1.0 && v.pos[1] <= 721.0));
        // Off: no split.
        set_transitions(false);
        let mut batch = HudBatch::new([1280, 720]);
        draw(&atlas, &mut batch, "Loading terrain...", Some(0.5));
        after_frame(&atlas, &mut batch);
        let mut next = HudBatch::new([1280, 720]);
        SHOWN.with_borrow_mut(|s| s.split = None);
        after_frame(&atlas, &mut next);
        assert!(next.vertices.is_empty());
        set_transitions(true);
    }

    #[test]
    fn the_built_in_mods_switch_from_the_mod_list() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_built_ins(&|id| id == LOADING_ID);
        assert!(!LOADING.load(Ordering::Relaxed));
        assert!(!enabled());
        assert!(transitions());
        set_built_ins(&|id| id == TRANSITIONS_ID);
        assert!(LOADING.load(Ordering::Relaxed));
        assert!(!transitions());
        set_built_ins(&|_| false);
        assert!(transitions() && LOADING.load(Ordering::Relaxed));
        assert!(is_built_in(LOADING_ID) && is_built_in(TRANSITIONS_ID) && !is_built_in("zoom"));
    }
}
