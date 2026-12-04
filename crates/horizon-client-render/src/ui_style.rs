//! UI Style (Options › Horizon): how every menu's widgets look, apart from the in-game touch
//! buttons (their own Button Style). Minecraft draws vanilla's sprites; Horizon flat dark plates
//! with the violet accent; iPhone a redesign for phones: pill buttons on frosted glass, iOS
//! sliders with a filled track and a knob, rounded fields and cards on a deep violet gradient.
//!
//! The menus keep vanilla's layout: the widget sprites (`gui/sprites/widget/...`, tooltips) and
//! the backgrounds are drawn in the style wherever a screen asks for them, so every screen
//! (mods' included) follows.
use crate::hud::{HudAtlas, HudBatch, rgba};
use horizon_theme::DARK as P;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiStyle {
    #[default]
    Minecraft,
    Horizon,
    Iphone,
}

impl UiStyle {
    pub const ALL: [UiStyle; 3] = [UiStyle::Minecraft, UiStyle::Horizon, UiStyle::Iphone];

    pub fn key(self) -> &'static str {
        match self {
            UiStyle::Minecraft => "minecraft",
            UiStyle::Horizon => "horizon",
            UiStyle::Iphone => "iphone",
        }
    }

    pub fn from_key(key: &str) -> Option<UiStyle> {
        UiStyle::ALL.into_iter().find(|s| s.key() == key)
    }

    pub fn next(self) -> UiStyle {
        UiStyle::ALL[(self as usize + 1) % UiStyle::ALL.len()]
    }
}

static STYLE: AtomicU8 = AtomicU8::new(0);

/// The style every menu draws in from now on.
pub fn set(style: UiStyle) {
    STYLE.store(style as u8, Ordering::Relaxed);
}

pub fn get() -> UiStyle {
    UiStyle::ALL[usize::from(STYLE.load(Ordering::Relaxed)).min(2)]
}

/// `0xRRGGBB` at alpha `a`, faded by the tint's alpha (a screen fading its widgets in).
fn hex(c: u32, a: u8, tint: u32) -> u32 {
    let a = (u32::from(a) * (tint >> 24) / 255) as u8;
    rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, a)
}

/// The iPhone style's frosted glass: a dark violet-grey that keeps white text readable over a
/// bright panorama or world.
const DARK_GLASS: u32 = 0x17151f;

/// White at alpha `a` (glass), faded by the tint.
fn glass(a: u8, tint: u32) -> u32 {
    hex(0xffffff, a, tint)
}

