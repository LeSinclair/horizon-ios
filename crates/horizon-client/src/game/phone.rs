//! The iPhone page at run time (`horizon_client::phone`): the device's heat, Low Power Mode and
//! free memory read once a second, the frame cap and world resolution they lower, the display's
//! refresh rate following the cap, dynamic resolution from each frame's time, and the memory
//! guard's shorter render distance (with a toast). Only on iPhone and iPad.
use super::Game;
use horizon_client::hud::HudBatch;
use horizon_client::toasts::SystemToast;
use horizon_client::phone::Governor;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// When the app went to the background (`Some` while there), and when it came back.
/// Save and Exit to Home Screen was pressed: when the closing save is done the app goes to the
/// home screen and ends, instead of the event loop just stopping.
static HOME_AFTER_SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The pause screen's Exit to Home Screen button's label.
const HOME_LABEL: &str = "Save & Exit to Home";

/// Whether the closing save just done was Exit to Home Screen's (once).
pub(super) fn take_home_after_save() -> bool {
    HOME_AFTER_SAVE.swap(false, std::sync::atomic::Ordering::Relaxed)
}

static BACKGROUND: Mutex<(Option<Instant>, Option<Instant>)> = Mutex::new((None, None));

/// Whether the app came back from the background less than `within` ago.
pub(super) fn back_from_background_within(within: Duration) -> bool {
    let b = BACKGROUND.lock().unwrap_or_else(|e| e.into_inner());
    b.1.is_some_and(|t| t.elapsed() < within)
}

/// A server drops a player that sends no keep-alive for 15 s (iOS freezes a backgrounded app).
const SERVER_PATIENCE: Duration = Duration::from_secs(12);

/// The governor runs on iPhone and iPad only: elsewhere the page isn't there.
pub(super) const ON: bool = cfg!(target_os = "ios");

