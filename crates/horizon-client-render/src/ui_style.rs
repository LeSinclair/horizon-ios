//! UI Style (Options › Horizon): how every menu's widgets look, apart from the in-game touch
//! buttons (their own Touch Button Style). Minecraft draws vanilla's sprites; the others are
//! Horizon's own looks (`Look`): flat or glass plates, pills or rounded corners, iOS sliders with
//! a filled track, rounded fields, list cards and gradient backgrounds.
//!
//! The menus keep vanilla's layout: the widget sprites (`gui/sprites/widget/...`, tooltips) and
//! the backgrounds are drawn in the style wherever a screen asks for them, so every screen
//! (mods' included) follows.
//!
//! Menu Animations (on by default): buttons ease into their highlight and glow while
//! highlighted, a new screen fades in, the backgrounds drift slowly.
use crate::hud::{HudAtlas, HudBatch, rgba};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiStyle {
    #[default]
    Minecraft,
    Horizon,
    Iphone,
    /// Charcoal, ivory and terracotta.
    Clay,
    /// True black, for OLED screens (an iPhone's: black pixels are off).
    Oled,
    /// Warm glass on a dusk gradient.
    Sunset,
    /// Cool glass on a deep sea gradient.
    Ocean,
    /// After Bedrock Edition's menus: square grey buttons with a dark lip, green when
    /// highlighted, on dark grey.
    Bedrock,
}

impl UiStyle {
    pub const ALL: [UiStyle; 8] = [
        UiStyle::Minecraft,
        UiStyle::Horizon,
        UiStyle::Iphone,
        UiStyle::Clay,
        UiStyle::Oled,
        UiStyle::Sunset,
        UiStyle::Ocean,
        UiStyle::Bedrock,
    ];

    pub fn key(self) -> &'static str {
        match self {
            UiStyle::Minecraft => "minecraft",
            UiStyle::Horizon => "horizon",
            UiStyle::Iphone => "iphone",
            UiStyle::Clay => "clay",
            UiStyle::Oled => "oled",
            UiStyle::Sunset => "sunset",
            UiStyle::Ocean => "ocean",
            UiStyle::Bedrock => "bedrock",
        }
    }

    pub fn from_key(key: &str) -> Option<UiStyle> {
        UiStyle::ALL.into_iter().find(|s| s.key() == key)
    }

    pub fn next(self) -> UiStyle {
        UiStyle::ALL[(self as usize + 1) % UiStyle::ALL.len()]
    }

    fn look(self) -> Option<&'static Look> {
        match self {
            UiStyle::Minecraft => None,
            UiStyle::Horizon => Some(&HORIZON),
            UiStyle::Iphone => Some(&IPHONE),
            UiStyle::Clay => Some(&CLAY),
            UiStyle::Oled => Some(&OLED),
            UiStyle::Sunset => Some(&SUNSET),
            UiStyle::Ocean => Some(&OCEAN),
            UiStyle::Bedrock => Some(&BEDROCK),
        }
    }
}

static STYLE: AtomicU8 = AtomicU8::new(0);
static ANIMATIONS: AtomicBool = AtomicBool::new(true);

/// The style every menu draws in from now on.
pub fn set(style: UiStyle) {
    STYLE.store(style as u8, Ordering::Relaxed);
}

pub fn get() -> UiStyle {
    let i = usize::from(STYLE.load(Ordering::Relaxed));
    UiStyle::ALL[i.min(UiStyle::ALL.len() - 1)]
}

/// Menu Animations on or off.
pub fn set_animations(on: bool) {
    ANIMATIONS.store(on, Ordering::Relaxed);
}

fn animated() -> bool {
    ANIMATIONS.load(Ordering::Relaxed)
}

/// Colours are `0xAARRGGBB`.
#[derive(Clone, Copy)]
struct Pair {
    edge: u32,
    fill: u32,
}

const fn pair(edge: u32, fill: u32) -> Pair {
    Pair { edge, fill }
}

