// Animated Menus (native mod `animated_menus`): motion for the menus and the HUD, the vanilla
// sprites kept.
//
// Menus: `after_frame` takes the frame's labelled widgets (widgets::record_as) and
// moves the quads drawn inside each one: a staggered slide-in when it first shows (from the left
// for the left column, from the right on the right, up from below in the middle) and a small grow
// under the cursor. Only what's drawn moves: clicks use the real places, which the slide reaches
// in a third of a second.
//
// HUD: `hotbar`, `experience` and `health` rework hud_layout's draw lists (the hotbar selection
// glides, the XP bar eases and shines, lost hearts and food fade out, gained ones pop in).

use crate::hud::HudBatch;
use crate::hud_layout::{GuiDraw, PoseOp};
use crate::widgets::Kind;
use std::borrow::Cow;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::time::Instant;

/// The left edge of the title's and the pause menu's column.
pub fn column_x(w: f32) -> f32 {
    (w / 2.0 - 100.0).floor().max(10.0)
}

/// The pause column's top left for `rows` rows of 24 (vertically centred, or at the bottom for
/// Thumb Menus).
pub fn pause_column(w: f32, h: f32, rows: usize, thumb: bool) -> (f32, f32) {
    let tall = rows as f32 * 24.0 - 4.0;
    let y = if thumb {
        (h - 8.0 - tall).floor()
    } else {
        ((h - tall) / 2.0).floor()
    };
    ((w / 2.0 - 102.0).floor().max(10.0), y.max(54.0))
}

fn clock() -> f32 {
    thread_local!(static START: Instant = Instant::now());
    START.with(|s| s.elapsed().as_secs_f32())
}

fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c = 1.4;
    1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
}

fn with_alpha(color: u32, f: f32) -> u32 {
    let a = ((color >> 24) as f32 * f.clamp(0.0, 1.0)).round() as u32;
    (color & 0x00FF_FFFF) | (a << 24)
}

// ---------------------------------------------------------------- menus

const SLIDE: f32 = 0.34;
const STAGGER: f32 = 0.035;

struct Noted {
    key: u64,
    rect: [f32; 4],
    kind: Kind,
}

struct Known {
    key: u64,
    appear: f32,
    hover: f32,
}

#[derive(Default)]
struct Menus {
    frame: Vec<Noted>,
    known: Vec<Known>,
    last: f32,
}

thread_local!(static MENUS: RefCell<Menus> = RefCell::new(Menus::default()));

