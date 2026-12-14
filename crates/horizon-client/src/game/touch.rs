//! Touch controls on phones and tablets (Horizon's own, after Minecraft: Bedrock Edition's; the
//! gestures and layout are in `horizon_client::touch`): the window's touches go to the
//! gestures, and what comes out acts like a controller's buttons and sticks while playing (the
//! same vanilla key mappings, so rebinding and toggle sneak work as for a pad) and like the mouse
//! in menus (the same pointer events, so every screen keeps its mouse behaviour).
//!
//! With Bedrock's tap interact the finger aims: while it is on the world, the block and entity
//! picks (`Game::aim`) run through the point under it instead of the middle of the screen, and
//! the crosshair is hidden. On by default on iPhone and iPad while no controller plays
//! (Options › Controls › Touch Controls, stored in horizon-controller.txt).
use super::event_loop::EventLoopCtl;
use super::{Game, Screen};
use horizon_client::{
    hud::{HudAtlas, HudBatch, rgba},
    keybinds::{KeyBinds, key_code},
    keymapping::SNEAK,
    touch::{
        ButtonStyle, Context, Control, Layout, Menu, Play, SPRINT_PUSH, Scheme, TouchControls,
    },
};
use std::time::Instant;
use winit::{
    dpi::PhysicalPosition,
    event::{
        DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
    },
};

/// Degrees the view turns per point (a 1/160 inch on a phone) of swipe at the default
/// sensitivity: a swipe across a phone's width turns about half way round.
const DEGREES_PER_POINT: f32 = 0.25;

/// The pseudo mapping `Play::Descend` is tracked under (held back a tick like the others).
const DESCEND: &str = "touch.descend";

#[derive(Default)]
pub(super) struct TouchState {
    controls: TouchControls,
    /// The fingers were working a menu (not the game) at the last event or frame.
    in_menu: bool,
    /// The game tick each mapping went down in: vanilla samples keys once per tick, so a press
    /// shorter than that (a quick jump) is released at the next tick instead.
    pressed_at: Vec<(&'static str, u64)>,
    late_releases: Vec<&'static str>,
    /// Tap interact: the direction the picks aim along (from the eyes through the finger), and
    /// the tick until which a tap keeps it (its click is handled at the next tick).
    pub(super) aim: Option<[f64; 3]>,
    aim_until: Option<u64>,
    /// Native mods' keys as buttons (`mod_touch`).
    pub(super) mods: super::mod_touch::ModTouch,
    /// The emote wheel (`emotes`).
    pub(super) emotes: super::touch_emotes::EmoteTouch,
    /// A tap outside every text box put the on-screen keyboard away while its field kept the
    /// focus; a tap on a text box brings it back.
    pub(super) keyboard_hidden: bool,
    /// An iPad's keyboard or mouse was used last: the touch controls hide (Auto) until the
    /// next touch, as for a controller.
    pub(super) hardware: bool,
    /// A swipe's scrolling not sent yet, for screens that only scroll whole lines.
    wheel_carry: f32,
    /// Best Tool: the slot held before holding to mine picked a tool, and the tool's slot
    /// (back to the first when the finger lets go, if the tool is still the one held).
    tool_return: Option<(usize, usize)>,
    /// A finger that landed on the chat's lines: a quick still tap opens the chat; one that
    /// moves or stays is handed to the controls as if it had landed anywhere else (looking
    /// around over the chat no longer opens it). (finger, where, when)
    chat_tap: Option<(u64, (f32, f32), Instant)>,
    /// Touch Controls › Customize Layout is open (`touch_editor`).
    pub(super) editor: Option<horizon_client::touch::LayoutEditor>,
    /// Fingers on an inventory's slots: tap, double tap, drag and drop, hold to split.
    pub(super) inventory: horizon_client::touch::InventoryTouch,
    /// A finger resting in a text box: (finger, where, since). Held still long enough, it
    /// opens the Paste bubble when it lifts.
    field_hold: Option<(u64, (f32, f32), Instant)>,
    /// The Paste bubble (GUI px), as iOS's edit menu: a tap on it pastes, any other closes it.
    /// With the screen it opened on (it goes when that does).
    paste_bubble: Option<([f32; 4], Screen, bool)>,
}

/// How long a finger rests in a text box before Paste is offered (iOS's long press).
const HOLD_TO_PASTE: std::time::Duration = std::time::Duration::from_millis(450);

/// Whether `at` (GUI px) is on a text box (the last frame's targets).
fn on_text_field(at: (f32, f32)) -> bool {
    horizon_client::widgets::last_targets().iter().any(|t| {
        let [x, y, w, h] = t.rect;
        t.kind == horizon_client::widgets::Kind::Field
            && at.0 >= x
            && at.0 < x + w
            && at.1 >= y
            && at.1 < y + h
    })
}

impl Game<'_> {
    /// The touch controls show and take touches now.
    pub(super) fn touch_shown(&self) -> bool {
        self.settings.controller.touch.shown(self.pad.in_use || self.touch.hardware)
    }

    /// Bedrock's tap interact has no crosshair: the finger aims.
    pub(super) fn touch_hides_crosshair(&self) -> bool {
        self.touch_shown() && self.touch_scheme().taps_aim()
    }

    /// The control scheme in use: the picked one, or Joystick & Crosshair where the Crosshair
    /// setting turns it on (on servers, by default).
    pub(super) fn touch_scheme(&self) -> horizon_client::touch::Scheme {
        let c = &self.settings.controller;
        c.touch_crosshair
            .scheme(c.touch_scheme, self.external_server())
    }

    /// The layout for this GUI, with the buttons the player's state calls for (Up and Down
    /// while flying or swimming, Dismount while riding).
    pub(super) fn touch_layout(&self, batch: &HudBatch) -> Layout {
        let player = self.player.as_ref();
        let swimming = player.is_some_and(|p| !p.flying && p.fluids.was_touching_water);
        let context = Context {
            // A mod flying the camera (a freecam) gets Up and Down too.
            flying: player.is_some_and(|p| p.flying || p.fluids.was_touching_water)
                || self.stick_keys.camera_flies,
            swimming: swimming && !self.stick_keys.camera_flies,
            riding: self.riding.is_some(),
            hold_uses: self.held().is_some_and(|s| self.use_duration(s) > 0),
        };
        Layout::new(
            batch.width,
            batch.height,
            horizon_client::touch::Config {
                scheme: self.touch_scheme(),
                ..self.settings.controller.touch_config()
            },
            context,
        )
    }

    /// The touch controls hold sneak (slot 0: Sneak, flying Down, Dismount) or sprint (slot 1: the Sprint
    /// button's latch, the stick's push, the D-pad's double tap).
    pub(super) fn touch_holds(&self, slot: usize) -> bool {
        match slot {
            0 => [Control::Sneak, Control::Down, Control::Dismount]
                .into_iter()
                .any(|c| self.touch.controls.held(c)),
            _ => self.touch.controls.sprinting(),
        }
    }

