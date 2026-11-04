//! The startup intro: Horizon's logo builds itself on black, the way a console's boot
//! animation does, while the resources load. The horizon line shoots out across the
//! screen in the logo's violet and pulls back, the two white bars of the "H" rise out of
//! it with their reflections below, a glint runs over them, the wordmark spaces itself
//! in and sparks drift up off the line. Once the menu is ready (and the show has run, or
//! a tap or key skipped it) the whole thing fades into the title.
//!
//! On by default on iPhone and iPad; `startupIntro:on|off` in horizon.txt picks it
//! anywhere. One intro per launch: the state is process-wide, so the loading screen and
//! the game's title screen (whichever is showing when it ends) share it.
use crate::hud::{Blend, HudAtlas, HudBatch};
use crate::ui_theme::{self, Face, Ui, color::hex};
use std::{
    collections::HashSet,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
use winit::event::{ElementState, TouchPhase, WindowEvent};

/// The logo's colours (packaging/icons/hicolor/scalable/apps/horizon.svg).
pub(crate) const TILE: u32 = 0x16181f;
pub(crate) const INK: u32 = 0xecedf3;
pub(crate) const VIOLET: u32 = 0x9a86ff;
/// A lighter and a deeper violet for the line's hot core and the sky's glow.
pub(crate) const VIOLET_HOT: u32 = 0xd2c8ff;
pub(crate) const VIOLET_DEEP: u32 = 0x4a3bb8;

/// How long the show runs before it may fade into the menu.
pub const SHOW: f32 = 2.7;
/// The fade into the menu.
const FADE_OUT: f32 = 0.5;
/// Console lines show under the logo when loading takes this long (something may be wrong).
const LOG_AFTER: f32 = 6.0;

struct State {
    start: Instant,
    /// When the fade-out began.
    out: Option<Instant>,
    /// Touches that landed while the intro showed: the rest of each is the intro's too.
    touches: HashSet<u64>,
    /// The last frame it was drawn on: a screen that never draws it (a world opened
    /// straight from the command line) must not leave it taking the input.
    drawn: Instant,
    /// How far into the show its sounds were played.
    heard: f32,
}
/// Not drawn for this long: the intro is over.
const STALE: Duration = Duration::from_millis(750);

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The intro already ran (or was never wanted) this launch.
static DONE: Mutex<bool> = Mutex::new(false);

/// Whether this launch shows the intro: horizon.txt's `startupIntro`, else on for iOS.
pub fn wanted(game_dir: &Path) -> bool {
    match ui_theme::preference(game_dir, "startupIntro").as_deref() {
        Some("on" | "true") => true,
        Some("off" | "false") => false,
        _ => cfg!(target_os = "ios"),
    }
}

/// Start the intro (once per launch) when `game_dir`'s preference wants it.
pub fn start(game_dir: &Path) {
    let mut done = DONE.lock().unwrap();
    if *done {
        return;
    }
    *done = true;
    if wanted(game_dir) {
        *STATE.lock().unwrap() = Some(State {
            start: Instant::now(),
            out: None,
            touches: HashSet::new(),
            drawn: Instant::now(),
            heard: 0.0,
        });
    }
}

/// The intro is on screen.
pub fn active() -> bool {
    STATE.lock().unwrap().is_some()
}

/// A tap, click or key during the intro skips to its end (it still waits for the menu).
/// True when the intro takes the event: presses while it shows, and every later
/// event of a touch that began on it, so nothing under it is clicked blind.
pub fn take_event(event: &WindowEvent) -> bool {
    let mut guard = STATE.lock().unwrap();
    let Some(state) = guard.as_mut() else {
        return false;
    };
    if state.drawn.elapsed() > STALE {
        *guard = None;
        return false;
    }
    let pressed = match event {
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
        WindowEvent::Touch(touch) => match touch.phase {
            TouchPhase::Started => {
                state.touches.insert(touch.id);
                true
            }
            TouchPhase::Moved => return state.touches.contains(&touch.id),
            TouchPhase::Ended | TouchPhase::Cancelled => {
                return state.touches.remove(&touch.id);
            }
        },
        _ => false,
    };
    if pressed {
        let shown = state.start.elapsed().as_secs_f32();
        if shown < SHOW {
            state.start -= Duration::from_secs_f32(SHOW - shown);
            // Skipped: the rest of its sounds stay unplayed.
            state.heard = SHOW;
        }
    }
    pressed
}

/// Draw the intro over the frame. `ready`: the screen it fades into is drawn under it.
/// `logs`: the console's lines, shown when loading takes long. Returns whether it drew
/// anything (false once it has ended).
pub fn draw(atlas: &HudAtlas, batch: &mut HudBatch, ready: bool, logs: &[String]) -> bool {
    let (t, fade) = {
        let mut guard = STATE.lock().unwrap();
        let Some(state) = guard.as_mut() else {
            return false;
        };
        let t = state.start.elapsed().as_secs_f32();
        state.drawn = Instant::now();
        if t > state.heard {
            for sfx in crate::ui_sounds::intro_cue(state.heard, t) {
                crate::ui_sounds::play(sfx);
            }
            state.heard = t;
        }
        if ready && t >= SHOW && state.out.is_none() {
            state.out = Some(Instant::now());
        }
        let fade = match state.out {
            Some(out) => 1.0 - out.elapsed().as_secs_f32() / FADE_OUT,
            None => 1.0,
        };
        if fade <= 0.0 {
            *guard = None;
            return false;
        }
        (t, smooth(fade.clamp(0.0, 1.0)))
    };
    paint(atlas, batch, t, fade);
    if t > LOG_AFTER && !ready && !logs.is_empty() {
        ui_theme::draw_boot_log(atlas, batch, logs);
    }
    true
}

// ---- timing ----

/// 0 before `from`, 1 after `from + len`, linear between.
pub(crate) fn span(t: f32, from: f32, len: f32) -> f32 {
    ((t - from) / len).clamp(0.0, 1.0)
}
pub(crate) fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}
pub(crate) fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x).powi(3)
}
pub(crate) fn ease_in_out(x: f32) -> f32 {
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}
/// Overshoots a little before it settles (the bars spring up).
fn ease_out_back(x: f32) -> f32 {
    const C1: f32 = 1.4;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * (x - 1.0).powi(3) + C1 * (x - 1.0).powi(2)
}
/// A cheap repeatable random number in 0..1 for spark `i`'s `k`th property.
pub(crate) fn hash(i: u32, k: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

// ---- colours ----

/// `rgb` at `alpha` (0..1) in the HUD's encoding.
pub(crate) fn col(rgb: u32, alpha: f32) -> u32 {
    hex(rgb, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}
/// `rgb` scaled by `k` for the additive pass (which ignores alpha).
pub(crate) fn glow(rgb: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    let ch = |s: u32| ((((rgb >> s) & 0xff) as f32) * k).round() as u32;
    hex(ch(16) << 16 | ch(8) << 8 | ch(0), 255)
}
pub(crate) fn mix(a: u32, b: u32, k: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * k.clamp(0.0, 1.0)).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// A horizontal band of `colour` with soft ends: transparent at `x0`/`x1`, full from
/// `x0 + soft` to `x1 - soft`.
pub(crate) fn soft_band(batch: &mut HudBatch, atlas: &HudAtlas, x0: f32, x1: f32, y: f32, h: f32, soft: f32, colour: u32) {
    if x1 <= x0 || h <= 0.0 {
        return;
    }
    let soft = soft.min((x1 - x0) / 2.0);
    // Transparent black: no light in the additive pass, nothing in the alpha one.
    let clear = 0;
    batch.fill_across(atlas, (x0, y, soft, h), clear, colour);
    batch.fill(atlas, x0 + soft, y, x1 - x0 - 2.0 * soft, h, colour);
    batch.fill_across(atlas, (x1 - soft, y, soft, h), colour, clear);
}

/// A glow: `colour` along the middle of the box, fading out to every edge: a band
/// fading up and down, with round ends `soft_x` long.
pub(crate) fn soft_glow(batch: &mut HudBatch, atlas: &HudAtlas, x0: f32, x1: f32, cy: f32, h: f32, soft_x: f32, colour: u32) {
    if x1 <= x0 || h <= 0.0 {
        return;
    }
    let soft = soft_x.min((x1 - x0) / 2.0);
    let (a, b) = (x0 + soft, x1 - soft);
    if b > a {
        batch.fill_gradient(atlas, (a, cy - h / 2.0, b - a, h / 2.0), 0, colour);
        batch.fill_gradient(atlas, (a, cy, b - a, h / 2.0), colour, 0);
    }
    half_fan(batch, atlas, (a, cy), (soft, h / 2.0), -1.0, colour);
    half_fan(batch, atlas, (b, cy), (soft, h / 2.0), 1.0, colour);
}
/// Half an elliptical glow (towards `side` -1 left, 1 right), `colour` at the centre.
fn half_fan(batch: &mut HudBatch, atlas: &HudAtlas, (cx, cy): (f32, f32), (rx, ry): (f32, f32), side: f32, colour: u32) {
    const STEPS: usize = 10;
    let at = |k: usize| {
        let angle = std::f32::consts::PI * (k as f32 / STEPS as f32 - 0.5);
        [cx + side * rx * angle.cos(), cy + ry * angle.sin()]
    };
    for k in 0..STEPS {
        let (p, q) = (at(k), at(k + 1));
        batch.fill_shaded(atlas, [[cx, cy], [cx, cy], p, q], [colour, colour, 0, 0]);
    }
}
/// A round glow, `colour` at the centre fading out at the radii.
pub(crate) fn radial_glow(batch: &mut HudBatch, atlas: &HudAtlas, centre: (f32, f32), radii: (f32, f32), colour: u32) {
    half_fan(batch, atlas, centre, radii, -1.0, colour);
    half_fan(batch, atlas, centre, radii, 1.0, colour);
}

// ---- the picture ----

fn paint(atlas: &HudAtlas, batch: &mut HudBatch, t: f32, fade: f32) {
    let (w, h) = (batch.width, batch.height);
    // One logo unit: the icon is 16 x 16 of them (bars 2 wide, 4 tall).
    let u = (h * 0.026).min(w * 0.03).max(1.0);
    let (cx, line_y) = (w / 2.0, (h * 0.42).round());
    let a = |x: f32| x * fade;

    // The night: pure black, warming to the logo's tile colour with a violet sky glow
    // rising off the horizon.
    batch.fill(atlas, 0.0, 0.0, w, h, col(0x000000, a(1.0)));
    let dusk = smooth(span(t, 0.1, 1.4));
    batch.fill(atlas, 0.0, 0.0, w, h, col(mix(0x000000, TILE, 0.55), a(dusk)));
    let sky = dusk * (0.85 + 0.15 * (t * 1.7).sin());
    let sky_h = h * 0.32;
    batch.fill_gradient(atlas, (0.0, line_y - sky_h, w, sky_h), col(VIOLET_DEEP, 0.0), col(VIOLET_DEEP, a(0.28 * sky)));
    batch.fill_gradient(atlas, (0.0, line_y, w, sky_h * 0.6), col(VIOLET_DEEP, a(0.16 * sky)), col(VIOLET_DEEP, 0.0));

    // The horizon line: shoots out to both edges, then pulls back to the logo's width,
    // leaving a faint line across the whole screen.
    let shoot = ease_out(span(t, 0.15, 0.45));
    let pull = ease_in_out(span(t, 0.65, 0.55));
    let full = w / 2.0 + 4.0 * u;
    let logo_half = 8.0 * u;
    let half = (full * shoot) - (full - logo_half) * pull;
    let thick = (u * 0.5).max(1.0);
    let faint = 0.22 * smooth(span(t, 0.65, 0.5));
    soft_band(batch, atlas, 0.0, w, line_y - thick / 2.0, thick, w * 0.3, col(VIOLET, a(faint)));
    if half > 0.0 {
        soft_band(batch, atlas, cx - half, cx + half, line_y - thick / 2.0, thick, u * 2.0, col(VIOLET, a(1.0)));
    }

    // The bars of the "H" rise out of the line, the right one a beat after the left,
    // their reflections growing down at the icon's 36%.
    let bars = [(-4.0, 0.62), (2.0, 0.76)];
    let bar_shapes: Vec<(f32, f32, f32)> = bars
        .iter()
        .map(|&(dx, from)| {
            let k = ease_out_back(span(t, from, 0.55));
            (cx + dx * u, 2.0 * u, (4.0 * u * k).max(0.0))
        })
        .collect();
    let gap = (u * 0.5).max(1.0);
    for &(x, bw, bh) in &bar_shapes {
        if bh <= 0.0 {
            continue;
        }
        let top = line_y - thick / 2.0 - gap - bh;
        batch.fill(atlas, x, top, bw, bh, col(INK, a(1.0)));
        // The reflection: the icon's flat 36%, fading out a little towards the bottom.
        let ry = line_y + thick / 2.0 + gap;
        batch.fill_gradient(atlas, (x, ry, bw, bh), col(INK, a(0.36)), col(INK, a(0.16)));
    }

    // Additive light: the line's hot core and halo, the flash where it lands, the glint
    // and the sparks.
    let start = batch.vertices.len();
    if half > 0.0 {
        let flash = (-((t - 0.62).max(0.0)) * 3.5).exp() * span(t, 0.55, 0.07);
        let breathe = 0.75 + 0.25 * (t * 2.2).sin();
        let core = (0.55 + 0.45 * flash) * fade;
        soft_band(batch, atlas, cx - half, cx + half, line_y - thick * 0.25, thick * 0.5, u * 3.0, glow(VIOLET_HOT, core));
        for (spread, k) in [(1.5, 0.35), (3.5, 0.16), (7.0, 0.07)] {
            let gh = thick + spread * u * 2.0;
            let k = k * 1.6 * (breathe + flash * 1.6) * fade;
            soft_glow(batch, atlas, cx - half - spread * u, cx + half + spread * u, line_y, gh, (spread * 2.0 + 2.0) * u, glow(VIOLET, k));
        }
        // The heads of the shooting line: bright sparks at both ends while it moves.
        let moving = (1.0 - span(t, 0.95, 0.25)) * span(t, 0.15, 0.05);
        if moving > 0.0 {
            for side in [-1.0f32, 1.0] {
                let hx = cx + side * half;
                let r = u * 1.2;
                for (s, k) in [(1.5, 1.0), (4.0, 0.45), (8.0, 0.18)] {
                    let rr = r * s;
                    radial_glow(batch, atlas, (hx, line_y), (rr * 1.6, rr * 0.6), glow(VIOLET_HOT, k * moving * fade));
                }
            }
        }
    }
    // The glint: light runs over the bars once they stand, each lighting up (and its
    // reflection a little) as it passes.
    let sweep = span(t, 1.35, 0.7);
    if sweep > 0.0 && sweep < 1.0 {
        let x = cx - 7.0 * u + 14.0 * u * ease_in_out(sweep);
        for &(bx, bw, bh) in &bar_shapes {
            let d = (bx + bw / 2.0 - x) / (1.6 * u);
            let k = (-d * d).exp() * 0.7 * fade;
            if k < 0.01 {
                continue;
            }
            let top = line_y - thick / 2.0 - gap - bh;
            batch.fill(atlas, bx, top, bw, bh, glow(VIOLET_HOT, k));
            let ry = line_y + thick / 2.0 + gap;
            batch.fill_gradient(atlas, (bx, ry, bw, bh), glow(VIOLET_HOT, k * 0.35), glow(VIOLET_HOT, 0.0));
            soft_glow(batch, atlas, bx - 2.0 * u, bx + bw + 2.0 * u, top + bh / 2.0, bh + 3.0 * u, 2.0 * u, glow(VIOLET, k * 0.5));
        }
    }
    // Sparks drifting up off the line, each on its own loop.
    let sparks = smooth(span(t, 0.9, 0.6));
    if sparks > 0.0 {
        for i in 0..28u32 {
            let period = 1.6 + hash(i, 1) * 1.6;
            let phase = ((t - 0.9) / period + hash(i, 2)).fract();
            let x = cx + (hash(i, 3) - 0.5) * 2.0 * (logo_half + 6.0 * u) + (phase * 6.0 + hash(i, 4) * 6.0).sin() * u * 0.6;
            let y = line_y - phase * (h * 0.18 + hash(i, 5) * h * 0.12);
            let life = (phase * std::f32::consts::PI).sin();
            let size = (u * (0.25 + hash(i, 6) * 0.35)).max(0.5);
            let tint = if hash(i, 7) > 0.6 { INK } else { VIOLET_HOT };
            batch.fill(atlas, x - size / 2.0, y - size / 2.0, size, size, glow(tint, life * 0.8 * sparks * fade));
        }
    }
    batch.blend_since(start, Blend::Additive);

    // The wordmark: letters fade in one after another, closing up from wide spacing,
    // and the tagline under them.
    let mut ui = Ui::new(atlas, batch, (0.0, 0.0));
    let k = ui.w / w;
    let size = (u * 3.6 * k).clamp(18.0, 72.0);
    let word = "HORIZON";
    let close = ease_out(span(t, 1.05, 0.9));
    let spacing = size * (0.95 - 0.6 * close);
    let widths: Vec<f32> = word
        .chars()
        .map(|c| ui.measure(Face::SemiBold, size, &c.to_string()))
        .collect();
    let total = widths.iter().sum::<f32>() + spacing * (widths.len() - 1) as f32;
    let mut x = ui.w / 2.0 - total / 2.0;
    let word_top = (line_y + 7.5 * u) * k;
    for (i, (c, cw)) in word.chars().zip(&widths).enumerate() {
        let shown = smooth(span(t, 1.05 + i as f32 * 0.06, 0.4));
        if shown > 0.0 {
            let rise = (1.0 - shown) * size * 0.25;
            let tint = mix(VIOLET_HOT, INK, shown);
            ui.text(Face::SemiBold, size, x, word_top + rise, col(tint, a(shown)), &c.to_string());
        }
        x += cw + spacing;
    }
    let tag = smooth(span(t, 1.7, 0.6));
    if tag > 0.0 {
        let small = (size * 0.26).clamp(ui_theme::MICRO, 16.0);
        ui.text_centered(
            Face::Mono,
            small,
            ui.w / 2.0,
            word_top + size * 1.5 + small * 0.3,
            col(0x8b8f9c, a(tag)),
            "Rust based minecraft client",
        );
    }
    ui.finish();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curves_start_at_zero_and_end_at_one() {
        for f in [smooth, ease_out, ease_in_out, ease_out_back] {
            assert!(f(0.0).abs() < 1e-5);
            assert!((f(1.0) - 1.0).abs() < 1e-5);
        }
        assert_eq!(span(-1.0, 0.0, 1.0), 0.0);
        assert_eq!(span(3.0, 0.0, 1.0), 1.0);
    }

    #[test]
    fn colours_keep_the_hud_encoding() {
        // 0xRRGGBB in, ABGR out.
        assert_eq!(col(0x9a86ff, 1.0), 0xFFFF_869A);
        assert_eq!(glow(0x9a86ff, 0.0), 0xFF00_0000);
        assert_eq!(mix(0x000000, 0xffffff, 1.0), 0xffffff);
    }

    #[test]
    fn every_moment_of_the_show_paints_inside_the_screen() {
        crate::ui_sounds::mute();
        ui_theme::reset_atlas();
        let atlas = HudAtlas::boot();
        for size in [[2532, 1170], [1280, 720], [720, 1280]] {
            for step in 0..=40 {
                let mut batch = HudBatch::new(size);
                let t = step as f32 * 0.1;
                paint(&atlas, &mut batch, t, 1.0);
                // The black backdrop covers the frame first.
                assert!(batch.vertices[..6].iter().all(|v| v.color == 0xFF00_0000));
                for v in &batch.vertices {
                    assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
                    assert!(v.pos[1] > -batch.height && v.pos[1] < batch.height * 2.0, "t={t}");
                }
                assert_eq!(batch.blends.len(), usize::from(t > 0.15), "t={t}");
            }
        }
    }

    #[test]
    fn the_preference_picks_the_intro_and_ios_defaults_to_it() {
        let dir = std::env::temp_dir().join(format!("horizon-intro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(wanted(&dir), cfg!(target_os = "ios"));
        std::fs::write(dir.join("horizon.txt"), "startupIntro:on\n").unwrap();
        assert!(wanted(&dir));
        std::fs::write(dir.join("horizon.txt"), "startupIntro:off\n").unwrap();
        assert!(!wanted(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