/// A rectangle with rounded corners of radius `r`: three bands and four quarter circles, none
/// overlapping (a translucent colour stays even).
pub fn rounded(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    [x, y, w, h]: [f32; 4],
    r: f32,
    colour: u32,
) {
    if w <= 0.0 || h <= 0.0 || colour >> 24 == 0 {
        return;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    batch.fill(atlas, x + r, y, w - 2.0 * r, h, colour);
    if r <= 0.0 {
        return;
    }
    batch.fill(atlas, x, y + r, r, h - 2.0 * r, colour);
    batch.fill(atlas, x + w - r, y + r, r, h - 2.0 * r, colour);
    let steps = if r > 6.0 { 8 } else { 5 };
    let quarter = |batch: &mut HudBatch, c: (f32, f32), start: f32| {
        let point = |i: usize| {
            let a = start + i as f32 / steps as f32 * std::f32::consts::FRAC_PI_2;
            [c.0 + r * a.cos(), c.1 + r * a.sin()]
        };
        for i in 0..steps {
            let (p, q) = (point(i), point(i + 1));
            batch.fill_quad(atlas, [[c.0, c.1], p, q, q], colour);
        }
    };
    use std::f32::consts::PI;
    quarter(batch, (x + r, y + r), PI);
    quarter(batch, (x + w - r, y + r), 1.5 * PI);
    quarter(batch, (x + w - r, y + h - r), 0.0);
    quarter(batch, (x + r, y + h - r), 0.5 * PI);
}

/// A rounded plate with a 1 px edge.
fn plate(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    [x, y, w, h]: [f32; 4],
    r: f32,
    edge: u32,
    fill: u32,
) {
    rounded(batch, atlas, [x, y, w, h], r, edge);
    rounded(
        batch,
        atlas,
        [x + 1.0, y + 1.0, w - 2.0, h - 2.0],
        (r - 1.0).max(0.0),
        fill,
    );
}

/// The pill radius for a widget `h` high.
fn pill(h: f32) -> f32 {
    (h / 2.0).min(12.0)
}

/// Draws `sprite` (a full atlas name) in the UI Style over `rect`; false: not a sprite the style
/// replaces (or the style is Minecraft's), so the caller draws the sprite.
pub fn widget(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    sprite: &str,
    rect: [f32; 4],
    tint: u32,
) -> bool {
    let style = get();
    if style == UiStyle::Minecraft {
        return false;
    }
    let Some(name) = sprite
        .strip_prefix("gui/sprites/")
        .or_else(|| sprite.strip_prefix("minecraft:gui/sprites/"))
    else {
        return false;
    };
    let h = rect[3];
    let iphone = style == UiStyle::Iphone;
    match name {
        "widget/button" | "widget/button_highlighted" | "widget/button_disabled" => {
            let state = match name {
                "widget/button_disabled" => 0,
                "widget/button" => 1,
                _ => 2,
            };
            if iphone {
                let (edge, fill) = match state {
                    0 => (glass(28, tint), hex(DARK_GLASS, 95, tint)),
                    1 => (glass(70, tint), hex(DARK_GLASS, 165, tint)),
                    _ => (hex(0xc4b8ff, 255, tint), hex(P.accent, 240, tint)),
                };
                plate(batch, atlas, rect, pill(h), edge, fill);
                // The glass catches the light along its top.
                if state == 1 {
                    let r = pill(h);
                    batch.fill(
                        atlas,
                        rect[0] + r,
                        rect[1] + 1.0,
                        rect[2] - 2.0 * r,
                        1.0,
                        glass(40, tint),
                    );
                }
            } else {
                let (edge, fill) = match state {
                    0 => (hex(P.rule, 255, tint), hex(P.surface, 235, tint)),
                    1 => (hex(0x34374a, 255, tint), hex(P.plate, 240, tint)),
                    _ => (hex(P.accent, 255, tint), hex(0x2c2748, 245, tint)),
                };
                plate(batch, atlas, rect, 3.0, edge, fill);
            }
        }
        "widget/slider" | "widget/slider_highlighted" => {
            let lit = name.ends_with("highlighted");
            if iphone {
                let edge = if lit {
                    hex(P.accent, 255, tint)
                } else {
                    glass(70, tint)
                };
                plate(
                    batch,
                    atlas,
                    rect,
                    pill(h),
                    edge,
                    hex(DARK_GLASS, 165, tint),
                );
            } else {
                let edge = if lit {
                    hex(P.accent, 255, tint)
                } else {
                    hex(P.rule, 255, tint)
                };
                plate(batch, atlas, rect, 3.0, edge, hex(P.surface, 240, tint));
            }
        }
        "widget/slider_handle" | "widget/slider_handle_highlighted" => {
            let lit = name.ends_with("highlighted");
            if iphone {
                let fill = if lit {
                    hex(0xffffff, 255, tint)
                } else {
                    hex(0xe8e6f2, 245, tint)
                };
                rounded(
                    batch,
                    atlas,
                    [rect[0], rect[1] + 1.0, rect[2], h - 2.0],
                    rect[2] / 2.0,
                    fill,
                );
            } else {
                let fill = if lit {
                    hex(P.ink, 255, tint)
                } else {
                    hex(P.accent, 255, tint)
                };
                rounded(
                    batch,
                    atlas,
                    [rect[0] + 1.0, rect[1] + 2.0, rect[2] - 2.0, h - 4.0],
                    2.0,
                    fill,
                );
            }
        }
        "widget/text_field" | "widget/text_field_highlighted" => {
            let lit = name.ends_with("highlighted");
            let (r, idle, fill) = if iphone {
                (
                    6.0_f32.min(h / 2.0),
                    glass(60, tint),
                    hex(DARK_GLASS, 200, tint),
                )
            } else {
                (2.0, hex(P.rule, 255, tint), hex(P.page, 245, tint))
            };
            let edge = if lit { hex(P.accent, 255, tint) } else { idle };
            plate(batch, atlas, rect, r, edge, fill);
        }
        "widget/scroller_background" => {
            if !iphone {
                rounded(batch, atlas, rect, 3.0, hex(P.surface, 200, tint));
            }
        }
        "widget/scroller" => {
            if iphone {
                // iOS's thin scroll indicator.
                let [x, y, w, h] = rect;
                rounded(
                    batch,
                    atlas,
                    [x + w / 2.0 - 1.5, y + 1.0, 3.0, h - 2.0],
                    1.5,
                    glass(130, tint),
                );
            } else {
                rounded(batch, atlas, rect, 3.0, hex(P.muted, 230, tint));
            }
        }
        "tooltip/background" => {
            // The sprite has a 9 px margin around the tooltip's own box.
            let [x, y, w, h] = rect;
            let inner = [x + 8.0, y + 8.0, w - 16.0, h - 16.0];
            if iphone {
                plate(
                    batch,
                    atlas,
                    inner,
                    7.0,
                    glass(46, tint),
                    hex(0x1c1b24, 240, tint),
                );
            } else {
                plate(
                    batch,
                    atlas,
                    inner,
                    3.0,
                    hex(P.accent, 170, tint),
                    hex(P.page, 242, tint),
                );
            }
        }
        "tooltip/frame" => {}
        _ => return false,
    }
    true
}

/// A button's label colour in the UI Style; `None`: vanilla's.
pub fn button_text(active: bool, hover: bool) -> Option<u32> {
    match get() {
        UiStyle::Minecraft => None,
        UiStyle::Horizon => Some(if !active {
            hex(P.muted, 255, u32::MAX)
        } else if hover {
            hex(0xffffff, 255, u32::MAX)
        } else {
            hex(P.ink, 255, u32::MAX)
        }),
        UiStyle::Iphone => Some(if active {
            u32::MAX
        } else {
            glass(110, u32::MAX)
        }),
    }
}

/// The iPhone slider: a glass track filled with the accent up to a white knob. False: the
/// style draws vanilla's track and handle (as sprites, which `widget` may restyle).
pub fn slider(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    [x, y, w, h]: [f32; 4],
    value: f32,
    lit: bool,
) -> bool {
    if get() != UiStyle::Iphone {
        return false;
    }
    let tint = u32::MAX;
    let edge = if lit {
        hex(0xc4b8ff, 255, tint)
    } else {
        glass(70, tint)
    };
    plate(
        batch,
        atlas,
        [x, y, w, h],
        pill(h),
        edge,
        hex(DARK_GLASS, 165, tint),
    );
    // The fill runs to a slim white knob at its end, so the label over it stays readable.
    let knob_w = 4.0;
    let inner = w - 2.0 - knob_w - 4.0;
    let knob_x = x + 3.0 + (value.clamp(0.0, 1.0) * inner).floor();
    let r = pill(h) - 1.0;
    rounded(
        batch,
        atlas,
        [x + 1.0, y + 1.0, knob_x + knob_w + 2.0 - x - 1.0, h - 2.0],
        r,
        hex(P.accent, 200, tint),
    );
    let knob = if lit {
        hex(0xffffff, 255, tint)
    } else {
        hex(0xf2f0fa, 235, tint)
    };
    rounded(
        batch,
        atlas,
        [knob_x, y + 4.0, knob_w, h - 8.0],
        knob_w / 2.0,
        knob,
    );
    true
}

/// `Screen.renderMenuBackground` in the style; false: vanilla's.
pub fn menu_background(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    [x, y, w, h]: [f32; 4],
    in_world: bool,
) -> bool {
    let tint = u32::MAX;
    let (top, bottom) = match (get(), in_world) {
        (UiStyle::Minecraft, _) => return false,
        (UiStyle::Horizon, false) => (hex(0x14131d, 255, tint), hex(P.page, 255, tint)),
        (UiStyle::Horizon, true) => (hex(P.page, 175, tint), hex(P.page, 200, tint)),
        (UiStyle::Iphone, false) => (hex(0x2a1f4a, 255, tint), hex(0x09090d, 255, tint)),
        (UiStyle::Iphone, true) => (hex(0x1d1636, 150, tint), hex(0x050508, 190, tint)),
    };
    batch.fill_shaded(
        atlas,
        [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        [top, top, bottom, bottom],
    );
    true
}

/// A list screen's background between its separators; false: vanilla's.
pub fn list_background(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    [x, y, w, h]: [f32; 4],
    in_world: bool,
) -> bool {
    let tint = u32::MAX;
    match get() {
        UiStyle::Minecraft => return false,
        UiStyle::Horizon => {
            batch.fill(
                atlas,
                x,
                y,
                w,
                h,
                hex(P.plate_soft, if in_world { 150 } else { 255 }, tint),
            );
        }
        // A grouped card, inset from the edges as iOS's settings are.
        UiStyle::Iphone => {
            let inset = (w * 0.03).clamp(4.0, 16.0);
            rounded(
                batch,
                atlas,
                [x + inset, y + 2.0, w - 2.0 * inset, h - 4.0],
                10.0,
                glass(16, tint),
            );
        }
    }
    true
}

/// The rules under a list screen's header and over its footer; false: vanilla's.
pub fn separators(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    header_bottom: f32,
    footer_top: f32,
) -> bool {
    let colour = match get() {
        UiStyle::Minecraft => return false,
        UiStyle::Horizon => hex(0x34374a, 255, u32::MAX),
        UiStyle::Iphone => glass(30, u32::MAX),
    };
    let w = batch.width;
    batch.fill(atlas, 0.0, header_bottom - 1.0, w, 1.0, colour);
    batch.fill(atlas, 0.0, footer_top, w, 1.0, colour);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_round_trip_and_cycle() {
        for s in UiStyle::ALL {
            assert_eq!(UiStyle::from_key(s.key()), Some(s));
        }
        assert_eq!(UiStyle::Iphone.next(), UiStyle::Minecraft);
        assert_eq!(UiStyle::from_key("nope"), None);
    }

    #[test]
    fn the_tint_fades_the_style_colours() {
        assert_eq!(hex(0x102030, 255, u32::MAX), rgba(0x10, 0x20, 0x30, 255));
        assert_eq!(hex(0x102030, 255, rgba(255, 255, 255, 0)) >> 24, 0);
        assert_eq!(hex(0x102030, 200, rgba(255, 255, 255, 128)) >> 24, 100);
    }
}