/// A widget recorded this frame. Its key leaves out the height on the screen (a scrolled list's
/// rows don't slide in again) and a toggle's value ("Fullscreen: ON").
fn note(label: &str, rect: [f32; 4], kind: Kind) {
    if matches!(kind, Kind::Field | Kind::Slot) || rect[2] <= 0.0 || rect[3] <= 0.0 {
        return;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    label.split(':').next().unwrap_or("").trim().hash(&mut hash);
    (rect[0].round() as i32, rect[2].round() as i32).hash(&mut hash);
    std::mem::discriminant(&kind).hash(&mut hash);
    let key = hash.finish();
    MENUS.with_borrow_mut(|m| {
        if m.frame.len() < 256 {
            m.frame.push(Noted { key, rect, kind });
        }
    });
}

struct Motion {
    rect: [f32; 4],
    dx: f32,
    dy: f32,
    scale: f32,
    fade: f32,
}

/// Moves the quads of the widgets noted since the last frame.
pub fn after_frame(batch: &mut HudBatch, cursor: (f32, f32)) {
    for (label, rect, kind) in crate::widgets::hz_frame_widgets::current() {
        note(&label, rect, kind);
    }
    let now = clock();
    let w = batch.width;
    let motions = MENUS.with_borrow_mut(|m| {
        let frame = std::mem::take(&mut m.frame);
        let dt = (now - m.last).clamp(0.0, 0.1);
        // Back after a while (a world played, the window hidden): everything is new.
        if now - m.last > 0.5 {
            m.known.clear();
        }
        m.last = now;
        let mut known = Vec::with_capacity(frame.len());
        let mut fresh = 0;
        let mut motions = Vec::new();
        for n in &frame {
            let k = match m.known.iter().position(|k| k.key == n.key) {
                Some(i) => m.known.swap_remove(i),
                None => match known.iter().position(|k: &Known| k.key == n.key) {
                    // The same widget twice in a frame (a key's twin): it moves with the first.
                    Some(i) => Known { key: n.key, ..known[i] },
                    None => {
                        let appear = now + STAGGER * (fresh as f32).min(12.0);
                        fresh += 1;
                        Known { key: n.key, appear, hover: 0.0 }
                    }
                },
            };
            let [x, y, rw, rh] = n.rect;
            let inside =
                cursor.0 >= x && cursor.0 < x + rw && cursor.1 >= y && cursor.1 < y + rh;
            let target = if inside && matches!(n.kind, Kind::Button | Kind::Tab(_)) {
                1.0
            } else {
                0.0
            };
            let hover = k.hover + (target - k.hover) * (1.0 - (-dt * 16.0).exp());
            let hover = if (hover - target).abs() < 0.01 { target } else { hover };
            let t = ((now - k.appear) / SLIDE).clamp(0.0, 1.0);
            if t < 1.0 || hover > 0.0 {
                let slide = 1.0 - ease_out_back(t);
                let cx = x + rw / 2.0;
                let left = matches!(n.kind, Kind::Row);
                let (dx, dy) = if left {
                    (-slide * 36.0, 0.0)
                } else if cx > w * 0.75 {
                    (slide * 36.0, 0.0)
                } else {
                    (0.0, slide * 16.0)
                };
                let smooth = hover * hover * (3.0 - 2.0 * hover);
                motions.push(Motion {
                    rect: n.rect,
                    dx,
                    dy,
                    scale: 1.0 + 0.04 * smooth,
                    fade: ease_out(t * 1.6),
                });
            }
            known.push(Known { hover, ..k });
        }
        m.known = known;
        motions
    });
    if motions.is_empty() {
        return;
    }
    // Per widget: whether its own drawing has begun, and whether something drawn after it (a
    // tooltip, a popup) covers it: from then on what lies in it isn't its own.
    let mut began = vec![false; motions.len()];
    let mut covered = vec![false; motions.len()];
    let len = batch.vertices.len() / 6 * 6;
    for quad in batch.vertices[..len].chunks_exact_mut(6) {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for v in quad.iter() {
            x0 = x0.min(v.pos[0]);
            y0 = y0.min(v.pos[1]);
            x1 = x1.max(v.pos[0]);
            y1 = y1.max(v.pos[1]);
        }
        // The smallest widget the quad is in (a text shadow may stick out a pixel).
        let mut best: Option<usize> = None;
        for (i, m) in motions.iter().enumerate() {
            let [x, y, rw, rh] = m.rect;
            let inside =
                x0 >= x - 1.5 && y0 >= y - 1.5 && x1 <= x + rw + 1.5 && y1 <= y + rh + 1.5;
            if inside {
                if !covered[i]
                    && best.is_none_or(|b| {
                        rw * rh < motions[b].rect[2] * motions[b].rect[3]
                    })
                {
                    best = Some(i);
                }
            } else if began[i] && x0 < x + rw && x1 > x && y0 < y + rh && y1 > y {
                covered[i] = true;
            }
        }
        let Some(i) = best else {
            continue;
        };
        began[i] = true;
        let m = &motions[i];
        let (cx, cy) = (m.rect[0] + m.rect[2] / 2.0, m.rect[1] + m.rect[3] / 2.0);
        for v in quad.iter_mut() {
            v.pos[0] = cx + (v.pos[0] - cx) * m.scale + m.dx;
            v.pos[1] = cy + (v.pos[1] - cy) * m.scale + m.dy;
            if m.fade < 1.0 {
                v.color = with_alpha(v.color, m.fade);
            }
        }
    }
}

// ---------------------------------------------------------------- HUD

#[derive(Clone)]
struct Mark {
    sprite: Cow<'static, str>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

struct Ghost {
    mark: Mark,
    born: f32,
    gain: bool,
}

#[derive(Default)]
struct Hud {
    selection: Option<f32>,
    xp: Option<f32>,
    xp_target: f32,
    shine: f32,
    marks: Vec<Mark>,
    ghosts: Vec<Ghost>,
    last: [f32; 3],
}

thread_local!(static HUD: RefCell<Hud> = RefCell::new(Hud::default()));

/// The time since this part of the HUD was last drawn, and now.
fn tick(part: usize) -> (f32, f32) {
    let now = clock();
    HUD.with_borrow_mut(|h| {
        let dt = now - h.last[part];
        h.last[part] = now;
        (dt, now)
    })
}

/// The hotbar: the selection glides to the slot instead of jumping.
pub fn hotbar(mut draws: Vec<GuiDraw>) -> Vec<GuiDraw> {
    let (dt, _) = tick(0);
    let Some(i) = draws.iter().position(
        |d| matches!(d, GuiDraw::Sprite { sprite, .. } if sprite == "hud/hotbar_selection"),
    ) else {
        return draws;
    };
    let GuiDraw::Sprite { x, .. } = &mut draws[i] else {
        return draws;
    };
    let target = *x as f32;
    let shown = HUD.with_borrow_mut(|h| {
        let from = match h.selection {
            Some(s) if dt < 0.3 && (s - target).abs() < 200.0 => s,
            _ => target,
        };
        let mut s = from + (target - from) * (1.0 - (-dt.min(0.1) * 22.0).exp());
        if (s - target).abs() < 0.05 {
            s = target;
        }
        h.selection = Some(s);
        s
    });
    if shown == target {
        return draws;
    }
    *x = shown.floor() as i32;
    let frac = shown - shown.floor();
    draws.insert(i + 1, GuiDraw::Pop);
    draws.insert(i, GuiDraw::Push(vec![PoseOp::Translate(frac, 0.0)]));
    draws
}

/// The XP bar: the fill eases to the progress, and a shine runs along it now and then (and at
/// once when XP comes in).
pub fn experience(mut draws: Vec<GuiDraw>, progress: f32) -> Vec<GuiDraw> {
    let (dt, now) = tick(1);
    let Some(bg) = draws.iter().position(|d| {
        matches!(d, GuiDraw::Sprite { sprite, .. } if sprite == "hud/experience_bar_background")
    }) else {
        return draws;
    };
    let GuiDraw::Sprite { x: left, y: top, .. } = draws[bg] else {
        return draws;
    };
    let target = progress.clamp(0.0, 1.0) * 183.0;
    let (shown, shine) = HUD.with_borrow_mut(|h| {
        let from = match h.xp {
            // A level up starts the bar again: no draining back.
            Some(s) if dt < 0.3 && target >= s - 1.0 => s,
            _ => target,
        };
        if target > h.xp_target + 0.5 && dt < 0.3 {
            h.shine = now;
        }
        h.xp_target = target;
        let mut s = from + (target - from) * (1.0 - (-dt.min(0.1) * 6.0).exp());
        if (s - target).abs() < 0.3 {
            s = target;
        }
        h.xp = Some(s);
        // Every 6 s otherwise.
        if now - h.shine > 6.0 {
            h.shine = now;
        }
        (s, (now - h.shine) / 0.9)
    });
    let filled = shown as i32;
    let at = draws.iter().position(|d| {
        matches!(d, GuiDraw::Sprite { sprite, .. } if sprite == "hud/experience_bar_progress")
    });
    match at {
        Some(i) => {
            if let GuiDraw::Sprite { w, .. } = &mut draws[i] {
                *w = filled.max(1);
            }
        }
        None if filled > 0 => draws.insert(
            bg + 1,
            GuiDraw::Sprite {
                sprite: Cow::Borrowed("hud/experience_bar_progress"),
                x: left,
                y: top,
                w: filled,
                h: 5,
                region: Some([182, 5, 0, 0]),
                color: 0xFFFF_FFFF,
                blend: crate::hud_layout::Blend::Textured,
            },
        ),
        None => {}
    }
    if filled > 2 && (0.0..1.0).contains(&shine) {
        let head = left + (shine * (filled + 6) as f32) as i32 - 3;
        let after = at.map_or(bg + 2, |i| i + 1).min(draws.len());
        let mut band = Vec::new();
        for (dx, a) in [(0, 0x50u32), (1, 0xB0), (2, 0xB0), (3, 0x50)] {
            let x = head + dx;
            if x >= left && x < left + filled {
                band.push(crate::hud_layout::fill(x, top + 1, x + 1, top + 4, a << 24 | 0xFF_FFFF));
            }
        }
        draws.splice(after..after, band);
    }
    draws
}

fn tracked(sprite: &str) -> bool {
    (sprite.starts_with("hud/heart/")
        && !sprite.contains("container")
        && !sprite.contains("vehicle"))
        || (sprite.starts_with("hud/food_") && !sprite.contains("empty"))
}

/// Hearts and food: a full or half one that goes fades and drops away, a new one pops in.
pub fn health(mut draws: Vec<GuiDraw>) -> Vec<GuiDraw> {
    const LIFE: f32 = 0.45;
    const POP: f32 = 0.22;
    let (dt, now) = tick(2);
    let marks: Vec<Mark> = draws
        .iter()
        .filter_map(|d| match d {
            GuiDraw::Sprite { sprite, x, y, w, h, region: None, .. } if tracked(sprite) => {
                Some(Mark { sprite: sprite.clone(), x: *x, y: *y, w: *w, h: *h })
            }
            _ => None,
        })
        .collect();
    let same = |a: &Mark, b: &Mark| a.x == b.x && (a.y - b.y).abs() <= 3;
    // The damage blink swaps a sprite for its white twin: the same heart.
    let kind = |m: &Mark| m.sprite.replace("_blinking", "");
    let ghosts = HUD.with_borrow_mut(|h| {
        if dt > 0.3 {
            h.ghosts.clear();
        } else {
            // Gone, or a full one turned half: its old sprite fades out.
            for old in &h.marks {
                let now_there = marks.iter().find(|m| same(m, old));
                if now_there.is_none_or(|m| kind(m) != kind(old) && m.sprite.contains("half")) {
                    h.ghosts.push(Ghost { mark: old.clone(), born: now, gain: false });
                }
            }
            for new in &marks {
                let before = h.marks.iter().find(|m| same(m, new));
                if before.is_none_or(|m| kind(m) != kind(new) && !new.sprite.contains("half")) {
                    h.ghosts.push(Ghost { mark: new.clone(), born: now, gain: true });
                }
            }
        }
        h.ghosts.retain(|g| now - g.born < if g.gain { POP } else { LIFE });
        h.ghosts.truncate(64);
        h.marks = marks;
        h.ghosts
            .iter()
            .map(|g| (g.mark.clone(), (now - g.born) / if g.gain { POP } else { LIFE }, g.gain))
            .collect::<Vec<_>>()
    });
    for (mark, t, gain) in ghosts {
        let (cx, cy) = (mark.x as f32 + mark.w as f32 / 2.0, mark.y as f32 + mark.h as f32 / 2.0);
        if gain {
            // The new one squeezes in over its own draw.
            let Some(i) = draws.iter().position(|d| {
                matches!(d, GuiDraw::Sprite { sprite, x, y, region: None, .. }
                    if *sprite == mark.sprite && *x == mark.x && *y == mark.y)
            }) else {
                continue;
            };
            let s = 0.5 + 0.5 * ease_out_back(t);
            draws.insert(i + 1, GuiDraw::Pop);
            draws.insert(
                i,
                GuiDraw::Push(vec![
                    PoseOp::Translate(cx, cy),
                    PoseOp::Scale(s, s),
                    PoseOp::Translate(-cx, -cy),
                ]),
            );
        } else {
            let s = 1.0 + 0.35 * ease_out(t);
            draws.push(GuiDraw::Push(vec![
                PoseOp::Translate(cx, cy + 4.0 * t * t),
                PoseOp::Scale(s, s),
                PoseOp::Translate(-cx, -cy),
            ]));
            draws.push(GuiDraw::Sprite {
                sprite: mark.sprite,
                x: mark.x,
                y: mark.y,
                w: mark.w,
                h: mark.h,
                region: None,
                color: with_alpha(0xFFFF_FFFF, (1.0 - t) * 0.85),
                blend: crate::hud_layout::Blend::Textured,
            });
            draws.push(GuiDraw::Pop);
        }
    }
    draws
}