    /// `WindowEvent::Touch`.
    pub(super) fn touch_event(&mut self, event_loop: &dyn EventLoopCtl, touch: Touch) {
        // A finger on the screen hands control back from a controller (as the mouse does).
        if touch.phase == TouchPhase::Started {
            self.pad.in_use = false;
            self.touch.hardware = false;
        }
        // The layout editor takes every touch while it is open.
        if self.touch_editor_open() {
            self.touch_editor_touch(&touch);
            return;
        }
        if !self.touch_shown() {
            return;
        }
        let Some(batch) = self.gui_scale() else {
            return;
        };
        self.last_input = Instant::now();
        let at = (
            (touch.location.x as f32 - batch.offset[0]) / batch.scale,
            (touch.location.y as f32 - batch.offset[1]) / batch.scale,
        );
        let now = Instant::now();
        self.touch_follow_mode(event_loop);
        let id = touch.id;
        if self.touch.in_menu {
            let out = match touch.phase {
                // The close button (screens with no Done button of their own, as Bedrock's X):
                // the touch is the close button's alone.
                // The chat's history arrows (no arrow keys on a phone): older and newer
                // sent messages into the box.
                // The Paste bubble takes a tap on it; any other touch closes it.
                TouchPhase::Started if self.touch_paste_tap(at) => Vec::new(),
                // A pinned mod key made for inventories (a recipe viewer's).
                TouchPhase::Started if self.mod_touch_down(&batch, id, at, true) => Vec::new(),
                TouchPhase::Ended | TouchPhase::Cancelled if self.mod_touch_release(id) => {
                    Vec::new()
                }
                TouchPhase::Started
                    if let Some(button) = self.touch_chat_button_hit(&batch, at) =>
                {
                    self.touch_chat_button(button);
                    Vec::new()
                }
                TouchPhase::Started if self.touch_close_hit(&batch, at) => {
                    if let Err(e) = self.pad_back() {
                        log::warn!("Horizon: touch close: {e}");
                    }
                    Vec::new()
                }
                TouchPhase::Started
                    if let Some(out) = self.inventory_touch_down(&batch, id, at, now) =>
                {
                    out
                }
                TouchPhase::Moved if self.touch.inventory.owns(id) => {
                    self.touch.inventory.moved(id, at)
                }
                TouchPhase::Ended | TouchPhase::Cancelled if self.touch.inventory.owns(id) => {
                    let under = self.slot_at(&batch, at.0, at.1);
                    let cancelled = touch.phase == TouchPhase::Cancelled;
                    self.touch.inventory.up(id, now, under, cancelled)
                }
                TouchPhase::Started => {
                    self.touch_keyboard(at);
                    if on_text_field(at) {
                        self.touch.field_hold = Some((id, at, now));
                    }
                    // A scroll bar under the fingertip (8 GUI px either side of it) is taken
                    // hold of, as by the mouse.
                    let bar = horizon_client::ui::scrollbar_near(at, 8.0);
                    // A fingertip just beside a button (in the gaps between rows) presses it.
                    let at = if bar.is_none() {
                        snap_to_target(at)
                    } else {
                        at
                    };
                    let out = self.touch.controls.menu_down(id, at, now, bar);
                    // On a slider (last frame's targets): sliding sideways moves it at once.
                    if let Some(row) = slider_row(at) {
                        self.touch.controls.menu_on_slider(id, row);
                    }
                    // A stack on the cursor: sliding over slots splits it between them.
                    if self.touch_carrying() {
                        self.touch.controls.menu_slide_drags(id);
                    }
                    // On a button it behaves as an iOS button: click on lifting on it, slide off to
                    // cancel (vanilla buttons act on the press, so the press waits for the lift).
                    if let Some(rect) = button_at(at) {
                        let scrolls = horizon_client::ui::scrollbar_shown();
                        self.touch.controls.menu_on_button(id, rect, scrolls);
                    }
                    out
                }
                TouchPhase::Moved => {
                    // A finger that slides is selecting or scrolling, not asking for Paste.
                    if let Some((f, start, _)) = self.touch.field_hold
                        && f == id
                        && (at.0 - start.0).powi(2) + (at.1 - start.1).powi(2) > 16.0
                    {
                        self.touch.field_hold = None;
                    }
                    self.touch.controls.menu_moved(id, at, now)
                }
                TouchPhase::Ended => {
                    self.touch_hold_ended(id, now);
                    self.touch.controls.menu_up(id, now, false)
                }
                TouchPhase::Cancelled => {
                    self.touch.field_hold = None;
                    self.touch.controls.menu_up(id, now, true)
                }
            };
            self.touch_menu(event_loop, &batch, out);
        } else {
            let layout = self.touch_layout(&batch);
            let out = match touch.phase {
                // The emote wheel and its button come first, then the Mods button, Mod
                // Controls and pinned mod keys.
                TouchPhase::Started if self.emote_touch_down(&batch, id, at) => Vec::new(),
                TouchPhase::Ended | TouchPhase::Cancelled
                    if self.emote_touch_up(id, touch.phase == TouchPhase::Cancelled) =>
                {
                    Vec::new()
                }
                TouchPhase::Moved if self.touch.emotes.open => Vec::new(),
                TouchPhase::Started if self.mod_touch_down(&batch, id, at, false) => Vec::new(),
                TouchPhase::Ended | TouchPhase::Cancelled if self.mod_touch_release(id) => {
                    Vec::new()
                }
                // On the chat's lines: wait to see whether it is a tap (opens the chat) or a
                // swipe or hold (the controls get it).
                TouchPhase::Started if self.touch_chat_hit(&batch, &layout, at) => {
                    self.touch.chat_tap = Some((id, at, now));
                    Vec::new()
                }
                TouchPhase::Moved
                    if self.touch.chat_tap.is_some_and(|(f, start, _)| {
                        f == id && (at.0 - start.0).hypot(at.1 - start.1) <= horizon_client::touch::SLOP
                    }) =>
                {
                    Vec::new()
                }
                TouchPhase::Moved if self.touch.chat_tap.is_some_and(|(f, ..)| f == id) => {
                    let mut out = self.touch_chat_hand_over(&layout);
                    out.extend(self.touch.controls.moved(&layout, id, at));
                    out
                }
                TouchPhase::Ended | TouchPhase::Cancelled
                    if self.touch.chat_tap.is_some_and(|(f, ..)| f == id) =>
                {
                    let (_, _, since) = self.touch.chat_tap.take().unwrap_or((id, at, now));
                    if touch.phase == TouchPhase::Ended && now.duration_since(since) < CHAT_TAP {
                        self.open_chat_method("");
                    }
                    Vec::new()
                }
                TouchPhase::Started => {
                    if !self.captured && self.focused {
                        // Like a click into the window: the game takes the pointer.
                        self.capture(true);
                    }
                    self.touch.controls.down(&layout, id, at, now)
                }
                TouchPhase::Moved => self.touch.controls.moved(&layout, id, at),
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    if self.touch.controls.is_ignored(id) {
                        self.touch.controls.forget(id);
                        Vec::new()
                    } else {
                        self.touch.controls.up(id, now)
                    }
                }
            };
            self.touch_follow_finger(&layout, &batch);
            self.touch_play(&layout, &batch, out);
        }
    }

    /// Once per loop iteration: holds become breaking, using, drops and drags, presses held
    /// back a tick go up, the aim follows the finger, and a screen that opened or closed under
    /// the fingers lets go of what they held.
    pub(super) fn touch_frame(&mut self, event_loop: &dyn EventLoopCtl) {
        let Some(batch) = self.gui_scale() else {
            return;
        };
        let shown = self.touch_shown();
        horizon_client::options_ui::TOUCH_WIDE.store(shown, std::sync::atomic::Ordering::Relaxed);
        horizon_client::options_ui::THUMB_MENUS.store(
            self.settings.controller.touch_thumb_menus,
            std::sync::atomic::Ordering::Relaxed,
        );
        if !shown && (self.touch.controls.playing_fingers() || self.touch.controls.menu_fingers()) {
            let layout = self.touch_layout(&batch);
            let out = self.touch.controls.release_all();
            self.touch_play(&layout, &batch, out);
            let out = self.touch.controls.menu_release_all();
            self.touch_menu(event_loop, &batch, out);
        }
        let ticking = self.title.is_none() && self.screen == Screen::Playing && !self.pause;
        for action in std::mem::take(&mut self.touch.late_releases) {
            if !ticking || self.touch_pressed_tick(action) != Some(self.ticks) {
                self.touch_action(action, false);
            } else {
                self.touch.late_releases.push(action);
            }
        }
        if !shown {
            self.touch.aim = None;
            return;
        }
        self.touch_follow_mode(event_loop);
        let now = Instant::now();
        if self.touch.in_menu {
            let out = self.touch.controls.menu_frame(now);
            self.touch_menu(event_loop, &batch, out);
            let out = if self.screen == Screen::Inventory && self.title.is_none() {
                self.touch.inventory.frame(now)
            } else {
                self.touch.inventory.release_all()
            };
            self.touch_menu(event_loop, &batch, out);
        } else {
            let layout = self.touch_layout(&batch);
            self.touch_follow_finger(&layout, &batch);
            self.touch.controls.double_tap_sprint = self.settings.controller.touch_double_tap_sprint;
            let mut out = Vec::new();
            if self.touch.chat_tap.is_some_and(|(_, _, since)| now.duration_since(since) >= CHAT_TAP) {
                // Held on the chat: not a tap, so it mines or uses as anywhere else.
                out = self.touch_chat_hand_over(&layout);
            }
            out.extend(self.touch.controls.frame(&layout, now));
            self.touch_play(&layout, &batch, out);
        }
    }

    /// The finger waiting on the chat's lines (`chat_tap`) goes to the controls, landing where
    /// and when it did.
    fn touch_chat_hand_over(&mut self, layout: &Layout) -> Vec<Play> {
        let Some((id, start, since)) = self.touch.chat_tap.take() else {
            return Vec::new();
        };
        if !self.captured && self.focused {
            self.capture(true);
        }
        self.touch.controls.down(layout, id, start, since)
    }

    /// Tap interact: aim through the finger on the world, or keep a tap's aim until its tick.
    fn touch_follow_finger(&mut self, layout: &Layout, batch: &HudBatch) {
        if let Some(at) = self.touch.controls.aim_point(layout) {
            self.touch.aim = self.touch_ray(batch, at);
            self.touch.aim_until = None;
        } else if self.touch.aim_until.is_none_or(|tick| self.ticks > tick) {
            self.touch.aim = None;
            self.touch.aim_until = None;
        }
    }

    /// The direction from the eyes through a point of the screen (GUI pixels): the camera's
    /// view, turned by where the point sits in the field of view.
    fn touch_ray(&self, batch: &HudBatch, at: (f32, f32)) -> Option<[f64; 3]> {
        let r = self.renderer.as_ref()?;
        let (w, h) = (r.config.width as f32, r.config.height as f32);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let px = at.0 * batch.scale + batch.offset[0];
        let py = at.1 * batch.scale + batch.offset[1];
        let (nx, ny) = (2.0 * px / w - 1.0, 1.0 - 2.0 * py / h);
        let fov = self
            .locator_camera
            .map_or(self.settings.fov as f32, |c| c.3);
        let tan = f64::from((fov.to_radians() / 2.0).tan());
        let (x, y) = (f64::from(nx) * tan * f64::from(w / h), f64::from(ny) * tan);
        let forward = glam::DVec3::from_array(super::view_vector(self.yaw, self.pitch));
        let yaw = f64::from(self.yaw).to_radians();
        // Screen right (yaw 0 looks south, +z; its right is west, -x) and up.
        let right = glam::DVec3::new(-yaw.cos(), 0.0, -yaw.sin());
        let up = right.cross(forward);
        Some((forward + right * x + up * y).normalize().to_array())
    }

    /// The joystick or D-pad as the move vector, while playing.
    pub(super) fn touch_move(&self) -> Option<[f32; 2]> {
        if !self.touch_shown() || self.pad_in_menu() {
            return None;
        }
        let batch = self.gui_scale()?;
        // The touch vector is the stick's (right positive); the move vector, as `pad_move`'s
        // controller one, has left positive (`Input.leftImpulse`).
        self.touch
            .controls
            .move_vector(&self.touch_layout(&batch))
            .map(|[x, y]| [-x, y])
    }

    /// Swipes turn the view, once per frame (`Entity.turn`).
    pub(super) fn touch_look(&mut self) {
        let (dx, dy) = self.touch.controls.take_look();
        if (dx == 0.0 && dy == 0.0) || self.pad_in_menu() || self.player.is_none() {
            return;
        }
        let (Some(batch), Some(window)) = (self.gui_scale(), self.window.as_ref()) else {
            return;
        };
        // GUI pixels -> points, so the same swipe turns the same on every screen.
        let points = batch.scale / window.scale_factor().max(1.0) as f32;
        let settings = &self.settings.controller;
        let mut degrees = DEGREES_PER_POINT * points * settings.touch_sensitivity * 2.0;
        if self.scoping() {
            // A spyglass zooms in: the view turns slower, as vanilla's mouse does.
            degrees *= 0.125;
        }
        let y = if settings.touch_invert_y { -dy } else { dy };
        let radians = degrees.to_radians();
        self.feel.note_swipe(dx * radians, y * radians);
        self.turn_player(
            f64::from(dx * degrees / 0.15),
            f64::from(y * degrees / 0.15),
        );
    }

    /// A screen opened or closed since the fingers last acted: they let go of what they held in
    /// the mode they were in, and are ignored until they lift.
    fn touch_follow_mode(&mut self, event_loop: &dyn EventLoopCtl) {
        let in_menu = self.pad_in_menu();
        if in_menu == self.touch.in_menu {
            return;
        }
        self.touch.in_menu = in_menu;
        let Some(batch) = self.gui_scale() else {
            return;
        };
        if in_menu {
            let layout = self.touch_layout(&batch);
            let out = self.touch.controls.release_all();
            self.touch_play(&layout, &batch, out);
            self.touch.aim = None;
        } else {
            let out = self.touch.controls.menu_release_all();
            self.touch_menu(event_loop, &batch, out);
        }
    }

    fn touch_pressed_tick(&self, action: &str) -> Option<u64> {
        self.touch
            .pressed_at
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, tick)| *tick)
    }

    fn touch_play(&mut self, layout: &Layout, batch: &HudBatch, out: Vec<Play>) {
        let ticking = self.title.is_none() && self.screen == Screen::Playing && !self.pause;
        for play in out {
            let (action, down) = match play {
                Play::Action(action, down) => (action, down),
                Play::Descend(down) => (DESCEND, down),
                Play::Hotbar(slot) => {
                    if self.screen == Screen::Playing && self.title.is_none() {
                        self.selected = slot;
                    }
                    continue;
                }
                Play::Back => {
                    if let Err(e) = self.pad_back() {
                        log::warn!("Horizon: touch pause: {e}");
                    }
                    continue;
                }
                Play::Tap(at) => {
                    // Bedrock: a tap attacks a mob, otherwise uses or places. With tap interact
                    // it acts on what is under the finger: the aim stays there until the tick
                    // that handles the click.
                    if layout.config.scheme.taps_aim() {
                        self.touch.aim = self.touch_ray(batch, at);
                        self.touch.aim_until = Some(self.ticks + 1);
                    }
                    let action = if self.pick_entity_hit().is_some() {
                        "key.attack"
                    } else {
                        "key.use"
                    };
                    self.touch_action(action, true);
                    self.touch_action(action, false);
                    continue;
                }
            };
            if action == "key.attack" {
                if down {
                    self.touch_best_tool();
                } else if let Some((before, tool)) = self.touch.tool_return.take()
                    && self.selected == tool
                {
                    self.selected = before;
                }
            }
            if down {
                // Pressed again before its held-back release went out.
                if let Some(i) = self.touch.late_releases.iter().position(|a| *a == action) {
                    self.touch.late_releases.remove(i);
                    self.touch_action(action, false);
                }
                self.touch.pressed_at.retain(|(a, _)| *a != action);
                self.touch.pressed_at.push((action, self.ticks));
                self.touch_action(action, true);
            } else {
                // `key.use` and `key.attack` count clicks, so a tap within a tick still acts;
                // held keys must last until the tick samples them.
                let clicks = matches!(action, "key.use" | "key.attack");
                if ticking && !clicks && self.touch_pressed_tick(action) == Some(self.ticks) {
                    self.touch.late_releases.push(action);
                } else {
                    self.touch_action(action, false);
                }
            }
        }
    }

    /// Bedrock's tap to move: a stack a tap picked up out of a slot stays drawn in that
    /// (now empty) slot instead of floating at the finger, until the next tap puts it
    /// somewhere else. While a finger is down or dragging, it follows the finger as before.
    pub(super) fn touch_resting_slot(&mut self, batch: &HudBatch) -> Option<usize> {
        if !self.touch_shown()
            || self.touch.hardware
            || self.screen != Screen::Inventory
            || self.title.is_some()
            || self.carried.is_none()
            || self.inv_drag.is_some()
            || self.touch.inventory.active()
            || self.touch.inventory.dragging()
            || self.touch.controls.menu_fingers()
        {
            return None;
        }
        let slot = self.slot_at(batch, self.cursor.0, self.cursor.1)?;
        self.slot_view(slot).is_none().then_some(slot)
    }

    /// Item details (as Bedrock's touch inventory): a stack a tap picked up keeps its slot
    /// outlined and its tooltip beside the inventory until it is put down, so the finger
    /// never hides what was picked.
    pub(super) fn draw_touch_item_details(&mut self, batch: &mut HudBatch, ox: f32, oy: f32) {
        if !self.touch_shown() || self.touch.hardware {
            return;
        }
        let Some(stack) = self.carried.clone() else {
            return;
        };
        let resting = self.touch_resting_slot(batch);
        if let Some(slot) = self.slot_at(batch, self.cursor.0, self.cursor.1) {
            let (sx, sy) = self.slot_position(slot);
            if resting == Some(slot) {
                self.draw_item(batch, &stack, ox + sx, oy + sy);
            }
            let (x, y) = (ox + sx - 1.0, oy + sy - 1.0);
            let atlas = &self.gui.atlas;
            let c = horizon_client::hud::rgba(255, 255, 255, 230);
            batch.fill(atlas, x - 1.0, y - 1.0, 20.0, 1.0, c);
            batch.fill(atlas, x - 1.0, y + 18.0, 20.0, 1.0, c);
            batch.fill(atlas, x - 1.0, y, 1.0, 18.0, c);
            batch.fill(atlas, x + 18.0, y, 1.0, 18.0, c);
        }
        // Beside the window (left of it when there is no room on the right).
        let right = ox + 176.0 + 6.0;
        let x = if right + 120.0 <= batch.width as f32 { right } else { (ox - 130.0).max(2.0) };
        self.draw_stack_tooltip(batch, &stack, x - 12.0, oy + 12.0);
    }

    /// Move All (double tap): the other slots on the same side as the one at `(x, y)` holding
    /// the same item (a container's slots, or the player's inventory).
    fn touch_same_item_slots(&mut self, batch: &HudBatch, x: f32, y: f32) -> Vec<usize> {
        if self.carried.is_some() || self.creative_inventory_open() || self.creative_tab_open() {
            return Vec::new();
        }
        let Some(k) = self.slot_at(batch, x, y) else {
            return Vec::new();
        };
        let Some(stack) = self.slot_view(k) else {
            return Vec::new();
        };
        let all = self.slots();
        // With a container open the player's whole inventory is one side; without, the hotbar
        // and the inventory above it are (as vanilla's quick move treats them).
        let container = all.iter().any(|s| (300..500).contains(s));
        let side = |s: usize| match s {
            300..500 => Some(0),
            0..9 if container => Some(1),
            0..9 => Some(2),
            9..36 => Some(1),
            _ => None,
        };
        let candidates: Vec<usize> = all
            .into_iter()
            .filter(|&s| s != k && side(s).is_some() && side(s) == side(k))
            .collect();
        candidates
            .into_iter()
            .filter(|&s| self.slot_view(s).is_some_and(|o| o.same_item_same_components(&stack)))
            .collect()
    }

    /// Best Tool: holding to mine a block takes the hotbar's best tool for it (one that gets
    /// its drops first, then the fastest); nothing changes for a mob or when the hand is best.
    fn touch_best_tool(&mut self) {
        if !self.settings.controller.touch_best_tool
            || self.screen != Screen::Playing
            || self.title.is_some()
            || self.pick_entity_hit().is_some()
        {
            return;
        }
        let Some(hit) = self.pick() else {
            return;
        };
        let state = self.world.block(hit.pos[0], hit.pos[1], hit.pos[2]);
        let facts = self.res.facts().get(state);
        if facts.hardness <= 0.0 {
            return;
        }
        let name = facts.name.clone();
        let items = self.items();
        let score = |stack: Option<&horizon_client::items::ItemStack>| {
            let correct = items.correct_for_drops(stack, &name);
            (correct, items.mining_speed(stack, &name))
        };
        let held = score(self.stack_in(self.selected));
        let best = (0..9)
            .map(|slot| (slot, score(self.stack_in(slot))))
            .filter(|(_, s)| s.0 >= held.0 && s.1 > held.1 + 0.01 || s.0 && !held.0)
            .max_by(|a, b| (a.1 .0, a.1 .1).partial_cmp(&(b.1 .0, b.1 .1)).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((slot, _)) = best {
            self.touch.tool_return = Some((self.selected, slot));
            self.selected = slot;
        }
    }

    fn touch_action(&mut self, action: &'static str, down: bool) {
        let result = if action == DESCEND {
            // Held, not toggled: flying down and dismounting last as long as the finger.
            match key_code(KeyBinds::default_of("key.sneak")) {
                Some(key) => {
                    // Mods hear it held (a freecam sinks while Down is held).
                    self.native_key_event(key, down, false);
                    self.mapped_key(key, down, false, key, horizon_client::held::Source::Keyboard)
                }
                None => Ok(()),
            }
        } else {
            self.pad_action(action, down)
        };
        if let Err(e) = result {
            log::warn!("Horizon: touch {action}: {e}");
        }
    }

    /// The menu's finger as the mouse: the window's own pointer events (a touch is the player's
    /// real input, so screens and mods hear it as the mouse).
    fn touch_menu(&mut self, event_loop: &dyn EventLoopCtl, batch: &HudBatch, out: Vec<Menu>) {
        let Some(id) = self.window.as_ref().map(|w| w.id()) else {
            return;
        };
        let button = |right: bool| {
            if right {
                MouseButton::Right
            } else {
                MouseButton::Left
            }
        };
        let lifted = out.iter().any(|m| matches!(m, Menu::Release(_)));
        let lifted = lifted && !self.touch.inventory.active();
        for menu in out {
            let event = match menu {
                Menu::Move(x, y) => WindowEvent::CursorMoved {
                    device_id: DeviceId::dummy(),
                    position: PhysicalPosition::new(
                        f64::from(x * batch.scale + batch.offset[0]),
                        f64::from(y * batch.scale + batch.offset[1]),
                    ),
                },
                Menu::Press(right) => WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: ElementState::Pressed,
                    button: button(right),
                },
                Menu::Release(right) => WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: ElementState::Released,
                    button: button(right),
                },
                Menu::QuickMove(x, y) => {
                    // Move All: the other stacks of the same item on the same side follow it
                    // (vanilla's Shift + double click), noted before the click moves this one.
                    let same = self.touch_same_item_slots(batch, x, y);
                    // A shift-click: Shift held for just this click.
                    let shift = winit::keyboard::ModifiersState::SHIFT;
                    let had = self.modifiers.contains(shift);
                    self.modifiers.insert(shift);
                    let position = PhysicalPosition::new(
                        f64::from(x * batch.scale + batch.offset[0]),
                        f64::from(y * batch.scale + batch.offset[1]),
                    );
                    let events = [
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position,
                        },
                        WindowEvent::MouseInput {
                            device_id: DeviceId::dummy(),
                            state: ElementState::Pressed,
                            button: MouseButton::Left,
                        },
                        WindowEvent::MouseInput {
                            device_id: DeviceId::dummy(),
                            state: ElementState::Released,
                            button: MouseButton::Left,
                        },
                    ];
                    for event in events {
                        self.handle_window_event(event_loop, id, event, super::input_trace::InputOrigin::User);
                    }
                    if !had {
                        self.modifiers.remove(shift);
                    }
                    for slot in same {
                        self.tweak_click(slot, 0, horizon_client::menu::Input::QuickMove);
                    }
                    continue;
                }
                Menu::Wheel(lines) => {
                    // Lists that scroll by any amount follow the finger smoothly; the others
                    // still get whole lines.
                    let lines = if self.touch_scrolls_smoothly() {
                        self.touch.wheel_carry = 0.0;
                        lines
                    } else {
                        self.touch.wheel_carry += lines;
                        let whole = self.touch.wheel_carry.trunc();
                        self.touch.wheel_carry -= whole;
                        whole
                    };
                    if lines == 0.0 {
                        continue;
                    }
                    let event = WindowEvent::MouseWheel {
                        device_id: DeviceId::dummy(),
                        delta: MouseScrollDelta::LineDelta(0.0, lines),
                        phase: TouchPhase::Moved,
                    };
                    // The list scrolls; whatever control is under the finger stays as it is.
                    horizon_client::ui::TOUCH_SCROLL
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    self.handle_window_event(event_loop, id, event, super::input_trace::InputOrigin::User);
                    horizon_client::ui::TOUCH_SCROLL
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                    continue;
                }
            };
            self.handle_window_event(event_loop, id, event, super::input_trace::InputOrigin::User);
        }
        // The finger left the glass: no pointer stays behind it, so hover tooltips and
        // highlights go (a mouse would still hover there; a finger doesn't). A stack being
        // carried keeps following the last spot.
        if lifted && !self.touch.controls.menu_fingers() && !self.touch_carrying() {
            let event = WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(-10_000.0, -10_000.0),
            };
            self.handle_window_event(event_loop, id, event, super::input_trace::InputOrigin::User);
        }
    }

    /// A finger lands on an inventory: on a slot it is the inventory gestures'
    /// (`InventoryTouch`), as is a second finger beside one; a tap outside the window with
    /// nothing carried closes it, as iOS sheets do. `None`: the menu's usual gestures take it.
    fn inventory_touch_down(
        &mut self,
        batch: &HudBatch,
        id: u64,
        at: (f32, f32),
        now: Instant,
    ) -> Option<Vec<Menu>> {
        if self.screen != Screen::Inventory
            || self.title.is_some()
            || self.touch.controls.menu_fingers()
        {
            return None;
        }
        let carrying = self.carried.is_some();
        let Some(slot) = self.slot_at(batch, at.0, at.1) else {
            if self.touch.inventory.active() {
                return Some(self.touch.inventory.down(
                    id,
                    at,
                    now,
                    horizon_client::touch::SlotTouch {
                        slot: usize::MAX,
                        carrying,
                        has_item: false,
                    },
                ));
            }
            if !carrying && self.touch_outside_inventory(batch, at) {
                self.touch.controls.ignore(id);
                if let Err(e) = self.pad_back() {
                    log::warn!("Horizon: touch close: {e}");
                }
                return Some(Vec::new());
            }
            return None;
        };
        let has_item = self.slot_view(slot).is_some();
        let touch = horizon_client::touch::SlotTouch {
            slot,
            carrying,
            has_item,
        };
        Some(self.touch.inventory.down(id, at, now, touch))
    }

    /// `at` is outside the inventory's window and its recipe book, on no widget.
    fn touch_outside_inventory(&self, batch: &HudBatch, at: (f32, f32)) -> bool {
        use horizon_client::container_screen::{Book, clicked_outside};
        let on_widget = horizon_client::widgets::last_targets().iter().any(|t| {
            let [x, y, w, h] = t.rect;
            at.0 >= x - 2.0 && at.0 < x + w + 2.0 && at.1 >= y - 2.0 && at.1 < y + h + 2.0
        });
        if on_widget {
            return false;
        }
        let book = self
            .recipe_book_area(batch)
            .map(|(visible, tab_hovered)| Book {
                visible,
                selected_tab_hovered: tab_hovered,
            });
        clicked_outside(
            f64::from(at.0),
            f64::from(at.1),
            self.container_image(batch),
            book,
        )
    }

    /// An inventory (a container's, the creative one) with a stack on the cursor.
    fn touch_carrying(&self) -> bool {
        matches!(self.screen, Screen::Inventory | Screen::Creative)
            && self.title.is_none()
            && self.carried.is_some()
    }

    /// The screen's lists scroll by fractions of a line (the options, the world and server
    /// lists, the creative inventory, statistics): a finger's swipe goes to them as it moves.
    fn touch_scrolls_smoothly(&self) -> bool {
        if self.settings.discrete_scroll || self.dialog_open() {
            return false;
        }
        if let Some(title) = &self.title
            && self.screen != Screen::Options
        {
            return matches!(
                title.mode,
                horizon_client::title::Mode::Select { .. }
                    | horizon_client::title::Mode::Multiplayer(_)
            );
        }
        matches!(
            self.screen,
            Screen::Options | Screen::Creative | Screen::Stats
        )
    }

    /// A finger lands on a menu: on a text box (the last frame's targets) the on-screen keyboard
    /// shows, anywhere else it goes away, as in iOS apps. The field keeps its focus (vanilla's
    /// screens keep it on a click beside it), so a hardware keyboard still types there.
    fn touch_keyboard(&mut self, at: (f32, f32)) {
        if !self.ime_allowed {
            return;
        }
        let on_field = on_text_field(at);
        if on_field == !self.touch.keyboard_hidden {
            return;
        }
        if let Some(window) = &self.window {
            window.set_ime_allowed(on_field);
            self.touch.keyboard_hidden = !on_field;
        }
    }

    /// Where the close button sits (GUI px, top right of the safe area), on the screens that
    /// have no way back without a keyboard: inventories and containers, the creative inventory,
    /// chat, the game mode switcher, the credits. `None` elsewhere and without touch controls.
    fn touch_close_area(&self, batch: &HudBatch) -> Option<[f32; 4]> {
        if !self.touch_shown()
            || self.title.is_some()
            || self.dialog_open()
            || self.sign_edit.is_some()
            || self.book.is_some()
            || !matches!(
                self.screen,
                Screen::Inventory
                    | Screen::Creative
                    | Screen::Chat
                    | Screen::GameModeSwitcher
                    | Screen::Win
            )
        {
            return None;
        }
        // Where the touch layout's Inventory page puts it (top right by default).
        let a = self.touch_layout(batch).close_button();
        Some([a.x, a.y, a.w, a.h])
    }

    /// A long, still press in a text box that has the focus: the Paste bubble above it.
    fn touch_hold_ended(&mut self, id: u64, now: Instant) {
        let Some((f, at, since)) = self.touch.field_hold.take() else {
            return;
        };
        if f != id || now.duration_since(since) < HOLD_TO_PASTE || !self.text_field_focused() {
            return;
        }
        horizon_client::phone::ios::haptic(horizon_client::phone::ios::Haptic::Selection);
        let rect = [(at.0 - 22.0).max(2.0), (at.1 - 32.0).max(2.0), 44.0, 20.0];
        self.touch.paste_bubble = Some((rect, self.screen, self.title.is_some()));
    }

    /// A finger lands while the Paste bubble is up: on it, the clipboard goes into the focused
    /// text box (as typed text) and the touch is taken; anywhere else the bubble just closes.
    fn touch_paste_tap(&mut self, at: (f32, f32)) -> bool {
        let Some(([x, y, w, h], screen, title)) = self.touch.paste_bubble.take() else {
            return false;
        };
        if screen != self.screen || title != self.title.is_some() {
            return false;
        }
        if !(at.0 >= x - 4.0 && at.0 < x + w + 4.0 && at.1 >= y - 4.0 && at.1 < y + h + 4.0) {
            return false;
        }
        use horizon_client::clipboard::Clipboard;
        let text = self.clipboard.get();
        if !text.is_empty() {
            self.audio.play_button_click();
            self.ime_commit(&text);
        }
        true
    }

    /// The Paste bubble: a dark box with a white edge and its word, as the chat's buttons.
    fn draw_touch_paste(&self, batch: &mut HudBatch) {
        let Some(([x, y, w, h], screen, title)) = self.touch.paste_bubble else {
            return;
        };
        if screen != self.screen || title != self.title.is_some() {
            return;
        }
        let atlas = &self.gui.atlas;
        batch.fill(atlas, x, y, w, h, rgba(255, 255, 255, 200));
        batch.fill(atlas, x + 1.0, y + 1.0, w - 2.0, h - 2.0, rgba(0, 0, 0, 220));
        let label = horizon_client::text::Text::literal(horizon_client::lang::get("Paste"));
        let tw = atlas.font.width_text(&label);
        batch.text_styled(atlas, &label, (x + (w - tw) / 2.0).round(), (y + h / 2.0 - 4.0).round(), u32::MAX, true);
    }

    /// A finger landed on the close button (with a little room around it).
    fn touch_close_hit(&self, batch: &HudBatch, at: (f32, f32)) -> bool {
        self.touch_close_area(batch).is_some_and(|[x, y, w, h]| {
            at.0 >= x - 4.0 && at.0 < x + w + 4.0 && at.1 >= y - 4.0 && at.1 < y + h + 4.0
        })
    }

    /// The chat's buttons, left of the close button: Send (Enter), then the history arrows,
    /// older (Up) and newer (Down). No keyboard needed for either.
    fn touch_chat_buttons(&self, batch: &HudBatch) -> Option<[([f32; 4], ChatButton); 5]> {
        let [x, y, w, h] = self.touch_close_area(batch)?;
        if self.screen != Screen::Chat || self.ui.chat_screen.is_none() {
            return None;
        }
        const GAP: f32 = 4.0;
        const SEND: f32 = 40.0;
        let down = x - (w + GAP);
        let up = down - (w + GAP);
        let send = up - GAP - SEND;
        let paste = send - GAP - SEND;
        Some([
            ([paste - GAP - SEND, y, SEND, h], ChatButton::Tab),
            ([paste, y, SEND, h], ChatButton::Paste),
            ([send, y, SEND, h], ChatButton::Send),
            ([up, y, w, h], ChatButton::Older),
            ([down, y, w, h], ChatButton::Newer),
        ])
    }

    /// A finger landed on a chat button (a little room around it, none into its neighbour).
    fn touch_chat_button_hit(&self, batch: &HudBatch, at: (f32, f32)) -> Option<ChatButton> {
        self.touch_chat_buttons(batch)?
            .into_iter()
            .find(|&([x, y, w, h], _)| {
                at.0 >= x - 2.0 && at.0 < x + w + 2.0 && at.1 >= y - 4.0 && at.1 < y + h + 4.0
            })
            .map(|(_, b)| b)
    }

    fn touch_chat_button(&mut self, button: ChatButton) {
        match button {
            ChatButton::Older => self.chat_history_step(-1),
            ChatButton::Newer => self.chat_history_step(1),
            // The Enter key: sends (or runs the command) and closes the chat.
            ChatButton::Send => self.chat_key_code(winit::keyboard::KeyCode::Enter, None),
            // The system clipboard into the box (no Cmd+V on a phone).
            ChatButton::Paste => self.chat_paste(),
            // Tab: the suggestions' completion, as on a keyboard.
            ChatButton::Tab => self.chat_key_code(winit::keyboard::KeyCode::Tab, None),
        }
    }

    /// A tap on the chat's lines while playing opens the chat (as T does), unless it is on the
    /// joystick's own spot.
    fn touch_chat_hit(&self, batch: &HudBatch, layout: &Layout, at: (f32, f32)) -> bool {
        if self.title.is_some() || self.screen != Screen::Playing || self.ui.hide_gui {
            return false;
        }
        let Some([x, y, w, h]) = self.ui.chat.shown_area(batch.height as i32, self.ticks) else {
            return false;
        };
        let home = layout.stick_home();
        let r = layout.stick_radius() * 1.3;
        let on_stick = layout.config.scheme != Scheme::DPad
            && (at.0 - home.0).powi(2) + (at.1 - home.1).powi(2) < r * r;
        let on_control = layout
            .controls(self.touch.controls.diagonals())
            .into_iter()
            .any(|(_, a)| at.0 >= a.x && at.0 < a.x + a.w && at.1 >= a.y && at.1 < a.y + a.h);
        !on_stick && !on_control && at.0 >= x && at.0 < x + w && at.1 >= y && at.1 < y + h
    }

    /// The chat's buttons: dark squares, Send with its word, the arrows with a white triangle;
    /// Down dimmed while the box holds the draft (nothing newer), Up dimmed with no history.
    fn draw_touch_chat_buttons(&self, batch: &mut HudBatch) {
        let Some(buttons) = self.touch_chat_buttons(batch) else {
            return;
        };
        let history = &self.ui.chat.recent;
        let browsing = self
            .ui
            .chat_screen
            .as_ref()
            .is_some_and(|s| s.in_history(history));
        let atlas = &self.gui.atlas;
        for ([x, y, w, h], button) in buttons {
            let usable = match button {
                ChatButton::Older => !history.is_empty(),
                ChatButton::Newer => browsing,
                ChatButton::Send | ChatButton::Paste | ChatButton::Tab => true,
            };
            let a = if usable { 235 } else { 90 };
            let edge = if button == ChatButton::Send {
                rgba(154, 134, 255, 220)
            } else {
                rgba(255, 255, 255, if usable { 170 } else { 90 })
            };
            batch.fill(atlas, x, y, w, h, edge);
            batch.fill(
                atlas,
                x + 1.0,
                y + 1.0,
                w - 2.0,
                h - 2.0,
                rgba(0, 0, 0, 170),
            );
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            if matches!(button, ChatButton::Send | ChatButton::Paste | ChatButton::Tab) {
                let word = match button {
                    ChatButton::Send => "Send",
                    ChatButton::Tab => "Tab",
                    _ => "Paste",
                };
                let label = horizon_client::text::Text::literal(word);
                let tw = atlas.font.width_text(&label);
                batch.text_styled(
                    atlas,
                    &label,
                    (cx - tw / 2.0).round(),
                    (cy - 4.0).round(),
                    u32::MAX,
                    true,
                );
                continue;
            }
            let (r, tall) = (w * 0.28, h * 0.26);
            // Up points up, Down points down (a quad with two corners at the tip).
            let (tip, base) = if button == ChatButton::Older {
                (cy - tall, cy + tall * 0.8)
            } else {
                (cy + tall, cy - tall * 0.8)
            };
            batch.fill_quad(
                atlas,
                [[cx, tip], [cx, tip], [cx + r, base], [cx - r, base]],
                rgba(255, 255, 255, a),
            );
        }
    }

    /// The close button: a dark square with a white X.
    fn draw_touch_close(&self, batch: &mut HudBatch) {
        let Some([x, y, w, h]) = self.touch_close_area(batch) else {
            return;
        };
        let atlas = &self.gui.atlas;
        batch.fill(atlas, x, y, w, h, rgba(255, 255, 255, 170));
        batch.fill(
            atlas,
            x + 1.0,
            y + 1.0,
            w - 2.0,
            h - 2.0,
            rgba(0, 0, 0, 170),
        );
        // Two crossed bars.
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (r, t) = (w * 0.28, 1.1);
        for (dx, dy) in [(1.0f32, 1.0f32), (1.0, -1.0)] {
            let k = t * std::f32::consts::FRAC_1_SQRT_2;
            let n = (-dy * k, dx * k);
            let a = (cx - dx * r, cy - dy * r);
            let b = (cx + dx * r, cy + dy * r);
            batch.fill_quad(
                atlas,
                [
                    [a.0 + n.0, a.1 + n.1],
                    [b.0 + n.0, b.1 + n.1],
                    [b.0 - n.0, b.1 - n.1],
                    [a.0 - n.0, a.1 - n.1],
                ],
                rgba(255, 255, 255, 235),
            );
        }
    }

    // ---- drawing ----

    /// The joystick (or D-pad) and the buttons over the world, while playing, at the Interface
    /// Opacity option's strength.
    pub(super) fn draw_touch(&self, batch: &mut HudBatch) {
        self.draw_touch_close(batch);
        self.draw_touch_chat_buttons(batch);
        self.draw_touch_paste(batch);
        if !self.touch_shown() || self.pad_in_menu() || self.player.is_none() {
            return;
        }
        let atlas = &self.gui.atlas;
        let layout = self.touch_layout(batch);
        let controls = &self.touch.controls;
        let opacity = (self.settings.controller.touch_opacity * 2.0).clamp(0.05, 2.0);
        let alpha = |a: u8| (f32::from(a) * opacity).min(255.0) as u8;
        let white = |a: u8| rgba(255, 255, 255, alpha(a));
        if layout.config.scheme != Scheme::DPad {
            let r = layout.stick_radius();
            // Where the thumb holds it, else where it sits.
            let (origin, knob, sprinting) = controls.stick(&layout).unwrap_or_else(|| {
                let home = layout.stick_home();
                (home, home, false)
            });
            let held = controls.stick(&layout).is_some();
            ring(
                batch,
                atlas,
                origin,
                r,
                2.0,
                white(if held { 140 } else { 90 }),
            );
            disc(batch, atlas, origin, r - 2.0, rgba(0, 0, 0, alpha(55)));
            // The sprint mark above the ring, lit while sprinting (push past the ring for it).
            let mark = (origin.0, origin.1 - r * SPRINT_PUSH);
            disc(
                batch,
                atlas,
                mark,
                3.0,
                if sprinting {
                    rgba(255, 220, 120, alpha(230))
                } else {
                    white(50)
                },
            );
            let knob_colour = if sprinting {
                rgba(255, 220, 120, alpha(210))
            } else {
                white(if held { 180 } else { 110 })
            };
            disc(batch, atlas, knob, r * 0.42, knob_colour);
        }
        for (control, area) in layout.controls(controls.diagonals()) {
            let lit = controls.held(control)
                || (control == Control::Sneak && self.toggles.is_down(SNEAK))
                || (matches!(control, Control::Forward | Control::Sprint) && controls.sprinting());
            let rect = (area.x, area.y, area.w, area.h);
            draw_button(
                batch,
                atlas,
                self.settings.controller.touch_style,
                control,
                rect,
                lit,
                opacity,
            );
        }
    }
}

