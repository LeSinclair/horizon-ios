//! On-screen button hints for controller players, after Java Edition's controller mods:
//! Controllable's hint bar along the bottom of a screen ("Ⓐ Select  Ⓑ Back") and MidnightControls'
//! button indicators beside the hotbar while playing. Horizon's own glyphs (the controller's
//! symbols in its colours, as the prompts over a player's view draw them), no new assets.
//! Off by default on computers (`buttonHints` in horizon-controller.txt), on for iPhone and iPad.
use crate::gamepad::{Button, GlyphStyle};
use crate::hud::{HudAtlas, HudBatch, rgba};

/// One hint: the button and what it does here.
pub type Hint<'a> = (Button, &'a str);

/// Where a row of hints goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Controllable's bar: one line along the bottom of a screen, right-aligned, over a dark
    /// translucent strip.
    ScreenBar,
    /// MidnightControls' indicators: a column in the bottom-right corner while playing, clear of
    /// the hotbar.
    GameCorner,
}

const KEY_HEIGHT: f32 = 11.0;
const GAP: f32 = 6.0;

fn key_width(atlas: &HudAtlas, button: Button, style: GlyphStyle) -> f32 {
    HudBatch::text_width(atlas, button.label(style)).ceil() + 4.0
}

/// One key: a dark rounded-looking pill with a light edge and the controller's symbol in its
/// colour (the same key the splitscreen profiles and prompts draw). Returns its width.
fn draw_key(batch: &mut HudBatch, atlas: &HudAtlas, button: Button, style: GlyphStyle, x: f32, y: f32) -> f32 {
    let w = key_width(atlas, button, style);
    let [r, g, b] = button.color(style);
    batch.fill(atlas, x - 1.0, y - 2.0, w + 2.0, KEY_HEIGHT + 2.0, rgba(170, 170, 170, 220));
    batch.fill(atlas, x, y - 1.0, w, KEY_HEIGHT, rgba(40, 40, 40, 255));
    batch.text(atlas, button.label(style), x + 2.0, y + 1.0, rgba(r, g, b, 255), false);
    w
}

/// The width of one hint (key, space, label).
fn hint_width(atlas: &HudAtlas, (button, label): Hint, style: GlyphStyle) -> f32 {
    key_width(atlas, button, style) + 4.0 + HudBatch::text_width(atlas, label).ceil()
}

/// Draws `hints` at `place`, inside the GUI (which already keeps to a phone's safe area).
pub fn draw(batch: &mut HudBatch, atlas: &HudAtlas, style: GlyphStyle, hints: &[Hint], place: Place) {
    if hints.is_empty() {
        return;
    }
    match place {
        Place::ScreenBar => {
            let total = hints.iter().map(|&h| hint_width(atlas, h, style)).sum::<f32>()
                + GAP * (hints.len() - 1) as f32;
            let y = batch.height - KEY_HEIGHT - 4.0;
            let mut x = (batch.width - total - 6.0).floor().max(4.0);
            batch.fill(atlas, 0.0, y - 4.0, batch.width, KEY_HEIGHT + 7.0, rgba(0, 0, 0, 110));
            for &(button, label) in hints {
                x += draw_key(batch, atlas, button, style, x, y) + 4.0;
                x += batch.text(atlas, label, x, y + 1.0, rgba(255, 255, 255, 255), true).ceil() + GAP;
            }
        }
        Place::GameCorner => {
            let widest = hints.iter().map(|&h| hint_width(atlas, h, style)).fold(0.0, f32::max);
            let x = (batch.width - widest - 6.0).floor();
            let mut y = batch.height - (KEY_HEIGHT + 4.0) * hints.len() as f32 - 4.0;
            for &(button, label) in hints {
                let kx = x + widest - hint_width(atlas, (button, label), style);
                let w = draw_key(batch, atlas, button, style, kx, y);
                batch.text(atlas, label, kx + w + 4.0, y + 1.0, rgba(255, 255, 255, 230), true);
                y += KEY_HEIGHT + 4.0;
            }
        }
    }
}
