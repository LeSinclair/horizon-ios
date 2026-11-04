//! Touch Controls › Customize Layout: the touch controls over a dimmed screen, each piece (the
//! joystick or D-pad, Jump, Sneak, Sprint, Hit, Use, Chat, Pause, View, the inventory's button,
//! the Mods button, the pinned mod keys) dragged where the player wants it with a finger (or the
//! mouse), and made smaller or bigger (− and +, 50 % to 200 %). Each situation has its own
//! layout, picked on the card's tabs: walking, flying, swimming, riding (its buttons, and what
//! isn't set there sits as walking's) and inventories (their close button and the pinned keys).
//! Reset puts the touched piece back (or the whole tab's layout, when none is touched); Done keeps
//! them in horizon-controller.txt (`touchLayout…`). Positions are fractions of the screen, so a
//! layout fits other screen sizes.
use super::Game;
use super::mod_touch::{plate_with_edge, round_rect};
use horizon_client::{
    hud::{HudBatch, rgba},
    text::Text,
    touch::{LayoutEditor, Piece, Situation},
};
use winit::event::{ElementState, MouseButton, Touch, TouchPhase, WindowEvent};

/// The finger id the mouse uses in the editor.
const MOUSE: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Tab(Situation),
    Smaller,
    Bigger,
    Reset,
    Done,
}