/// One touch button in the chosen style. Its label (or icon) stays readable at any Interface
/// Opacity: only the button itself fades.
fn draw_button(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    style: ButtonStyle,
    control: Control,
    (x, y, w, h): (f32, f32, f32, f32),
    lit: bool,
    opacity: f32,
) {
    let alpha = |a: u8| (f32::from(a) * opacity).min(255.0) as u8;
    let white = |a: u8| rgba(255, 255, 255, alpha(a));
    let ink = rgba(255, 255, 255, alpha(230).max(190));
    let centre = (x + w / 2.0, y + h / 2.0);
    match style {
        ButtonStyle::Classic => {
            let (edge, fill) = if lit {
                (white(200), white(90))
            } else {
                (white(90), rgba(0, 0, 0, alpha(80)))
            };
            batch.fill(atlas, x, y, w, h, edge);
            batch.fill(atlas, x + 1.0, y + 1.0, w - 2.0, h - 2.0, fill);
            if !icon(batch, atlas, control, centre, w.min(h), ink) {
                label(batch, atlas, control.label(), centre, ink);
            }
        }
        ButtonStyle::Rounded => {
            // Horizon's own colours (horizon_theme::DARK, as the game's menus): violet when held.
            use horizon_theme::DARK as P;
            let r = (w.min(h) * 0.3).min(7.0);
            let (edge, fill) = if lit {
                (horizon(P.accent, alpha(230)), horizon(P.accent, alpha(120)))
            } else {
                (horizon(P.ink_soft, alpha(90)), horizon(P.page, alpha(150)))
            };
            let ink = horizon(P.ink, alpha(235).max(195));
            rounded(batch, atlas, (x, y, w, h), r, edge);
            rounded(
                batch,
                atlas,
                (x + 1.0, y + 1.0, w - 2.0, h - 2.0),
                (r - 1.0).max(0.0),
                fill,
            );
            if !icon(batch, atlas, control, centre, w.min(h), ink) {
                label(batch, atlas, control.label(), centre, ink);
            }
        }
        ButtonStyle::Blocky => {
            let sprite = if lit {
                "gui/sprites/widget/button_highlighted"
            } else {
                "gui/sprites/widget/button"
            };
            let tint = rgba(255, 255, 255, alpha(200).max(60));
            horizon_client::ui::nine_slice_vanilla(batch, atlas, sprite, x, y, w, h, tint);
            let text = if lit {
                rgba(255, 255, 160, 255)
            } else {
                rgba(255, 255, 255, 255)
            };
            if !icon(batch, atlas, control, centre, w.min(h), text) {
                label(batch, atlas, control.label(), centre, text);
            }
        }
    }
}