/// One style's shapes and colours.
struct Look {
    /// Corner radius of buttons, sliders and fields; `None`: pills (round ends).
    radius: Option<f32>,
    /// Disabled, normal, highlighted.
    button: [Pair; 3],
    /// A 1 px shine along the top of normal buttons (glass); 0: none.
    shine: u32,
    /// A 2 px darker band along the bottom of buttons (normal, highlighted; Bedrock's raised
    /// buttons); 0: none.
    lip: [u32; 2],
    /// Label colours: disabled, normal, highlighted.
    text: [u32; 3],
    /// A highlighted button glows around its edge (breathing with animations on).
    glow: u32,
    track: Pair,
    /// The slider's fill up to the knob, and the knob.
    slider_fill: u32,
    knob: u32,
    field: Pair,
    /// The edge of a focused field or a highlighted slider.
    focus: u32,
    /// The scroll bar's track (0: none) and thumb; thin: an iOS indicator.
    scroller: (u32, u32, bool),
    tooltip: Pair,
    tooltip_radius: f32,
    /// Background gradient out of a world (top, bottom; the top drifts to `drift` and back
    /// with animations on) and over one.
    background: (u32, u32),
    drift: u32,
    background_in_world: (u32, u32),
    /// A list's background: a card inset from the edges, or a full-width band.
    list: u32,
    list_card: bool,
    separator: u32,
}

const HORIZON: Look = Look {
    radius: Some(3.0),
    button: [
        pair(0xff24262f, 0xeb16181f),
        pair(0xff34374a, 0xf020222c),
        pair(0xff9a86ff, 0xf52c2748),
    ],
    shine: 0,
    lip: [0, 0],
    text: [0xff8b8f9c, 0xffecedf3, 0xffffffff],
    glow: 0x509a86ff,
    track: pair(0xff24262f, 0xf016181f),
    slider_fill: 0xd09a86ff,
    knob: 0xffecedf3,
    field: pair(0xff24262f, 0xf50d0e13),
    focus: 0xff9a86ff,
    scroller: (0xc816181f, 0xe68b8f9c, false),
    tooltip: pair(0xaa9a86ff, 0xf20d0e13),
    tooltip_radius: 3.0,
    background: (0xff14131d, 0xff0d0e13),
    drift: 0xff1c1730,
    background_in_world: (0xaf0d0e13, 0xc80d0e13),
    list: 0xff181a22,
    list_card: false,
    separator: 0xff34374a,
};

const IPHONE: Look = Look {
    radius: None,
    button: [
        pair(0x1cffffff, 0x5f17151f),
        pair(0x46ffffff, 0xa517151f),
        pair(0xffc4b8ff, 0xf09a86ff),
    ],
    shine: 0x28ffffff,
    lip: [0, 0],
    text: [0x6effffff, 0xffffffff, 0xffffffff],
    glow: 0x609a86ff,
    track: pair(0x46ffffff, 0xa517151f),
    slider_fill: 0xc89a86ff,
    knob: 0xfff2f0fa,
    field: pair(0x3cffffff, 0xc817151f),
    focus: 0xffc4b8ff,
    scroller: (0, 0x82ffffff, true),
    tooltip: pair(0x2effffff, 0xf01c1b24),
    tooltip_radius: 7.0,
    background: (0xff2a1f4a, 0xff09090d),
    drift: 0xff1f2550,
    background_in_world: (0x961d1636, 0xbe050508),
    list: 0x10ffffff,
    list_card: true,
    separator: 0x1effffff,
};

const CLAY: Look = Look {
    radius: Some(6.0),
    button: [
        pair(0xff353532, 0xf02b2b29),
        pair(0xff4a4945, 0xf5363633),
        pair(0xffe8957a, 0xf8d97757),
    ],
    shine: 0x14faf9f5,
    lip: [0, 0],
    text: [0xff8f8d86, 0xfffaf9f5, 0xffffffff],
    glow: 0x60d97757,
    track: pair(0xff4a4945, 0xf02b2b29),
    slider_fill: 0xd0d97757,
    knob: 0xfffaf9f5,
    field: pair(0xff4a4945, 0xf51f1f1d),
    focus: 0xffd97757,
    scroller: (0xc82b2b29, 0xe68f8d86, false),
    tooltip: pair(0xaad97757, 0xf2262624),
    tooltip_radius: 6.0,
    background: (0xff302d2a, 0xff1d1d1b),
    drift: 0xff3d2b24,
    background_in_world: (0xaa262624, 0xc81d1d1b),
    list: 0xff2b2b29,
    list_card: true,
    separator: 0xff4a4945,
};