impl Game<'_> {
    /// Customize Layout... was pressed: the editor opens over everything.
    pub(super) fn touch_open_editor(&mut self) {
        self.touch.editor = Some(LayoutEditor::new(self.settings.controller.touch_layouts));
    }

    pub(super) fn touch_editor_open(&self) -> bool {
        self.touch.editor.is_some()
    }

    /// The card in the middle: its frame and its buttons (the situations' tabs, − and + for the
    /// touched piece's size, Reset, Done).
    fn editor_card(batch: &HudBatch) -> ([f32; 4], Vec<([f32; 4], Button)>) {
        let (w, h) = (290.0f32.min(batch.width - 16.0), 86.0);
        let (x, y) = ((batch.width - w) / 2.0, (batch.height - h) / 2.0 - 14.0);
        let mut out = Vec::new();
        let tw = (w - 12.0) / Situation::ALL.len() as f32;
        for (i, s) in Situation::ALL.into_iter().enumerate() {
            out.push(([x + 6.0 + i as f32 * tw, y + 18.0, tw - 2.0, 14.0], Button::Tab(s)));
        }
        out.push(([x + w - 6.0 - 16.0 - 44.0 - 16.0, y + 38.0, 16.0, 14.0], Button::Smaller));
        out.push(([x + w - 6.0 - 16.0, y + 38.0, 16.0, 14.0], Button::Bigger));
        let bw = (w - 18.0) / 2.0;
        let by = y + h - 22.0;
        out.push(([x + 6.0, by, bw, 16.0], Button::Reset));
        out.push(([x + 12.0 + bw, by, bw, 16.0], Button::Done));
        ([x, y, w, h], out)
    }

    fn editor_button_at(batch: &HudBatch, at: (f32, f32)) -> Option<Button> {
        let (_, buttons) = Self::editor_card(batch);
        buttons
            .into_iter()
            .find(|([x, y, w, h], _)| at.0 >= *x - 1.0 && at.0 < x + w + 1.0 && at.1 >= *y - 2.0 && at.1 < y + h + 2.0)
            .map(|(_, b)| b)
    }

    fn editor_press(&mut self, button: Button) {
        self.audio.play_button_click();
        match button {
            Button::Tab(situation) => {
                if let Some(editor) = &mut self.touch.editor {
                    editor.switch_to(situation);
                }
            }
            Button::Smaller | Button::Bigger => {
                if let Some(editor) = &mut self.touch.editor {
                    editor.resize(if button == Button::Bigger { 0.1 } else { -0.1 });
                }
            }
            Button::Reset => {
                if let Some(editor) = &mut self.touch.editor {
                    editor.reset();
                }
            }
            Button::Done => {
                if let Some(editor) = self.touch.editor.take() {
                    self.settings.controller.touch_layouts = editor.layouts;
                    self.settings.save(&Self::options_path());
                }
            }
        }
    }

    /// A finger (or the mouse, as `MOUSE`) at `at` (GUI px) goes down, moves or lifts.
    fn editor_input(&mut self, batch: &HudBatch, id: u64, at: (f32, f32), phase: TouchPhase) {
        let layout = self.touch_layout(batch);
        match phase {
            TouchPhase::Started => {
                // The card's buttons first; the card itself takes the rest of its touches.
                if let Some(button) = Self::editor_button_at(batch, at) {
                    self.editor_press(button);
                    return;
                }
                let ([x, y, w, h], _) = Self::editor_card(batch);
                if at.0 >= x && at.0 < x + w && at.1 >= y && at.1 < y + h {
                    return;
                }
                if let Some(e) = &mut self.touch.editor
                    && !e.down(&layout, id, at)
                {
                    // Nothing there: nothing touched (Reset then resets the whole tab).
                    e.selected = None;
                }
            }
            TouchPhase::Moved => {
                if let Some(e) = &mut self.touch.editor {
                    e.moved(&layout, id, at);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if let Some(e) = &mut self.touch.editor {
                    e.up(id);
                }
            }
        }
    }

    /// A touch while the editor is open: it's the editor's alone.
    pub(super) fn touch_editor_touch(&mut self, touch: &Touch) {
        let Some(batch) = self.gui_scale() else {
            return;
        };
        let at = (
            (touch.location.x as f32 - batch.offset[0]) / batch.scale,
            (touch.location.y as f32 - batch.offset[1]) / batch.scale,
        );
        self.editor_input(&batch, touch.id, at, touch.phase);
    }

    /// The mouse and the keyboard while the editor is open (true: the editor took the event).
    pub(super) fn touch_editor_event(&mut self, event: &WindowEvent) -> bool {
        if self.touch.editor.is_none() {
            return false;
        }
        let Some(batch) = self.gui_scale() else {
            return false;
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let at = (
                    (position.x as f32 - batch.offset[0]) / batch.scale,
                    (position.y as f32 - batch.offset[1]) / batch.scale,
                );
                self.editor_pointer = at;
                self.editor_input(&batch, MOUSE, at, TouchPhase::Moved);
                false
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let phase = if *state == ElementState::Pressed {
                    TouchPhase::Started
                } else {
                    TouchPhase::Ended
                };
                let at = self.editor_pointer;
                self.editor_input(&batch, MOUSE, at, phase);
                true
            }
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } => true,
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && matches!(
                        event.physical_key,
                        winit::keyboard::PhysicalKey::Code(
                            winit::keyboard::KeyCode::Escape | winit::keyboard::KeyCode::Enter
                        )
                    )
                {
                    self.editor_press(Button::Done);
                }
                true
            }
            _ => false,
        }
    }

    /// The editor over everything: the screen dimmed, the hotbar's place, every piece where it
    /// is now (the touched one outlined in violet), and the card with Reset and Done.
    pub(super) fn draw_touch_editor(&self, batch: &mut HudBatch) {
        let Some(editor) = &self.touch.editor else {
            return;
        };
        let layout = self.touch_layout(batch);
        draw_editor(batch, &self.gui.atlas, &layout, editor);
    }
}