/// A label centred on `c`, with a shadow.
fn label(batch: &mut HudBatch, atlas: &HudAtlas, text: &str, c: (f32, f32), colour: u32) {
    let w = HudBatch::text_width(atlas, text);
    batch.text(
        atlas,
        text,
        (c.0 - w / 2.0).round(),
        (c.1 - 4.0).round(),
        colour,
        true,
    );
}

/// A rectangle with rounded corners of radius `r`: three bands and four quarter circles, none
/// overlapping (a translucent colour stays even).
fn rounded(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    (x, y, w, h): (f32, f32, f32, f32),
    r: f32,
    colour: u32,
) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    batch.fill(atlas, x + r, y, w - 2.0 * r, h, colour);
    if r <= 0.0 {
        return;
    }
    batch.fill(atlas, x, y + r, r, h - 2.0 * r, colour);
    batch.fill(atlas, x + w - r, y + r, r, h - 2.0 * r, colour);
    let quarter = |batch: &mut HudBatch, c: (f32, f32), start: f32| {
        const STEPS: usize = 6;
        let point = |i: usize| {
            let a = start + i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            [c.0 + r * a.cos(), c.1 + r * a.sin()]
        };
        for i in 0..STEPS {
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

/// A button's symbol (every style, as Bedrock's icons): chevrons for jump, sneak and sprint,
/// arrows for the D-pad, bars for pause, dots for the inventory, a sword for Hit, a target for
/// Use, a speech bubble for Chat, an eye for View, an arrow off for Dismount. False: the button
/// keeps its text.
fn icon(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    control: Control,
    c: (f32, f32),
    size: f32,
    colour: u32,
) -> bool {
    let s = (size * 0.38).clamp(5.0, 12.0);
    let t = (s * 0.28).max(1.5);
    let up = (0.0, -1.0);
    let down = (0.0, 1.0);
    let d = std::f32::consts::FRAC_1_SQRT_2;
    match control {
        Control::Jump | Control::Up => chevron(batch, atlas, c, s, t, up, colour),
        Control::Down => chevron(batch, atlas, c, s, t, down, colour),
        Control::Sneak => {
            // A chevron down onto a line: crouch.
            chevron(batch, atlas, (c.0, c.1 - s * 0.2), s, t, down, colour);
            batch.fill(atlas, c.0 - s / 2.0, c.1 + s * 0.3, s, t, colour);
        }
        Control::Forward => arrow(batch, atlas, c, s, up, colour),
        Control::Back => arrow(batch, atlas, c, s, down, colour),
        Control::Left => arrow(batch, atlas, c, s, (-1.0, 0.0), colour),
        Control::Right => arrow(batch, atlas, c, s, (1.0, 0.0), colour),
        Control::ForwardLeft => arrow(batch, atlas, c, s, (-d, -d), colour),
        Control::ForwardRight => arrow(batch, atlas, c, s, (d, -d), colour),
        Control::Pause => {
            let bw = (s * 0.3).max(1.5);
            batch.fill(atlas, c.0 - bw * 1.5, c.1 - s / 2.0, bw, s, colour);
            batch.fill(atlas, c.0 + bw * 0.5, c.1 - s / 2.0, bw, s, colour);
        }
        Control::Inventory => {
            let dot = t.max(2.0);
            for i in -1..=1 {
                let x = c.0 + i as f32 * dot * 2.0 - dot / 2.0;
                batch.fill(atlas, x, c.1 - dot / 2.0, dot, dot, colour);
            }
        }
        Control::Sprint => {
            // Two chevrons up: faster.
            chevron(batch, atlas, (c.0, c.1 - s * 0.22), s, t, up, colour);
            chevron(batch, atlas, (c.0, c.1 + s * 0.22), s, t, up, colour);
        }
        Control::Attack => {
            // A sword: the blade from bottom left to top right, a crossguard near the hilt.
            let r = s * 0.6;
            stroke(batch, atlas, (c.0 - r, c.1 + r), (c.0 + r, c.1 - r), t, colour);
            let g = (c.0 - r * 0.45, c.1 + r * 0.45);
            let k = r * 0.4;
            stroke(batch, atlas, (g.0 - k, g.1 - k), (g.0 + k, g.1 + k), t, colour);
        }
        Control::Use => {
            // A target: a ring and its centre.
            ring(batch, atlas, c, s * 0.55, t, colour);
            disc(batch, atlas, c, t * 0.9, colour);
        }
        Control::Chat => {
            // A speech bubble: an outlined box with a tail at the bottom left.
            let (w, h) = (s * 1.2, s * 0.8);
            let (x, y) = (c.0 - w / 2.0, c.1 - h / 2.0 - s * 0.1);
            let e = (t * 0.7).max(1.0);
            batch.fill(atlas, x, y, w, e, colour);
            batch.fill(atlas, x, y + h - e, w, e, colour);
            batch.fill(atlas, x, y, e, h, colour);
            batch.fill(atlas, x + w - e, y, e, h, colour);
            let b = y + h;
            batch.fill_quad(
                atlas,
                [[x + w * 0.2, b], [x + w * 0.45, b], [x + w * 0.2, b + s * 0.3], [x + w * 0.2, b + s * 0.3]],
                colour,
            );
        }
        Control::View => {
            // An eye: an outline and its pupil.
            ring(batch, atlas, c, s * 0.6, (t * 0.7).max(1.0), colour);
            disc(batch, atlas, c, s * 0.25, colour);
        }
        Control::Dismount => arrow(batch, atlas, c, s, down, colour),
    }
    true
}

/// A chevron pointing along `dir` (a unit vector), `s` across and `t` thick.
fn chevron(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    c: (f32, f32),
    s: f32,
    t: f32,
    dir: (f32, f32),
    colour: u32,
) {
    let perp = (-dir.1, dir.0);
    let at = |along: f32, side: f32| {
        (
            c.0 + dir.0 * along + perp.0 * side,
            c.1 + dir.1 * along + perp.1 * side,
        )
    };
    let tip = at(s * 0.25, 0.0);
    for side in [-1.0, 1.0] {
        stroke(batch, atlas, at(-s * 0.25, side * s / 2.0), tip, t, colour);
    }
}

/// A line from `a` to `b`, `t` thick.
fn stroke(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    a: (f32, f32),
    b: (f32, f32),
    t: f32,
    colour: u32,
) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy).max(0.001);
    let (nx, ny) = (-dy / len * t / 2.0, dx / len * t / 2.0);
    batch.fill_quad(
        atlas,
        [
            [a.0 + nx, a.1 + ny],
            [b.0 + nx, b.1 + ny],
            [b.0 - nx, b.1 - ny],
            [a.0 - nx, a.1 - ny],
        ],
        colour,
    );
}