const OLED: Look = Look {
    radius: Some(8.0),
    button: [
        pair(0xff1c1c1e, 0xff000000),
        pair(0xff3a3a3c, 0xff000000),
        pair(0xffffffff, 0xff1c1c1e),
    ],
    shine: 0,
    lip: [0, 0],
    text: [0xff636366, 0xffe5e5ea, 0xffffffff],
    glow: 0x40ffffff,
    track: pair(0xff3a3a3c, 0xff000000),
    slider_fill: 0xff3a3a3c,
    knob: 0xffffffff,
    field: pair(0xff3a3a3c, 0xff000000),
    focus: 0xffffffff,
    scroller: (0, 0xff636366, true),
    tooltip: pair(0xff3a3a3c, 0xff000000),
    tooltip_radius: 8.0,
    background: (0xff000000, 0xff000000),
    drift: 0xff000000,
    background_in_world: (0xd2000000, 0xe6000000),
    list: 0xff000000,
    list_card: false,
    separator: 0xff1c1c1e,
};

const SUNSET: Look = Look {
    radius: None,
    button: [
        pair(0x1cffffff, 0x60241320),
        pair(0x50ffd2b4, 0xa82a1424),
        pair(0xffffc2a3, 0xf0ff7a59),
    ],
    shine: 0x30ffe0cc,
    lip: [0, 0],
    text: [0x70ffffff, 0xfffff4ec, 0xffffffff],
    glow: 0x70ff7a59,
    track: pair(0x50ffd2b4, 0xa82a1424),
    slider_fill: 0xd0ff7a59,
    knob: 0xfffff4ec,
    field: pair(0x40ffd2b4, 0xc8241320),
    focus: 0xffffc2a3,
    scroller: (0, 0x8cffffff, true),
    tooltip: pair(0x50ffd2b4, 0xf0261420),
    tooltip_radius: 7.0,
    background: (0xff5a2340, 0xff120a18),
    drift: 0xff6a3426,
    background_in_world: (0x963a1530, 0xbe0a0610),
    list: 0x12ffffff,
    list_card: true,
    separator: 0x24ffd2b4,
};

const OCEAN: Look = Look {
    radius: Some(9.0),
    button: [
        pair(0x1cffffff, 0x600b1a26),
        pair(0x4a9be8ff, 0xa80d2030),
        pair(0xffa8f0ff, 0xf02bb5d6),
    ],
    shine: 0x30c8f4ff,
    lip: [0, 0],
    text: [0x70ffffff, 0xffeefaff, 0xffffffff],
    glow: 0x702bb5d6,
    track: pair(0x4a9be8ff, 0xa80d2030),
    slider_fill: 0xd02bb5d6,
    knob: 0xffeefaff,
    field: pair(0x409be8ff, 0xc80b1a26),
    focus: 0xffa8f0ff,
    scroller: (0, 0x8cffffff, true),
    tooltip: pair(0x509be8ff, 0xf00a1822),
    tooltip_radius: 7.0,
    background: (0xff0f3a52, 0xff050d14),
    drift: 0xff123d3d,
    background_in_world: (0x960a2a3c, 0xbe03080c),
    list: 0x12ffffff,
    list_card: true,
    separator: 0x249be8ff,
};

const BEDROCK: Look = Look {
    radius: Some(0.0),
    button: [
        pair(0xff1e1e1f, 0xff3a3b3c),
        pair(0xff1e1e1f, 0xff48494a),
        pair(0xff1e1e1f, 0xff3c8527),
    ],
    shine: 0x40ffffff,
    lip: [0xff313233, 0xff1d4d13],
    text: [0xff8c8d90, 0xffffffff, 0xffffffff],
    glow: 0,
    track: pair(0xff1e1e1f, 0xff313233),
    slider_fill: 0xff3c8527,
    knob: 0xffd0d1d4,
    field: pair(0xff1e1e1f, 0xff313233),
    focus: 0xffffffff,
    scroller: (0xff313233, 0xffd0d1d4, false),
    tooltip: pair(0xff1e1e1f, 0xf0313233),
    tooltip_radius: 0.0,
    background: (0xff3a3b3c, 0xff1e1e1f),
    drift: 0xff2e3a2b,
    background_in_world: (0xa01e1e1f, 0xc81e1e1f),
    list: 0xff313233,
    list_card: false,
    separator: 0xff1e1e1f,
};

/// `0xAARRGGBB` as the batch's colour, faded by the tint's alpha (a screen fading its widgets
/// in).
fn argb(c: u32, tint: u32) -> u32 {
    let a = (c >> 24) * (tint >> 24) / 255;
    rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, a as u8)
}

/// `c` with its alpha times `k` (0..1).
fn faded(c: u32, k: f32) -> u32 {
    let a = ((c >> 24) as f32 * k.clamp(0.0, 1.0)).round() as u32;
    (c & 0x00ff_ffff) | a << 24
}