impl Game<'_> {
    /// The frame cap the iPhone page puts on `limit` (the game's own).
    pub(super) fn phone_frame_cap(&self, limit: i32) -> i32 {
        if !ON {
            return limit;
        }
        let in_world = self.title.is_none() && !self.pause;
        let cap = self.phone.frame_cap(&self.settings.phone, limit, in_world);
        if self.phone_idle() {
            cap.min(Governor::IDLE_FPS)
        } else {
            cap
        }
    }

    /// The app went to the background (home screen, app switcher, a call): a world in play
    /// pauses and saves at once, so it is safe if iOS closes the app there, and coming back
    /// lands on the pause menu instead of in the middle of a fight.
    pub(super) fn went_to_background(&mut self) {
        BACKGROUND.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(Instant::now());
        #[cfg(target_os = "ios")]
        self.write_widget_data();
        if !ON || self.title.is_some() || self.player.is_none() {
            return;
        }
        if self.screen == super::Screen::Playing && self.control.is_none() && !self.options.no_pause {
            self.pause_focus = None;
            self.screen = super::Screen::Paused;
            self.capture(false);
            self.mining = None;
        }
        if let Err(e) = self.save_game_with(false) {
            log::warn!("saving on going to the background failed: {e:#}");
        }
    }

    /// Back on screen from the background. Away longer than a server waits for an answer, a
    /// server's connection is gone even if iOS hasn't said so yet: join again now, instead of
    /// the "End of stream" or "Timed out" screen a moment later.
    pub(super) fn came_back(&mut self) -> horizon_client::Result<()> {
        let away = {
            let mut b = BACKGROUND.lock().unwrap_or_else(|e| e.into_inner());
            let away = b.0.take().map(|t| t.elapsed());
            b.1 = Some(Instant::now());
            away
        };
        let Some(away) = away else {
            return Ok(());
        };
        if !ON || !self.external_server() || self.options.split_guest || away < SERVER_PATIENCE {
            return Ok(());
        }
        let Some(retry) = self.rejoin_now() else {
            return Ok(());
        };
        log::info!("Horizon: {} s in the background; joining {} again", away.as_secs(), horizon_client::net::shown_address(&retry.address));
        self.leave_server(Some("Back from the background: joining again".to_owned()))?;
        self.offer_reconnect(Some(retry));
        Ok(())
    }

    /// The app stopped being active without leaving the screen (Control Center, Notification
    /// Centre, a call's banner, Siri): a world in play pauses at once, like going to the
    /// background but without the save (which comes if it really goes there).
    pub(super) fn went_inactive(&mut self) {
        horizon_client::safe_start::playing(false);
        if !ON || self.title.is_some() || self.player.is_none() {
            return;
        }
        if self.screen == super::Screen::Playing && self.control.is_none() && !self.options.no_pause {
            self.pause_focus = None;
            self.screen = super::Screen::Paused;
            self.capture(false);
            self.mining = None;
        }
    }

    /// The Idle Battery Saver holds the game: a minute without input in a world.
    pub(super) fn phone_idle(&self) -> bool {
        let in_world = self.title.is_none() && self.player.is_some();
        let idle = self.last_input.elapsed().as_secs_f32();
        ON && Governor::idle(&self.settings.phone, idle, in_world)
    }

    /// The Idle Battery Saver's dimmed view, until the next touch.
    pub(super) fn draw_idle_dim(&self, batch: &mut HudBatch) {
        if !self.phone_idle() {
            return;
        }
        let a = (Governor::IDLE_DIM * 255.0) as u8;
        let (w, h) = (batch.width as f32, batch.height as f32);
        batch.fill(&self.gui.atlas, 0.0, 0.0, w, h, horizon_client::hud::rgba(0, 0, 0, a));
    }

    /// The world's resolution relative to the window: Resolution Scale, times what the iPhone
    /// page's governor takes off now.
    pub(super) fn world_scale(&self) -> f32 {
        let scale = self.settings.horizon.resolution_scale as f32 / 100.0;
        if ON {
            scale * self.phone.resolution(&self.settings.phone)
        } else {
            scale
        }
    }

    /// The iPhone page's settings that live in the renderer and the system: MetalFX, the
    /// Metal HUD and MetricKit's reports (`apply_ui_settings`).
    pub(super) fn apply_phone_settings(&mut self) {
        if !ON {
            return;
        }
        let phone = &self.settings.phone;
        horizon_client::hud::set_screen_margin(phone.screen_margin[0], phone.screen_margin[1]);
        if let Some(r) = self.renderer.as_mut() {
            r.set_phone(phone.metalfx, phone.metal_hud, phone.camera_background);
        }
        let reports = Self::options_path().with_file_name("diagnostics");
        horizon_client::phone::ios::set_diagnostics(phone.diagnostics.then_some(reports.as_path()));
    }

    /// After each frame: `elapsed` since the last, `busy` the frame's own time (its work and
    /// the wait for a drawable), `gpu` the GPU's time for it where measured.
    pub(super) fn phone_frame(&mut self, elapsed: Duration, busy: Duration, gpu: Option<f32>) {
        if !ON {
            return;
        }
        let dt = elapsed.as_secs_f32().min(1.0);
        let before = self.world_scale();
        if let Some(since) = self.phone.poll_due(dt) {
            let device = horizon_client::phone::ios::device_state();
            self.phone_battery_warning(device.battery_percent, device.charging);
            self.phone.observe(device, &self.settings.phone, since);
            self.phone_memory_guard();
        }
        let cap = self.framerate_limit();
        let period = if (1..260).contains(&cap) {
            1000.0 / cap as f32
        } else {
            1000.0 / 120.0
        };
        let busy = (busy.as_secs_f32() * 1000.0).max(gpu.unwrap_or(0.0));
        self.phone.frame(&self.settings.phone, busy, period, dt);
        // The display refreshes as often as the game draws (ProMotion goes down to 10 Hz).
        horizon_client::phone::ios::set_frame_rate(if (1..260).contains(&cap) { cap as u32 } else { 120 });
        if self.world_scale() != before {
            self.apply_world_post();
        }
        if self.phone_status_due(dt) {
            let line = self.phone.status(
                &self.settings.phone,
                cap,
                self.settings.horizon.resolution_scale,
            );
            horizon_client::phone::set_status(line);
        }
    }

    /// Once a second, the iPhone page's status line is written again.
    fn phone_status_due(&mut self, dt: f32) -> bool {
        self.phone_status_age += dt;
        if self.phone_status_age >= 1.0 {
            self.phone_status_age = 0.0;
            true
        } else {
            false
        }
    }

    /// The memory guard: a shorter render distance, saved, when the app comes close to iOS's
    /// memory limit, with a toast saying so.
    pub(super) fn phone_memory_guard(&mut self) {
        let Some(distance) = self
            .phone
            .memory_distance(&self.settings.phone, self.settings.render_distance)
        else {
            return;
        };
        log::warn!(
            "memory is low ({:?} MiB free): render distance {} -> {distance}",
            self.phone.device.free_memory_mib,
            self.settings.render_distance
        );
        self.settings.render_distance = distance;
        self.settings.phone.preset = horizon_client::phone::PhonePreset::Custom;
        self.settings.save(&Self::options_path());
        self.apply_settings();
        let title = horizon_client::lang::get("Memory is running low");
        let message = horizon_client::lang::tr("Render Distance lowered to %s", &[&distance]);
        match &mut self.phone_toast {
            Some(toast) => toast.reset(title, Some(message.to_string())),
            None => self.phone_toast = Some(SystemToast::new(title, Some(message.to_string()))),
        }
    }

    /// Resolution Scale, anti-aliasing and the iPhone page's share of the resolution, to the
    /// renderer.
    pub(super) fn apply_world_post(&mut self) {
        let scale = self.world_scale();
        let g = &self.settings.horizon;
        if let Some(r) = self.renderer.as_mut() {
            r.set_world_post(scale, g.fxaa, g.taa, g.upscaling.ratio());
        }
    }

    /// The throttle indicator: a small dot in the top right corner while playing, when heat
    /// or Low Power Mode holds the game back (`Governor::indicator`).
    pub(super) fn draw_phone_indicator(&self, batch: &mut HudBatch) {
        if !ON
            || self.title.is_some()
            || self.screen != super::Screen::Playing
            || self.ui.hide_gui
        {
            return;
        }
        let Some(color) = self.phone.indicator(&self.settings.phone) else {
            return;
        };
        let atlas = &self.gui.atlas;
        let (x, y) = (batch.width - 9.0, 4.0);
        batch.fill(atlas, x - 1.0, y - 1.0, 6.0, 6.0, horizon_client::hud::rgba(0, 0, 0, 0x90));
        batch.fill(atlas, x, y, 4.0, 4.0, color);
    }

    /// Right after a Screen Margin change: the margin tinted in Horizon's violet accent, fading out, with a
    /// line where the GUI now ends (fills at the GUI's edges run out over the margin).
    pub(super) fn draw_margin_preview(&self, batch: &mut HudBatch) {
        let a = horizon_client::hud::margin_preview();
        if !ON || a <= 0.0 {
            return;
        }
        let atlas = &self.gui.atlas;
        let tint = super::touch::horizon(horizon_theme::DARK.accent, (a * 110.0) as u8);
        let (w, h) = (batch.width as f32, batch.height as f32);
        // Each strip at an edge bleeds out over the margin beside it.
        let edges = [
            (0.0, 0.0, 1.0, h),
            (w - 1.0, 0.0, 1.0, h),
            (1.0, 0.0, w - 2.0, 1.0),
            (1.0, h - 1.0, w - 2.0, 1.0),
        ];
        for (x, y, sw, sh) in edges {
            batch.fill(atlas, x, y, sw, sh, tint);
        }
        // A brighter line just inside, clear of the edges so it stays 1 px.
        let line = super::touch::horizon(horizon_theme::DARK.accent, (a * 230.0) as u8);
        let lines = [
            (1.0, 1.0, 1.0, h - 2.0),
            (w - 2.0, 1.0, 1.0, h - 2.0),
            (2.0, 1.0, w - 4.0, 1.0),
            (2.0, h - 2.0, w - 4.0, 1.0),
        ];
        for (x, y, sw, sh) in lines {
            batch.fill(atlas, x, y, sw, sh, line);
        }
    }

    /// Battery and Clock: the battery level and the local time in the pause menu's top left
    /// corner (iOS's status bar is hidden in the game).
    pub(super) fn draw_pause_info(&self, batch: &mut HudBatch) {
        if !ON || !self.settings.phone.pause_info || self.title.is_some() {
            return;
        }
        if self.screen != super::Screen::Paused {
            return;
        }
        let time = chrono::Local::now().format("%H:%M").to_string();
        let device = &self.phone.device;
        let line = match device.battery_percent {
            Some(b) => format!("{time}   {b}%"),
            None => time,
        };
        let atlas = &self.gui.atlas;
        // Green while charging, red at 20 % and under.
        let colour = match device.battery_percent {
            _ if device.charging => horizon_client::hud::rgba(120, 230, 120, 255),
            Some(b) if b <= 20 => horizon_client::hud::rgba(255, 110, 90, 255),
            _ => u32::MAX,
        };
        batch.text(atlas, &line, 6.0, 6.0, colour, true);
        // A small battery: an outline, its tip and the level inside.
        if let Some(b) = device.battery_percent {
            let x = 6.0 + HudBatch::text_width(atlas, &line) + 5.0;
            let (w, h) = (16.0, 8.0);
            let white = horizon_client::hud::rgba(255, 255, 255, 220);
            batch.fill(atlas, x, 6.0, w, 1.0, white);
            batch.fill(atlas, x, 6.0 + h - 1.0, w, 1.0, white);
            batch.fill(atlas, x, 6.0, 1.0, h, white);
            batch.fill(atlas, x + w - 1.0, 6.0, 1.0, h, white);
            batch.fill(atlas, x + w, 8.0, 1.5, h - 4.0, white);
            let level = (w - 4.0) * (b.min(100) as f32 / 100.0);
            batch.fill(atlas, x + 2.0, 8.0, level, h - 4.0, colour);
        }
    }

    /// What an invite link joins: the server played on, or this world's Play with Friends
    /// code (`friend:<code>`). None in a world not shared yet, or on a server that is only
    /// reached here (a nearby game, a local address).
    pub(super) fn invite_address(&self) -> Option<String> {
        if self.external_server() {
            let a = self.server_address()?;
            let local = a.starts_with("nearby:") || a.starts_with("127.") || a.starts_with("localhost");
            return (!local).then(|| a.to_owned());
        }
        let code = self.friends_view().code?;
        Some(format!("{}{code}", horizon_client::net::FRIEND))
    }

    /// The pause screen's Invite button, top right (iPhone and iPad): x, y, width, height.
    fn invite_rect(&self, w: f32) -> Option<[f32; 4]> {
        let shown = ON
            && self.screen == super::Screen::Paused
            && self.title.is_none()
            && (self.friends_view().shown || self.invite_address().is_some());
        shown.then(|| [w - 66.0, 6.0, 60.0, 20.0])
    }

    /// Save & Exit to Home (iPhone, pause screen): top right, left of Invite when that shows.
    fn home_rect(&self, w: f32) -> Option<[f32; 4]> {
        if !ON || self.screen != super::Screen::Paused || self.title.is_some() {
            return None;
        }
        let label = horizon_client::text::Text::literal(horizon_client::lang::get(HOME_LABEL));
        let bw = (self.gui.atlas.font.width_text(&label) + 16.0).ceil();
        let right = self.invite_rect(w).map_or(w - 6.0, |r| r[0] - 4.0);
        Some([right - bw, 6.0, bw, 20.0])
    }

    /// F3 (iPhone, pause screen): the debug screen on or off, left of Save & Exit to Home.
    fn f3_rect(&self, w: f32) -> Option<[f32; 4]> {
        let [x, y, _, h] = self.home_rect(w)?;
        Some([x - 4.0 - 28.0, y, 28.0, h])
    }

    pub(super) fn draw_f3_button(&self, batch: &mut HudBatch) {
        let Some([x, y, w, h]) = self.f3_rect(batch.width) else {
            return;
        };
        let hover = horizon_client::ui::hovered(self.cursor, x, y, w, h);
        horizon_client::widgets::record("F3", [x, y, w, h], true);
        horizon_client::ui::button(
            batch,
            &self.gui.atlas,
            x,
            y,
            w,
            h,
            &horizon_client::text::Text::literal("F3"),
            true,
            hover,
        );
    }

    /// A click on the pause screen: true when it was F3's (the debug screen toggles, shown over
    /// the pause menu and after it closes).
    pub(super) fn f3_click(&mut self, w: f32) -> bool {
        let Some([x, y, bw, bh]) = self.f3_rect(w) else {
            return false;
        };
        if !horizon_client::ui::hovered(self.cursor, x, y, bw, bh) {
            return false;
        }
        self.audio.play_button_click();
        self.debug = !self.debug;
        true
    }

    pub(super) fn draw_home_button(&self, batch: &mut HudBatch) {
        let Some([x, y, w, h]) = self.home_rect(batch.width) else {
            return;
        };
        let hover = horizon_client::ui::hovered(self.cursor, x, y, w, h);
        horizon_client::widgets::record(HOME_LABEL, [x, y, w, h], true);
        horizon_client::ui::button(
            batch,
            &self.gui.atlas,
            x,
            y,
            w,
            h,
            &horizon_client::text::Text::literal(horizon_client::lang::get(HOME_LABEL)),
            true,
            hover,
        );
    }

    /// A click on the pause screen: true when it was Save & Exit to Home's. The world saves
    /// (or the server is left) as when the app is closed, then the home screen shows.
    pub(super) fn home_click(&mut self, w: f32) -> horizon_client::Result<bool> {
        let Some([x, y, bw, bh]) = self.home_rect(w) else {
            return Ok(false);
        };
        if !horizon_client::ui::hovered(self.cursor, x, y, bw, bh) {
            return Ok(false);
        }
        self.audio.play_button_click();
        HOME_AFTER_SAVE.store(true, std::sync::atomic::Ordering::Relaxed);
        self.begin_closing_save(true)?;
        Ok(true)
    }

    pub(super) fn draw_invite_button(&self, batch: &mut HudBatch) {
        let Some([x, y, w, h]) = self.invite_rect(batch.width) else {
            return;
        };
        let hover = horizon_client::ui::hovered(self.cursor, x, y, w, h);
        horizon_client::widgets::record("Invite", [x, y, w, h], true);
        horizon_client::ui::button(
            batch,
            &self.gui.atlas,
            x,
            y,
            w,
            h,
            &horizon_client::text::Text::literal(horizon_client::lang::get("Invite")),
            true,
            hover,
        );
    }

    /// A click on the pause screen: true when it was the Invite button's.
    pub(super) fn invite_click(&mut self, w: f32) -> bool {
        let Some([x, y, bw, bh]) = self.invite_rect(w) else {
            return false;
        };
        if !horizon_client::ui::hovered(self.cursor, x, y, bw, bh) {
            return false;
        }
        self.audio.play_button_click();
        self.invite();
        true
    }

    /// Invite: the share sheet with a `horizonmc://` link and its QR code. In a world not
    /// shared yet, Play with Friends starts first (its code is the link's).
    pub(super) fn invite(&mut self) {
        use horizon_client::phone::ios;
        match self.invite_address() {
            Some(address) => {
                let link = ios::invite_link(&address);
                let message = format!("Join me in Horizon! Tap to join: {link}");
                if !ios::share_invite(&message, &link) {
                    use horizon_client::clipboard::Clipboard;
                    self.clipboard.set(&link);
                    self.phone_notice("Invite", "Invite link copied");
                }
            }
            None if !self.external_server() => match self.friends_start() {
                Ok(()) => self.phone_notice("Invite", "Making your invite: tap Invite again in a moment"),
                Err(e) => self.phone_notice("Invite failed", &e.to_string()),
            },
            None => self.phone_notice("Invite", "This server can't be shared"),
        }
    }

    /// Live Log (For Bug Reports): the newest log lines, small, in the bottom left corner,
    /// warnings yellow and errors red.
    pub(super) fn draw_log_viewer(&self, batch: &mut HudBatch) {
        if !self.settings.phone.log_viewer {
            return;
        }
        let (w, h) = (batch.width as f32, batch.height as f32);
        use horizon_client::hud::rgba;
        let lines = horizon_client::logging::recent(10);
        let atlas = &self.gui.atlas;
        let line_h = 9.0;
        let top = h - 40.0 - line_h * lines.len() as f32;
        let width = (w * 0.6).max(120.0);
        batch.fill(atlas, 2.0, top - 2.0, width, line_h * lines.len() as f32 + 4.0, rgba(0, 0, 0, 140));
        for (i, (level, text)) in lines.iter().enumerate() {
            let colour = match level {
                log::Level::Error => rgba(255, 110, 90, 255),
                log::Level::Warn => rgba(255, 220, 100, 255),
                _ => rgba(230, 230, 230, 255),
            };
            let mut text = text.clone();
            while text.len() > 4 && atlas.font.width(&text) > width - 6.0 {
                let cut = text.char_indices().nth_back(1).map_or(0, |(i, _)| i);
                text.truncate(cut);
            }
            batch.text(atlas, &text, 4.0, top + i as f32 * line_h, colour, true);
        }
    }

    /// Low battery: at 20 % and again at 10 % (not charging) the world is saved and a notice
    /// suggests the Battery Saver preset, once each until the phone is charged.
    fn phone_battery_warning(&mut self, level: Option<u8>, charging: bool) {
        use std::sync::atomic::{AtomicU8, Ordering};
        /// The last level warned at (100: none since charging).
        static WARNED: AtomicU8 = AtomicU8::new(100);
        let Some(level) = level else {
            return;
        };
        if charging || level > 25 {
            WARNED.store(100, Ordering::Relaxed);
            return;
        }
        let step = if level <= 10 { 10 } else if level <= 20 { 20 } else { return };
        if WARNED.load(Ordering::Relaxed) <= step || self.player.is_none() {
            return;
        }
        WARNED.store(step, Ordering::Relaxed);
        let saved = self.remote.is_none() && self.save_game_with(false).is_ok();
        let preset = horizon_client::phone::PhonePreset::Battery;
        let on_saver = self.settings.phone.preset == preset;
        let line = match (saved, on_saver) {
            (true, true) => format!("World saved. {level}% left: plug in soon"),
            (true, false) => "World saved. Battery Saver (Video Settings › iPhone) lasts longer".to_owned(),
            (false, true) => format!("{level}% left: plug in soon"),
            (false, false) => "Battery Saver (Video Settings › iPhone) lasts longer".to_owned(),
        };
        self.phone_notice(&format!("Battery {level}%"), &line);
    }

    /// A short notice in the phone's toast slot (screenshot saved, emote set, …).
    pub(super) fn phone_notice(&mut self, title: &str, message: &str) {
        let title = horizon_client::lang::get(title);
        match &mut self.phone_toast {
            Some(toast) => toast.reset(title, Some(message.to_string())),
            None => self.phone_toast = Some(SystemToast::new(title, Some(message.to_string()))),
        }
    }

    /// The memory guard's toast, in the first slot the others leave free.
    pub(super) fn draw_phone_toast(&mut self, batch: &mut HudBatch) {
        if self.phone_toast.is_none() {
            return;
        }
        let title = self.title.as_ref().is_some_and(|t| t.has_toast());
        let used = self.toast_slots_used() | u32::from(title);
        let multiplier = f64::from(self.settings.notification_display_time);
        let sound = super::narrator::draw_toast(
            &mut self.phone_toast,
            used,
            multiplier,
            &self.gui.atlas,
            batch,
            self.ui.hide_gui,
        );
        if let Some(show) = sound {
            let event = if show { "ui.toast.in" } else { "ui.toast.out" };
            self.audio
                .play(&format!("minecraft:{event}"), None, 1.0, 1.0);
        }
    }
}