/// A solid triangle pointing along `dir`, `s` across.
fn arrow(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    c: (f32, f32),
    s: f32,
    dir: (f32, f32),
    colour: u32,
) {
    let perp = (-dir.1, dir.0);
    let at = |along: f32, side: f32| {
        [
            c.0 + dir.0 * along + perp.0 * side,
            c.1 + dir.1 * along + perp.1 * side,
        ]
    };
    let (tip, l, r) = (
        at(s * 0.45, 0.0),
        at(-s * 0.35, -s / 2.0),
        at(-s * 0.35, s / 2.0),
    );
    batch.fill_quad(atlas, [tip, l, r, r], colour);
}

/// The middle row (GUI px) of the slider under `at`, if any, with a little room above and below.
/// `at` moved onto the nearest of last frame's buttons and sliders when it misses them all by
/// at most 6 GUI pixels: a finger is wider than a mouse pointer, and vanilla's rows have 4-pixel
/// gaps between 20-pixel buttons.
fn snap_to_target(at: (f32, f32)) -> (f32, f32) {
    const REACH: f32 = 6.0;
    let targets = horizon_client::widgets::last_targets();
    let inside = |[x, y, w, h]: [f32; 4]| at.0 >= x && at.0 < x + w && at.1 >= y && at.1 < y + h;
    if targets.iter().any(|t| inside(t.rect)) {
        return at;
    }
    let distance = |[x, y, w, h]: [f32; 4]| {
        let dx = (x - at.0).max(at.0 - (x + w)).max(0.0);
        let dy = (y - at.1).max(at.1 - (y + h)).max(0.0);
        dx.hypot(dy)
    };
    targets
        .iter()
        .map(|t| (distance(t.rect), t.rect))
        .filter(|(d, _)| *d <= REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(at, |(_, [x, y, w, h])| {
            (
                at.0.clamp(x + 1.0, x + w - 1.0),
                at.1.clamp(y + 1.0, y + h - 1.0),
            )
        })
}

/// A finger on the chat's lines lifted within this, without moving, opens the chat.
const CHAT_TAP: std::time::Duration = std::time::Duration::from_millis(300);

/// The button under `at` (last frame's widgets and focus targets): its x, y, w, h.
fn button_at(at: (f32, f32)) -> Option<[f32; 4]> {
    use horizon_client::widgets::{Kind, last, last_targets};
    let inside = |[x, y, w, h]: [f32; 4]| at.0 >= x && at.0 < x + w && at.1 >= y && at.1 < y + h;
    last()
        .iter()
        .filter(|w| w.kind == Kind::Button)
        .map(|w| [w.x, w.y, w.w, w.h])
        .chain(last_targets().iter().filter(|t| t.kind == Kind::Button).map(|t| t.rect))
        .find(|&r| inside(r))
}

fn slider_row(at: (f32, f32)) -> Option<f32> {
    horizon_client::widgets::last_targets()
        .iter()
        .find_map(|t| {
            let [x, y, w, h] = t.rect;
            (matches!(t.kind, horizon_client::widgets::Kind::Slider { .. })
                && at.0 >= x
                && at.0 < x + w
                && at.1 >= y - 3.0
                && at.1 < y + h + 3.0)
                .then_some(y + h / 2.0)
        })
}

/// [`disc`] and [`ring`] for the layout editor.
pub(super) fn disc_at(batch: &mut HudBatch, atlas: &HudAtlas, c: (f32, f32), r: f32, colour: u32) {
    disc(batch, atlas, c, r, colour);
}
pub(super) fn ring_at(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    c: (f32, f32),
    r: f32,
    width: f32,
    colour: u32,
) {
    ring(batch, atlas, c, r, width, colour);
}

/// A filled circle, as a fan of quads.
fn disc(batch: &mut HudBatch, atlas: &HudAtlas, c: (f32, f32), r: f32, colour: u32) {
    const SEGMENTS: usize = 24;
    let point = |i: usize| {
        let a = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        [c.0 + r * a.cos(), c.1 + r * a.sin()]
    };
    for i in 0..SEGMENTS {
        let (p, q) = (point(i), point(i + 1));
        batch.fill_quad(atlas, [[c.0, c.1], p, q, q], colour);
    }
}

/// A circle's outline `width` thick, inside radius `r`.
fn ring(batch: &mut HudBatch, atlas: &HudAtlas, c: (f32, f32), r: f32, width: f32, colour: u32) {
    const SEGMENTS: usize = 32;
    let point = |i: usize, r: f32| {
        let a = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        [c.0 + r * a.cos(), c.1 + r * a.sin()]
    };
    for i in 0..SEGMENTS {
        batch.fill_quad(
            atlas,
            [
                point(i, r),
                point(i + 1, r),
                point(i + 1, r - width),
                point(i, r - width),
            ],
            colour,
        );
    }
}

/// The chat screen's touch buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatButton {
    /// The Tab key: completes the command or name being typed (cycles on further taps).
    Tab,
    Paste,
    Send,
    Older,
    Newer,
}

/// A `horizon_theme` colour (`0xRRGGBB`) in the HUD's encoding.
pub(super) fn horizon(c: u32, a: u8) -> u32 {
    rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, a)
}