/// Between two `0xAARRGGBB` colours.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

/// Ease-out cubic.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Seconds since the first menu frame, for the pulses and drifts.
fn clock() -> f32 {
    thread_local!(static START: Instant = Instant::now());
    START.with(|s| s.elapsed().as_secs_f32())
}

/// A rectangle with rounded corners of radius `r`: three bands and four quarter circles, none
/// overlapping (a translucent colour stays even). `colour` is the batch's.
pub fn rounded(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], r: f32, colour: u32) {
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

/// A rounded plate with a 1 px edge (`0xAARRGGBB`, faded by the tint).
fn plate(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], r: f32, p: Pair, tint: u32) {
    rounded(batch, atlas, [x, y, w, h], r, argb(p.edge, tint));
    let inner = [x + 1.0, y + 1.0, w - 2.0, h - 2.0];
    rounded(batch, atlas, inner, (r - 1.0).max(0.0), argb(p.fill, tint));
}

fn radius(look: &Look, h: f32) -> f32 {
    look.radius.unwrap_or(12.0).min(h / 2.0)
}

thread_local! {
    /// Each button's highlight easing in and out, by its rectangle: how far along, last seen.
    static HIGHLIGHT: RefCell<(HashMap<[i32; 4], (f32, Instant)>, Option<Instant>)> =
        RefCell::new((HashMap::new(), None));
}

/// How highlighted the button at `rect` is now (0..1), easing toward `on`.
fn highlight(rect: [f32; 4], on: bool) -> f32 {
    if !animated() {
        return if on { 1.0 } else { 0.0 };
    }
    let key = rect.map(|v| v.round() as i32);
    let now = Instant::now();
    HIGHLIGHT.with_borrow_mut(|(map, swept)| {
        // Buttons not drawn for a second are forgotten.
        if swept.is_none_or(|t| now.duration_since(t).as_secs_f32() > 1.0) {
            map.retain(|_, (_, seen)| now.duration_since(*seen).as_secs_f32() < 1.0);
            *swept = Some(now);
        }
        let (k, seen) = map.entry(key).or_insert((if on { 1.0 } else { 0.0 }, now));
        let dt = now.duration_since(*seen).as_secs_f32().min(0.1);
        *seen = now;
        // About 120 ms in, 200 ms out.
        *k = if on { (*k + dt / 0.12).min(1.0) } else { (*k - dt / 0.2).max(0.0) };
        ease(*k)
    })
}

