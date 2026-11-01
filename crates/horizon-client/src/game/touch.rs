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
    touch::{Context, Control, Layout, Menu, Play, SPRINT_PUSH, Scheme, TouchControls},
};
use std::time::Instant;
use winit::{
    dpi::PhysicalPosition,
    event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent},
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
}

impl Game<'_> {
    /// The touch controls show and take touches now.
    pub(super) fn touch_shown(&self) -> bool {
        self.settings.controller.touch.shown(self.pad.in_use)
    }

    /// Bedrock's tap interact has no crosshair: the finger aims.
    pub(super) fn touch_hides_crosshair(&self) -> bool {
        self.touch_shown() && self.settings.controller.touch_scheme.taps_aim()
    }

    /// The layout for this GUI, with the buttons the player's state calls for (Up and Down
    /// while flying or swimming, Dismount while riding).
    fn touch_layout(&self, batch: &HudBatch) -> Layout {
        let player = self.player.as_ref();
        let context = Context {
            flying: player.is_some_and(|p| p.flying || p.fluids.was_touching_water),
            riding: self.riding.is_some(),
            hold_uses: self.held().is_some_and(|s| self.use_duration(s) > 0),
        };
        Layout::new(
            batch.width,
            batch.height,
            self.settings.controller.touch_config(),
            context,
        )
    }

    /// `WindowEvent::Touch`.
    pub(super) fn touch_event(&mut self, event_loop: &dyn EventLoopCtl, touch: Touch) {
        // A finger on the screen hands control back from a controller (as the mouse does).
        if touch.phase == TouchPhase::Started {
            self.pad.in_use = false;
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
                TouchPhase::Started => self.touch.controls.menu_down(id, at, now),
                TouchPhase::Moved => self.touch.controls.menu_moved(id, at, now),
                TouchPhase::Ended => self.touch.controls.menu_up(id, now, false),
                TouchPhase::Cancelled => self.touch.controls.menu_up(id, now, true),
            };
            self.touch_menu(event_loop, &batch, out);
        } else {
            let layout = self.touch_layout(&batch);
            let out = match touch.phase {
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
        } else {
            let layout = self.touch_layout(&batch);
            self.touch_follow_finger(&layout, &batch);
            let out = self.touch.controls.frame(&layout, now);
            self.touch_play(&layout, &batch, out);
        }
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
        self.touch
            .controls
            .move_vector(&self.touch_layout(&batch))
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

    fn touch_action(&mut self, action: &'static str, down: bool) {
        let result = if action == DESCEND {
            // Held, not toggled: flying down and dismounting last as long as the finger.
            match key_code(KeyBinds::default_of("key.sneak")) {
                Some(key) => self.mapped_key(key, down, false),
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
                Menu::Wheel(lines) => WindowEvent::MouseWheel {
                    device_id: DeviceId::dummy(),
                    delta: MouseScrollDelta::LineDelta(0.0, lines),
                    phase: TouchPhase::Moved,
                },
            };
            self.handle_window_event(event_loop, id, event);
        }
    }

    // ---- drawing ----

    /// The joystick (or D-pad) and the buttons over the world, while playing, at the Interface
    /// Opacity option's strength.
    pub(super) fn draw_touch(&self, batch: &mut HudBatch) {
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
            ring(batch, atlas, origin, r, 2.0, white(if held { 140 } else { 90 }));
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
                || (control == Control::Forward && controls.sprinting());
            let (edge, fill) = if lit {
                (white(200), white(90))
            } else {
                (white(90), rgba(0, 0, 0, alpha(80)))
            };
            batch.fill(atlas, area.x, area.y, area.w, area.h, edge);
            batch.fill(
                atlas,
                area.x + 1.0,
                area.y + 1.0,
                area.w - 2.0,
                area.h - 2.0,
                fill,
            );
            let label = control.label();
            let w = HudBatch::text_width(atlas, label);
            let (cx, cy) = area.center();
            batch.text(
                atlas,
                label,
                (cx - w / 2.0).round(),
                (cy - 4.0).round(),
                white(230),
                true,
            );
        }
    }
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