/// The editor's frame for `layout` (the game's touch layout now) and `editor`'s positions.
pub(super) fn draw_editor(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    layout: &horizon_client::touch::Layout,
    editor: &LayoutEditor,
) {
    {
        let (w, h) = (batch.width, batch.height);
        batch.fill(atlas, 0.0, 0.0, w, h, rgba(8, 8, 14, 205));
        // A faint grid, every 20 GUI px, to line things up by.
        let mut x = 20.0;
        while x < w {
            batch.fill(atlas, x, 0.0, 1.0, h, rgba(255, 255, 255, 10));
            x += 20.0;
        }
        let mut y = 20.0;
        while y < h {
            batch.fill(atlas, 0.0, y, w, 1.0, rgba(255, 255, 255, 10));
            y += 20.0;
        }
        // The hotbar stays where it is.
        let hotbar = [w / 2.0 - 91.0, h - 22.0, 182.0, 22.0];
        round_rect(batch, atlas, hotbar, 3.0, rgba(255, 255, 255, 22));
        let label = Text::literal("Hotbar");
        let tw = atlas.font.width_text(&label);
        batch.text_styled(atlas, &label, (w / 2.0 - tw / 2.0).round(), h - 15.0, rgba(255, 255, 255, 90), false);

        let situation = editor.situation;
        let selected = editor.selected;
        let dragging = editor.dragging();
        // What a piece is called on this tab (Jump is Up when flying or swimming…).
        let name_of = |piece: Piece| match (piece, situation) {
            (Piece::Jump, Situation::Flying | Situation::Swimming) => "Up",
            (Piece::Sneak, Situation::Flying | Situation::Swimming) => "Down",
            (Piece::Sneak, Situation::Riding) => "Exit",
            (Piece::Pause, _) => "II",
            (Piece::Inventory, _) => "...",
            (other, _) => other.label(),
        };
        for (piece, a) in editor.shown(layout) {
            let on = selected == Some(piece);
            let edge = if on { rgba(170, 155, 255, 255) } else { rgba(255, 255, 255, 140) };
            match piece {
                Piece::Stick => {
                    let (cx, cy) = a.center();
                    let r = a.w / 2.0;
                    super::touch::ring_at(batch, atlas, (cx, cy), r, if on { 2.0 } else { 1.5 }, edge);
                    super::touch::disc_at(batch, atlas, (cx, cy), r * 0.42, rgba(255, 255, 255, 110));
                }
                Piece::Mods => {
                    plate_with_edge(batch, atlas, [a.x, a.y, a.w, a.h], 4.0, rgba(0, 0, 0, 120), edge);
                    let (cx, cy) = a.center();
                    let tile = (a.h * 0.24).max(2.5);
                    let gap = (tile * 0.45).max(1.0);
                    for (dx, dy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                        let x = cx + if dx < 0.0 { -gap / 2.0 - tile } else { gap / 2.0 };
                        let y = cy + if dy < 0.0 { -gap / 2.0 - tile } else { gap / 2.0 };
                        round_rect(batch, atlas, [x, y, tile, tile], tile * 0.3, rgba(255, 255, 255, 230));
                    }
                }
                Piece::Close => {
                    batch.fill(atlas, a.x, a.y, a.w, a.h, edge);
                    batch.fill(atlas, a.x + 1.0, a.y + 1.0, a.w - 2.0, a.h - 2.0, rgba(0, 0, 0, 170));
                    let t = Text::literal("x");
                    let tw = atlas.font.width_text(&t);
                    let (cx, cy) = a.center();
                    batch.text_styled(atlas, &t, (cx - tw / 2.0).round(), (cy - 5.0).round(), u32::MAX, true);
                }
                Piece::Pins => {
                    // The first pin, and two more where the next ones would go.
                    let step = a.h * 27.0 / 22.0;
                    for i in (0..3).rev() {
                        let r = [a.x, a.y + i as f32 * step, a.w, a.h];
                        let alpha = if i == 0 { 1.0 } else { 0.35 };
                        let e = if i == 0 { edge } else { rgba(255, 255, 255, (110.0 * alpha) as u8) };
                        plate_with_edge(batch, atlas, r, a.w / 2.0, rgba(0, 0, 0, (130.0 * alpha) as u8), e);
                    }
                    let t = Text::literal("Key");
                    let tw = atlas.font.width_text(&t);
                    let (cx, cy) = a.center();
                    batch.text_styled(atlas, &t, (cx - tw / 2.0).round(), (cy - 4.0).round(), u32::MAX, true);
                }
                _ => {
                    batch.fill(atlas, a.x, a.y, a.w, a.h, edge);
                    batch.fill(atlas, a.x + 1.0, a.y + 1.0, a.w - 2.0, a.h - 2.0, rgba(0, 0, 0, 150));
                    let text = name_of(piece);
                    let tw = HudBatch::text_width(atlas, text);
                    let (cx, cy) = a.center();
                    batch.text(atlas, text, (cx - tw / 2.0).round(), (cy - 4.0).round(), u32::MAX, true);
                }
            }
            // The touched piece's name over it.
            if on {
                let label = match piece {
                    Piece::Pause | Piece::Inventory => piece.label(),
                    other => name_of(other),
                };
                let name = Text::literal(label);
                let nw = atlas.font.width_text(&name);
                let ny = if a.y > 14.0 { a.y - 11.0 } else { a.y + a.h + 3.0 };
                let nx = (a.x + a.w / 2.0 - nw / 2.0).clamp(2.0, w - nw - 2.0);
                round_rect(batch, atlas, [nx - 3.0, ny - 2.0, nw + 6.0, 11.0], 3.0, rgba(154, 134, 255, 230));
                batch.text_styled(atlas, &name, nx.round(), ny.round(), u32::MAX, false);
            }
        }

        // The card: faint while a piece is dragged, so it never hides where it goes.
        let (card, buttons) = Game::editor_card(batch);
        let k = if dragging.is_some() { 0.3 } else { 1.0 };
        let a = |v: f32| (v * k) as u8;
        plate_with_edge(batch, atlas, card, 6.0, rgba(18, 18, 28, a(240.0)), rgba(154, 134, 255, a(170.0)));
        let title = Text::literal("Customize Layout");
        let tw = atlas.font.width_text(&title);
        batch.text_styled(atlas, &title, (card[0] + (card[2] - tw) / 2.0).round(), card[1] + 6.0, rgba(255, 255, 255, a(255.0)), true);
        // The size row: the touched piece's size between − and +, or what to do first.
        let row_y = card[1] + 41.0;
        match (selected, editor.size()) {
            (Some(piece), Some(size)) => {
                let label = match piece {
                    Piece::Pause | Piece::Inventory => piece.label(),
                    other => name_of(other),
                };
                let t = Text::literal(format!("{label} size"));
                batch.text_styled(atlas, &t, card[0] + 8.0, row_y, rgba(220, 220, 230, a(255.0)), false);
                let v = Text::literal(format!("{:.0}%", size * 100.0));
                let vw = atlas.font.width_text(&v);
                let vx = card[0] + card[2] - 6.0 - 16.0 - 22.0 - vw / 2.0;
                batch.text_styled(atlas, &v, vx.round(), row_y, rgba(255, 255, 255, a(255.0)), true);
            }
            _ => {
                let t = Text::literal("Drag a button; touch it to size it");
                batch.text_styled(atlas, &t, card[0] + 8.0, row_y, rgba(160, 160, 175, a(255.0)), false);
            }
        }
        for (r, button) in buttons {
            let has_piece = selected.is_some();
            let label = match (button, selected) {
                (Button::Tab(s), _) => match s {
                    Situation::Walking => "Walk",
                    Situation::Flying => "Fly",
                    Situation::Swimming => "Swim",
                    Situation::Riding => "Ride",
                    Situation::Inventory => "Inventory",
                },
                (Button::Smaller | Button::Bigger, _) if !has_piece => continue,
                (Button::Smaller, _) => "-",
                (Button::Bigger, _) => "+",
                (Button::Reset, Some(_)) => "Reset",
                (Button::Reset, None) => "Reset Tab",
                (Button::Done, _) => "Done",
            };
            let plate = match button {
                Button::Done => rgba(154, 134, 255, a(235.0)),
                Button::Tab(s) if s == situation => rgba(154, 134, 255, a(200.0)),
                _ => rgba(255, 255, 255, a(40.0)),
            };
            round_rect(batch, atlas, r, (r[3] / 2.0).min(8.0), plate);
            let t = Text::literal(label);
            let lw = atlas.font.width_text(&t);
            batch.text_styled(atlas, &t, (r[0] + (r[2] - lw) / 2.0).round(), (r[1] + (r[3] - 8.0) / 2.0).round(), rgba(255, 255, 255, a(255.0)), true);
        }
    }
}