/// Draws `sprite` (a full atlas name) in the UI Style over `rect`; false: not a sprite the style
/// replaces (or the style is Minecraft's), so the caller draws the sprite.
pub fn widget(batch: &mut HudBatch, atlas: &HudAtlas, sprite: &str, rect: [f32; 4], tint: u32) -> bool {
    let Some(look) = get().look() else {
        return false;
    };
    let Some(name) = sprite
        .strip_prefix("gui/sprites/")
        .or_else(|| sprite.strip_prefix("minecraft:gui/sprites/"))
    else {
        return false;
    };
    let [x, y, w, h] = rect;
    let lit = name.ends_with("highlighted");
    match name {
        "widget/button_disabled" => {
            plate(batch, atlas, rect, radius(look, h), look.button[0], tint);
            if look.lip[0] != 0 && h > 6.0 {
                batch.fill(atlas, x + 1.0, y + h - 3.0, w - 2.0, 2.0, argb(look.lip[0], tint));
            }
        }
        "widget/button" | "widget/button_highlighted" => {
            let k = highlight(rect, lit);
            let r = radius(look, h);
            if k > 0.01 {
                // A soft glow around a highlighted button, breathing while it stays.
                let pulse = if animated() { 0.75 + 0.25 * (clock() * 4.0).sin() } else { 1.0 };
                let glow = argb(faded(look.glow, k * pulse), tint);
                rounded(batch, atlas, [x - 2.0, y - 2.0, w + 4.0, h + 4.0], r + 2.0, glow);
            }
            let (a, b) = (look.button[1], look.button[2]);
            let p = pair(mix(a.edge, b.edge, k), mix(a.fill, b.fill, k));
            plate(batch, atlas, rect, r, p, tint);
            if look.lip[0] != 0 && h > 6.0 {
                let lip = argb(mix(look.lip[0], look.lip[1], k), tint);
                batch.fill(atlas, x + 1.0, y + h - 3.0, w - 2.0, 2.0, lip);
            }
            if look.shine != 0 && k < 0.99 {
                // The glass catches the light along its top.
                let shine = argb(faded(look.shine, 1.0 - k), tint);
                batch.fill(atlas, x + r, y + 1.0, w - 2.0 * r, 1.0, shine);
            }
        }
        "widget/slider" | "widget/slider_highlighted" => {
            let mut track = look.track;
            if lit {
                track.edge = look.focus;
            }
            plate(batch, atlas, rect, radius(look, h), track, tint);
        }
        "widget/slider_handle" | "widget/slider_handle_highlighted" => {
            let knob = if lit { look.focus } else { look.knob };
            let inner = [x + w / 2.0 - 2.0, y + 4.0, 4.0, h - 8.0];
            rounded(batch, atlas, inner, 2.0, argb(knob, tint));
        }
        "widget/text_field" | "widget/text_field_highlighted" => {
            let mut field = look.field;
            if lit {
                field.edge = look.focus;
            }
            let r = look.radius.unwrap_or(6.0).min(6.0).min(h / 2.0);
            plate(batch, atlas, rect, r, field, tint);
        }
        "widget/scroller_background" => {
            rounded(batch, atlas, rect, 3.0, argb(look.scroller.0, tint));
        }
        "widget/scroller" => {
            let (_, thumb, thin) = look.scroller;
            // iOS's thin scroll indicator, or a full-width thumb.
            let rect = if thin { [x + w / 2.0 - 1.5, y + 1.0, 3.0, h - 2.0] } else { rect };
            rounded(batch, atlas, rect, rect[2].min(6.0) / 2.0, argb(thumb, tint));
        }
        "tooltip/background" => {
            // The sprite has a margin around the tooltip's own box.
            let inner = [x + 8.0, y + 8.0, w - 16.0, h - 16.0];
            plate(batch, atlas, inner, look.tooltip_radius, look.tooltip, tint);
        }
        "tooltip/frame" => {}
        _ => return false,
    }
    true
}

/// A button's label colour in the UI Style; `None`: vanilla's.
pub fn button_text(active: bool, hover: bool) -> Option<u32> {
    let look = get().look()?;
    let i = match (active, hover) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    };
    Some(argb(look.text[i], u32::MAX))
}

/// The style's slider: its track filled up to a slim knob, so the label over it stays readable.
/// False: vanilla's track and handle.
pub fn slider(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], value: f32, lit: bool) -> bool {
    let Some(look) = get().look() else {
        return false;
    };
    let tint = u32::MAX;
    let mut track = look.track;
    if lit {
        track.edge = look.focus;
    }
    let r = radius(look, h);
    plate(batch, atlas, [x, y, w, h], r, track, tint);
    let knob_w = 4.0;
    let inner = w - 2.0 - knob_w - 4.0;
    let knob_x = x + 3.0 + (value.clamp(0.0, 1.0) * inner).floor();
    let fill = [x + 1.0, y + 1.0, knob_x + knob_w + 2.0 - x - 1.0, h - 2.0];
    rounded(batch, atlas, fill, (r - 1.0).max(0.0), argb(look.slider_fill, tint));
    // A touched knob grows a little.
    let (knob, inset) = if lit { (look.focus, 3.0) } else { (look.knob, 4.0) };
    let knob_rect = [knob_x, y + inset, knob_w, h - 2.0 * inset];
    rounded(batch, atlas, knob_rect, knob_w / 2.0, argb(knob, tint));
    true
}

thread_local! {
    /// This frame's menu background colour, for the screen fade.
    static FRAME_BACKGROUND: Cell<Option<u32>> = const { Cell::new(None) };
}

/// `Screen.renderMenuBackground` in the style; false: vanilla's.
pub fn menu_background(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], in_world: bool) -> bool {
    let Some(look) = get().look() else {
        return false;
    };
    let (mut top, bottom) = if in_world { look.background_in_world } else { look.background };
    if !in_world && animated() {
        // The top of the gradient drifts slowly to the style's second colour and back.
        let t = 0.5 - 0.5 * (clock() * std::f32::consts::TAU / 14.0).cos();
        top = mix(top, look.drift, t);
    }
    FRAME_BACKGROUND.with(|c| c.set(Some(bottom)));
    let (top, bottom) = (argb(top, u32::MAX), argb(bottom, u32::MAX));
    let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    batch.fill_shaded(atlas, corners, [top, top, bottom, bottom]);
    true
}

