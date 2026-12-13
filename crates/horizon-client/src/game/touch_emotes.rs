//! The emote wheel (touch controls): a round button left of Chat opens a wheel of eight quick
//! chat lines. A tap on a slice sends it (a `/` line runs as a command), a hold on a slice
//! (over half a second) replaces it with the last line sent in chat, a tap in the middle or
//! outside closes the wheel. The lines are kept per instance in horizon.txt (`touchEmotes`,
//! separated by `;`).
use super::{Game, Screen};
use horizon_client::hud::{HudBatch, rgba};
use horizon_client::text::Text;
use horizon_client::touch::Control;
use std::time::{Duration, Instant};

const PREFERENCE: &str = "touchEmotes";
const SLICES: usize = 8;
const DEFAULTS: [&str; SLICES] = [
    "Hi!", "gg", "brb", "lol", "Follow me!", "Help!", "Thanks!", "o/",
];
/// A hold this long on a slice sets it instead of sending it.
const HOLD: Duration = Duration::from_millis(600);

#[derive(Default)]
pub(super) struct EmoteTouch {
    pub(super) open: bool,
    lines: Option<Vec<String>>,
    /// The finger on a slice, which slice, and since when.
    pressing: Option<(u64, usize, Instant)>,
}

impl Game<'_> {
    fn emote_lines(&mut self) -> Vec<String> {
        if self.touch.emotes.lines.is_none() {
            let dir = Self::options_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let mut lines: Vec<String> = horizon_client::ui_theme::preference(&dir, PREFERENCE)
                .map(|v| v.split(';').map(str::to_owned).collect())
                .unwrap_or_default();
            lines.resize(SLICES, String::new());
            for (line, default) in lines.iter_mut().zip(DEFAULTS) {
                if line.trim().is_empty() {
                    *line = default.to_owned();
                }
            }
            self.touch.emotes.lines = Some(lines);
        }
        self.touch.emotes.lines.clone().unwrap_or_default()
    }

    fn set_emote(&mut self, slice: usize, text: &str) {
        let mut lines = self.emote_lines();
        // `;` separates the lines in horizon.txt.
        lines[slice] = text.replace(';', ",");
        let dir = Self::options_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
        horizon_client::ui_theme::set_preference(&dir, PREFERENCE, Some(&lines.join(";")));
        self.touch.emotes.lines = Some(lines);
    }

    fn emotes_shown(&self) -> bool {
        self.title.is_none() && self.player.is_some() && self.screen == Screen::Playing
    }

    /// The Emote button: left of Chat in the top row, its size.
    fn emote_button(&self, batch: &HudBatch) -> Option<[f32; 4]> {
        let layout = self.touch_layout(batch);
        let chat = layout
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Chat)
            .map(|(_, a)| a)?;
        let s = chat.h;
        Some([chat.x - 4.0 - s, chat.y, s, s])
    }

    /// The wheel's centre and radius.
    fn emote_wheel(batch: &HudBatch) -> ((f32, f32), f32) {
        let r = (batch.width.min(batch.height) * 0.36).min(110.0);
        ((batch.width / 2.0, batch.height / 2.0), r)
    }

    /// The slice under `at`, or `None` in the middle or outside.
    fn emote_slice(batch: &HudBatch, at: (f32, f32)) -> Option<usize> {
        let (c, r) = Self::emote_wheel(batch);
        let (dx, dy) = (at.0 - c.0, at.1 - c.1);
        let d = dx.hypot(dy);
        if d < r * 0.3 || d > r * 1.15 {
            return None;
        }
        // Slice 0 at the top, clockwise.
        let a = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
        let step = std::f32::consts::TAU / SLICES as f32;
        Some(((a + step / 2.0) / step) as usize % SLICES)
    }

    /// A finger lands while playing: the Emote button or the open wheel take it.
    pub(super) fn emote_touch_down(&mut self, batch: &HudBatch, finger: u64, at: (f32, f32)) -> bool {
        if !self.emotes_shown() {
            self.touch.emotes.open = false;
            return false;
        }
        if self.touch.emotes.open {
            match Self::emote_slice(batch, at) {
                Some(slice) => self.touch.emotes.pressing = Some((finger, slice, Instant::now())),
                None => self.touch.emotes.open = false,
            }
            return true;
        }
        let Some([x, y, w, h]) = self.emote_button(batch) else {
            return false;
        };
        if at.0 >= x - 2.0 && at.0 < x + w + 2.0 && at.1 >= y - 2.0 && at.1 < y + h + 2.0 {
            self.touch.emotes.open = true;
            self.touch.emotes.pressing = None;
            return true;
        }
        false
    }

    /// A finger lifts: a slice's tap sends it, a hold sets it to the last line sent.
    pub(super) fn emote_touch_up(&mut self, finger: u64, cancelled: bool) -> bool {
        let Some((f, slice, since)) = self.touch.emotes.pressing else {
            return false;
        };
        if f != finger {
            return false;
        }
        self.touch.emotes.pressing = None;
        if cancelled {
            return true;
        }
        if since.elapsed() >= HOLD {
            let Some(last) = self.ui.chat.recent.last().cloned() else {
                self.phone_notice("Emote wheel", "Send a chat line first, then hold a slice");
                return true;
            };
            self.set_emote(slice, &last);
            self.phone_notice("Emote set", &last);
            return true;
        }
        let line = self.emote_lines()[slice].clone();
        self.touch.emotes.open = false;
        self.handle_chat_input(&line);
        true
    }

    /// The Emote button and, when open, the wheel with its lines.
    pub(super) fn draw_emotes(&mut self, batch: &mut HudBatch) {
        if !self.emotes_shown() || self.pad_in_menu() {
            return;
        }
        let lines = self.emote_lines();
        let opacity = (self.settings.controller.touch_opacity * 2.0).clamp(0.05, 2.0);
        let alpha = |a: u8| (f32::from(a) * opacity).min(255.0) as u8;
        let atlas = &self.gui.atlas;
        if let Some([x, y, w, h]) = self.emote_button(batch) {
            let c = (x + w / 2.0, y + h / 2.0);
            let r = w.min(h) / 2.0;
            super::touch::disc_at(batch, atlas, c, r, rgba(0, 0, 0, alpha(90)));
            super::touch::ring_at(batch, atlas, c, r, 1.0, rgba(255, 255, 255, alpha(110)));
            // A smile: two eyes and a mouth.
            let ink = rgba(255, 255, 255, 230);
            let e = (r * 0.16).max(1.0);
            batch.fill(atlas, c.0 - r * 0.38, c.1 - r * 0.3, e, e * 1.6, ink);
            batch.fill(atlas, c.0 + r * 0.38 - e, c.1 - r * 0.3, e, e * 1.6, ink);
            batch.fill(atlas, c.0 - r * 0.4, c.1 + r * 0.25, r * 0.8, e, ink);
            batch.fill(atlas, c.0 - r * 0.5, c.1 + r * 0.1, e, e * 1.2, ink);
            batch.fill(atlas, c.0 + r * 0.5 - e, c.1 + r * 0.1, e, e * 1.2, ink);
        }
        if !self.touch.emotes.open {
            return;
        }
        let (c, r) = Self::emote_wheel(batch);
        super::touch::disc_at(batch, atlas, c, r, rgba(0, 0, 0, 150));
        super::touch::ring_at(batch, atlas, c, r, 1.5, rgba(255, 255, 255, 150));
        super::touch::ring_at(batch, atlas, c, r * 0.3, 1.0, rgba(255, 255, 255, 120));
        let step = std::f32::consts::TAU / SLICES as f32;
        let pressed = self.touch.emotes.pressing.map(|(_, s, t)| (s, t.elapsed() >= HOLD));
        for (i, line) in lines.iter().enumerate() {
            // The dividers between slices.
            let a = i as f32 * step + step / 2.0;
            let (s, k) = (a.sin(), -a.cos());
            let from = (c.0 + s * r * 0.3, c.1 + k * r * 0.3);
            let to = (c.0 + s * r, c.1 + k * r);
            batch.fill_quad(
                atlas,
                [[from.0, from.1], [to.0, to.1], [to.0 + 0.8, to.1 + 0.8], [from.0 + 0.8, from.1 + 0.8]],
                rgba(255, 255, 255, 70),
            );
            let a = i as f32 * step;
            let at = (c.0 + a.sin() * r * 0.66, c.1 - a.cos() * r * 0.66);
            let colour = match pressed {
                Some((s, true)) if s == i => rgba(255, 220, 120, 255),
                Some((s, false)) if s == i => rgba(217, 119, 87, 255),
                _ => u32::MAX,
            };
            let max = r * 0.62;
            let width = |s: &str| atlas.font.width_text(&Text::literal(s));
            let mut text = line.clone();
            if width(&text) > max {
                while text.chars().count() > 1 && width(&format!("{text}…")) > max {
                    text.pop();
                }
                text.push('…');
            }
            let t = Text::literal(&text);
            let tw = atlas.font.width_text(&t);
            batch.text_styled(atlas, &t, (at.0 - tw / 2.0).round(), (at.1 - 4.0).round(), colour, true);
        }
        let hint = Text::literal("hold = last chat");
        let tw = atlas.font.width_text(&hint);
        batch.text_styled(atlas, &hint, (c.0 - tw / 2.0).round(), (c.1 + r + 6.0).round(), rgba(255, 255, 255, 170), true);
    }
}