/// A list screen's background between its separators; false: vanilla's.
pub fn list_background(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], in_world: bool) -> bool {
    let Some(look) = get().look() else {
        return false;
    };
    let colour = argb(if in_world { faded(look.list, 0.6) } else { look.list }, u32::MAX);
    if look.list_card {
        // A grouped card, inset from the edges as iOS's settings are.
        let inset = (w * 0.03).clamp(4.0, 16.0);
        rounded(batch, atlas, [x + inset, y + 2.0, w - 2.0 * inset, h - 4.0], 10.0, colour);
    } else {
        batch.fill(atlas, x, y, w, h, colour);
    }
    true
}

/// The rules under a list screen's header and over its footer; false: vanilla's.
pub fn separators(batch: &mut HudBatch, atlas: &HudAtlas, header_bottom: f32, footer_top: f32) -> bool {
    let Some(look) = get().look() else {
        return false;
    };
    let colour = argb(look.separator, u32::MAX);
    let w = batch.width;
    batch.fill(atlas, 0.0, header_bottom - 1.0, w, 1.0, colour);
    batch.fill(atlas, 0.0, footer_top, w, 1.0, colour);
    true
}

thread_local! {
    /// The screen fade: the last frame's widget labels and when the screen last changed.
    static TRANSITION: RefCell<(Vec<String>, Option<Instant>)> = const { RefCell::new((Vec::new(), None)) };
}

/// How long a new screen takes to fade in, in seconds.
const FADE_IN: f32 = 0.22;

/// A screen whose widgets mostly differ from the last frame's is a new one (a slider's label
/// changing with its value isn't).
fn new_screen(before: &[String], now: &[String]) -> bool {
    if now.is_empty() {
        return false;
    }
    let kept = now.iter().filter(|l| before.contains(l)).count();
    kept * 2 < now.len().max(before.len())
}

/// Over everything at the end of a frame: a screen that just opened fades in from the style's
/// background. `labels`: the widgets the last frame drew.
pub fn draw_transition(batch: &mut HudBatch, atlas: &HudAtlas, labels: Vec<String>) {
    let background = FRAME_BACKGROUND.with(Cell::take);
    let now = Instant::now();
    let started = TRANSITION.with_borrow_mut(|(before, started)| {
        if new_screen(before, &labels) {
            *started = Some(now);
        }
        *before = labels;
        *started
    });
    let (Some(colour), Some(started), true) = (background, started, animated()) else {
        return;
    };
    let t = now.duration_since(started).as_secs_f32() / FADE_IN;
    if t >= 1.0 {
        return;
    }
    let cover = faded(colour | 0xff00_0000, 0.85 * (1.0 - ease(t)));
    batch.fill(atlas, 0.0, 0.0, batch.width, batch.height, argb(cover, u32::MAX));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_round_trip_and_cycle() {
        for s in UiStyle::ALL {
            assert_eq!(UiStyle::from_key(s.key()), Some(s));
            assert_eq!(s.look().is_none(), s == UiStyle::Minecraft);
        }
        assert_eq!(UiStyle::Bedrock.next(), UiStyle::Minecraft);
        assert_eq!(UiStyle::from_key("nope"), None);
    }

    #[test]
    fn colours_fade_and_mix() {
        assert_eq!(argb(0xff102030, u32::MAX), rgba(0x10, 0x20, 0x30, 255));
        assert_eq!(argb(0xff102030, rgba(255, 255, 255, 0)) >> 24, 0);
        assert_eq!(argb(0xc8102030, rgba(255, 255, 255, 128)) >> 24, 100);
        assert_eq!(mix(0xff000000, 0xffffffff, 0.5), 0xff808080);
        assert_eq!(faded(0xff123456, 0.5), 0x80123456);
    }

    #[test]
    fn a_screen_with_mostly_new_widgets_is_new() {
        let s = |v: &[&str]| v.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        assert!(new_screen(&s(&["A", "B"]), &s(&["C", "D", "E"])));
        assert!(!new_screen(&s(&["A", "B", "FOV: 70"]), &s(&["A", "B", "FOV: 71"])));
        assert!(!new_screen(&s(&["A"]), &[]));
        assert!(new_screen(&[], &s(&["Back to Game"])));
    }

    #[test]
    fn a_highlight_eases_in() {
        set_animations(true);
        let rect = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(highlight(rect, false), 0.0);
        let k = highlight(rect, true);
        assert!(k < 0.5, "{k}");
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(highlight(rect, true) > 0.9);
    }
}
