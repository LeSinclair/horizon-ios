//! The iPhone page of Video Settings (`horizon-phone.txt`): presets for the settings that cost
//! a phone the most, and what the game does on its own while it runs: a lower frame rate and
//! resolution when the phone gets hot or Low Power Mode is on, a resolution that follows the
//! frame time, calm menus, and a shorter render distance when memory runs out. The values the
//! presets write are ordinary settings (Max Framerate, Render Distance, Resolution Scale...);
//! what the governor changes is never saved.
use std::fs;
use std::path::Path;

pub use horizon_ios::{DeviceState, Thermal};
/// The system calls behind the page, for the game (which links horizon-ios only on iOS).
pub use horizon_ios as ios;

pub const FILE: &str = "horizon-phone.txt";

/// The iPhone page's presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhonePreset {
    /// 30 FPS, short render distance, lower resolution: the longest play on a charge.
    Battery,
    /// 60 FPS at a medium render distance: stays cool on long sessions.
    Balanced,
    /// 120 FPS (ProMotion) with a shorter render distance and lower resolution.
    Smooth,
    /// 120 FPS at full resolution: the most the phone does, and the warmest.
    Max,
    /// The settings as the player set them.
    #[default]
    Custom,
}

impl PhonePreset {
    pub const ALL: [PhonePreset; 5] = [
        PhonePreset::Battery,
        PhonePreset::Balanced,
        PhonePreset::Smooth,
        PhonePreset::Max,
        PhonePreset::Custom,
    ];
    pub fn name(self) -> &'static str {
        match self {
            PhonePreset::Battery => "battery",
            PhonePreset::Balanced => "balanced",
            PhonePreset::Smooth => "smooth",
            PhonePreset::Max => "max",
            PhonePreset::Custom => "custom",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            PhonePreset::Battery => "Battery Saver",
            PhonePreset::Balanced => "Balanced",
            PhonePreset::Smooth => "Smooth (120 FPS)",
            PhonePreset::Max => "Max",
            PhonePreset::Custom => "Custom",
        }
    }
    pub fn parse(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.name() == s)
            .unwrap_or_default()
    }
    /// What the preset sets, `None` for Custom.
    pub fn values(self) -> Option<PresetValues> {
        let v = |max_fps, render_distance, simulation_distance, resolution_scale, metalfx| {
            Some(PresetValues {
                max_fps,
                render_distance,
                simulation_distance,
                resolution_scale,
                metalfx,
            })
        };
        match self {
            PhonePreset::Battery => v(30, 6, 5, 70, true),
            PhonePreset::Balanced => v(60, 8, 6, 85, true),
            PhonePreset::Smooth => v(120, 6, 5, 70, true),
            PhonePreset::Max => v(120, 8, 8, 100, false),
            PhonePreset::Custom => None,
        }
    }
}

/// The settings a preset writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetValues {
    pub max_fps: i32,
    pub render_distance: i32,
    pub simulation_distance: i32,
    /// Resolution Scale, in percent of the screen.
    pub resolution_scale: u32,
    pub metalfx: bool,
}

/// The largest Screen Margin, in percent.
pub const MAX_MARGIN: u32 = 10;

/// `horizon-phone.txt`.
/// What the volume buttons do in a world (Options › iPhone).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeButtons {
    /// The volume, as everywhere.
    #[default]
    Off,
    /// Either button takes a screenshot.
    Screenshot,
    /// Up: the previous hotbar slot; down: the next.
    Hotbar,
    /// Up: use (place, eat, open); down: attack (mine a tap's worth, hit).
    UseAttack,
    /// Up: jump; down: sneak (on and off, as Toggle Sneak).
    JumpSneak,
    /// Up: swap hands; down: drop the held item.
    SwapDrop,
    /// Either button: the next camera perspective.
    Perspective,
    /// Up: chat; down: the inventory.
    ChatInventory,
}

impl VolumeButtons {
    pub const ALL: [VolumeButtons; 8] = [
        Self::Off,
        Self::Screenshot,
        Self::Hotbar,
        Self::UseAttack,
        Self::JumpSneak,
        Self::SwapDrop,
        Self::Perspective,
        Self::ChatInventory,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Screenshot => "screenshot",
            Self::Hotbar => "hotbar",
            Self::UseAttack => "useAttack",
            Self::JumpSneak => "jumpSneak",
            Self::SwapDrop => "swapDrop",
            Self::Perspective => "perspective",
            Self::ChatInventory => "chatInventory",
        }
    }
    /// The key mappings (`key.*`) volume up and volume down press; `None` for Off.
    pub fn actions(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Self::Off => return None,
            Self::Screenshot => ("key.screenshot", "key.screenshot"),
            Self::Hotbar => ("pad.hotbarPrevious", "pad.hotbarNext"),
            Self::UseAttack => ("key.use", "key.attack"),
            Self::JumpSneak => ("key.jump", "key.sneak"),
            Self::SwapDrop => ("key.swapOffhand", "key.drop"),
            Self::Perspective => ("key.togglePerspective", "key.togglePerspective"),
            Self::ChatInventory => ("key.chat", "key.inventory"),
        })
    }
    pub fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|v| v.name() == s).unwrap_or_default()
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Volume",
            Self::Screenshot => "Screenshot",
            Self::Hotbar => "Hotbar",
            Self::UseAttack => "Use / Attack",
            Self::JumpSneak => "Jump / Sneak",
            Self::SwapDrop => "Swap Hands / Drop",
            Self::Perspective => "Perspective",
            Self::ChatInventory => "Chat / Inventory",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub preset: PhonePreset,
    /// Menus without a world, and screens over a paused one, at 60 frames per second at most.
    pub calm_menus: bool,
    /// MetalFX upscales the world while Resolution Scale is under 100% (instead of stretching).
    pub metalfx: bool,
    /// The resolution goes down (to 60% of Resolution Scale) while frames take too long, and
    /// back up when there is room.
    pub dynamic_resolution: bool,
    /// When iOS says the phone is hot: 60 FPS and 85% resolution, at very hot 30 FPS and 70%.
    pub heat_protection: bool,
    /// While Low Power Mode is on: 30 FPS and 85% resolution.
    pub low_power: bool,
    /// Render Distance goes down by 2 when the app comes close to iOS's memory limit.
    pub memory_guard: bool,
    /// Apple's Metal Performance HUD over the game.
    pub metal_hud: bool,
    /// MetricKit's reports into `Documents/diagnostics`.
    pub diagnostics: bool,
    /// A dot in the corner while playing when heat or Low Power Mode holds the game back.
    pub indicator: bool,
    /// Idle Battery Saver: a minute without input in a world, 10 frames a second and a dimmed
    /// view until the next touch.
    pub idle_saver: bool,
    /// Screenshots go into Photos as well as Files.
    pub screenshots_to_photos: bool,
    /// The battery and the time in the pause menu.
    pub pause_info: bool,
    /// What the volume buttons do in a world.
    pub volume_buttons: VolumeButtons,
    /// While plugged in, the Max preset's values; the settings from before come back when
    /// the cable comes out.
    pub charging_boost: bool,
    /// Follow iOS: its language at the first start, Reduce Motion turns menu animations off.
    pub follow_ios: bool,
    /// With an external display (a TV over AirPlay or a cable) the game shows there, full
    /// screen, and the phone shows chat and where you are; off mirrors the phone.
    pub tv_screen: bool,
    /// Screen Margin X and Y: the HUD and menus keep this far from the left and right edges
    /// (X) and the top and bottom (Y), in percent of the screen's short side (0..=10), on top
    /// of iOS's safe area where that is larger, so nothing sits under rounded corners or a
    /// case's lip. Backgrounds still fill the screen.
    pub screen_margin: [u32; 2],
    /// The launcher picked `preset` for this instance: the game writes its values at the next
    /// start (`take_launcher_preset`).
    /// The newest log lines over the game (for bug reports).
    pub log_viewer: bool,
    /// The game turns with the phone held upright too (portrait).
    pub portrait: bool,
    /// The back camera fills the sky (an AR gimmick).
    pub camera_background: bool,
    pub apply_at_start: bool,
}

impl Default for Phone {
    fn default() -> Self {
        Self {
            preset: PhonePreset::Custom,
            calm_menus: true,
            metalfx: false,
            dynamic_resolution: false,
            heat_protection: true,
            low_power: true,
            memory_guard: true,
            metal_hud: false,
            diagnostics: false,
            indicator: true,
            idle_saver: true,
            screenshots_to_photos: true,
            pause_info: true,
            volume_buttons: VolumeButtons::Off,
            charging_boost: false,
            follow_ios: true,
            tv_screen: true,
            camera_background: false,
            portrait: false,
            log_viewer: false,
            screen_margin: [0, 0],
            apply_at_start: false,
        }
    }
}

fn bool_text(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

impl Phone {
    pub fn load(dir: &Path) -> Self {
        fs::read_to_string(dir.join(FILE))
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }
    pub fn parse(text: &str) -> Self {
        let mut p = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            let flag = |d: bool| match value {
                "true" => true,
                "false" => false,
                _ => d,
            };
            match key.trim() {
                "preset" => p.preset = PhonePreset::parse(value),
                "calmMenus" => p.calm_menus = flag(p.calm_menus),
                "metalfx" => p.metalfx = flag(p.metalfx),
                "dynamicResolution" => p.dynamic_resolution = flag(p.dynamic_resolution),
                "heatProtection" => p.heat_protection = flag(p.heat_protection),
                "lowPowerMode" => p.low_power = flag(p.low_power),
                "memoryGuard" => p.memory_guard = flag(p.memory_guard),
                "metalHud" => p.metal_hud = flag(p.metal_hud),
                "diagnostics" => p.diagnostics = flag(p.diagnostics),
                "indicator" => p.indicator = flag(p.indicator),
                "idleSaver" => p.idle_saver = flag(p.idle_saver),
                "screenshotsToPhotos" => p.screenshots_to_photos = flag(p.screenshots_to_photos),
                "pauseInfo" => p.pause_info = flag(p.pause_info),
                "volumeButtons" => p.volume_buttons = VolumeButtons::parse(value),
                "chargingBoost" => p.charging_boost = flag(p.charging_boost),
                "followIos" => p.follow_ios = flag(p.follow_ios),
                "gameOnTv" => p.tv_screen = flag(p.tv_screen),
                "cameraBackground" => p.camera_background = flag(p.camera_background),
                "portrait" => p.portrait = flag(p.portrait),
                "logViewer" => p.log_viewer = flag(p.log_viewer),
                // `screenMargin` (one for every edge) was before X and Y.
                "screenMargin" | "screenMarginX" | "screenMarginY" => {
                    let axes: &[usize] = match key {
                        "screenMarginX" => &[0],
                        "screenMarginY" => &[1],
                        _ => &[0, 1],
                    };
                    for &i in axes {
                        p.screen_margin[i] =
                            value.parse().unwrap_or(p.screen_margin[i]).min(MAX_MARGIN)
                    }
                }
                "applyAtStart" => p.apply_at_start = flag(p.apply_at_start),
                _ => {}
            }
        }
        p
    }
    pub fn serialize(&self) -> String {
        format!(
            "preset:{}\ncalmMenus:{}\nmetalfx:{}\ndynamicResolution:{}\nheatProtection:{}\nlowPowerMode:{}\nmemoryGuard:{}\nmetalHud:{}\ndiagnostics:{}\nindicator:{}\nidleSaver:{}\nscreenshotsToPhotos:{}\npauseInfo:{}\nvolumeButtons:{}\nchargingBoost:{}\nfollowIos:{}\ngameOnTv:{}\nscreenMarginX:{}\nscreenMarginY:{}\nlogViewer:{}\nportrait:{}\ncameraBackground:{}\napplyAtStart:{}\n",
            self.preset.name(),
            bool_text(self.calm_menus),
            bool_text(self.metalfx),
            bool_text(self.dynamic_resolution),
            bool_text(self.heat_protection),
            bool_text(self.low_power),
            bool_text(self.memory_guard),
            bool_text(self.metal_hud),
            bool_text(self.diagnostics),
            bool_text(self.indicator),
            bool_text(self.idle_saver),
            bool_text(self.screenshots_to_photos),
            bool_text(self.pause_info),
            self.volume_buttons.name(),
            bool_text(self.charging_boost),
            bool_text(self.follow_ios),
            bool_text(self.tv_screen),
            self.screen_margin[0],
            self.screen_margin[1],
            bool_text(self.log_viewer),
            bool_text(self.portrait),
            bool_text(self.camera_background),
            bool_text(self.apply_at_start),
        )
    }
    /// Only on a phone or tablet (or where the file already is): the page is theirs.
    pub fn save(&self, dir: &Path) {
        let path = dir.join(FILE);
        if cfg!(any(target_os = "ios", target_os = "android")) || path.exists() {
            let _ = fs::write(path, self.serialize());
        }
    }
}

/// A preset the launcher picked for this instance, written into the settings now (true when
/// there was one: save them).
pub fn take_launcher_preset(s: &mut crate::settings::Settings) -> bool {
    if !std::mem::take(&mut s.phone.apply_at_start) {
        return false;
    }
    apply_preset(s.phone.preset, s);
    true
}

/// Menu Animations, off while iOS's Reduce Motion is on and Follow iOS Settings too.
pub fn menu_animations(s: &crate::settings::Settings) -> bool {
    s.horizon.menu_animations && !(s.phone.follow_ios && ios::reduce_motion())
}

/// The game's language code for iOS's preferred language, with Follow iOS Settings on
/// (`de-DE` → `de_de`, `zh-Hans` → `zh_cn`); None off iOS or for English (the default).
pub fn ios_language(phone: &Phone) -> Option<String> {
    if !phone.follow_ios {
        return None;
    }
    language_code(&ios::preferred_language()?)
}

/// Languages the game ships (a subset of vanilla's, by the region iOS most often pairs).
const LANGUAGES: &[&str] = &[
    "af_za", "ar_sa", "bg_bg", "ca_es", "cs_cz", "cy_gb", "da_dk", "de_at", "de_ch", "de_de",
    "el_gr", "en_au", "en_ca", "en_gb", "en_nz", "en_us", "es_ar", "es_cl", "es_es", "es_mx",
    "es_uy", "es_ve", "et_ee", "eu_es", "fa_ir", "fi_fi", "fil_ph", "fr_ca", "fr_fr", "ga_ie",
    "gl_es", "he_il", "hi_in", "hr_hr", "hu_hu", "id_id", "is_is", "it_it", "ja_jp", "ka_ge",
    "kk_kz", "ko_kr", "lt_lt", "lv_lv", "ms_my", "mt_mt", "nb_no", "nl_be", "nl_nl", "nn_no",
    "pl_pl", "pt_br", "pt_pt", "ro_ro", "ru_ru", "sk_sk", "sl_si", "sq_al", "sr_sp", "sv_se",
    "th_th", "tr_tr", "uk_ua", "vi_vn", "zh_cn", "zh_hk", "zh_tw",
];

/// iOS's language tag (BCP 47) as a game language code, if the game has it.
pub fn language_code(tag: &str) -> Option<String> {
    let parts: Vec<String> = tag.split(['-', '_']).map(str::to_ascii_lowercase).collect();
    let lang = parts.first()?.as_str();
    if lang == "zh" {
        let script = parts.get(1).map(String::as_str);
        let code = match (script, parts.last().map(String::as_str)) {
            (_, Some("hk" | "mo")) => "zh_hk",
            (Some("hant"), _) | (_, Some("tw")) => "zh_tw",
            _ => "zh_cn",
        };
        return Some(code.to_owned());
    }
    let region = parts.iter().skip(1).find(|p| p.len() == 2).cloned();
    let lang = if lang == "nb" || lang == "no" { "nb" } else { lang };
    let candidates = [
        region.map(|r| format!("{lang}_{r}")),
        Some(format!("{lang}_{lang}")),
        (lang == "en").then(|| "en_us".to_owned()),
        LANGUAGES.iter().find(|c| c.split('_').next() == Some(lang)).map(|c| (*c).to_owned()),
    ];
    let code = candidates.into_iter().flatten().find(|c| LANGUAGES.contains(&c.as_str()))?;
    (code != "en_us").then_some(code)
}

/// Writes `preset`'s values into the settings (Custom changes nothing).
pub fn apply_preset(preset: PhonePreset, s: &mut crate::settings::Settings) {
    s.phone.preset = preset;
    let Some(v) = preset.values() else {
        return;
    };
    s.max_fps = v.max_fps as _;
    s.render_distance = v.render_distance;
    s.simulation_distance = v.simulation_distance;
    s.horizon.resolution_scale = v.resolution_scale;
    s.phone.metalfx = v.metalfx;
    // MetalFX upscales what TAA would have: one at a time.
    if v.resolution_scale < 100 {
        s.horizon.taa = false;
        s.horizon.upscaling = crate::graphics::Upscaling::Native;
    }
}

/// Seconds the phone must stay cooler before the heat protection steps back up.
const COOL_DOWN: f32 = 30.0;
/// The memory guard steps in below this much free memory, in MiB...
const LOW_MEMORY_MIB: u32 = 350;
/// ...at most this often, in seconds.
const MEMORY_COOL_DOWN: f32 = 20.0;
/// The lowest render distance the memory guard goes to.
const MEMORY_MIN_DISTANCE: i32 = 4;
/// How far dynamic resolution goes down, as a fraction of Resolution Scale.
const DYNAMIC_FLOOR: f32 = 0.6;
const DYNAMIC_STEP: f32 = 0.05;
/// Seconds between dynamic resolution steps.
const DYNAMIC_INTERVAL: f32 = 1.0;
/// Seconds between readings of the device's state.
const POLL: f32 = 1.0;

/// What the game does on its own while it runs (never saved).
#[derive(Clone, Debug)]
pub struct Governor {
    pub device: DeviceState,
    /// 0: as set; 1: hot; 2: very hot.
    heat: u8,
    cool_for: f32,
    /// Dynamic resolution's share of Resolution Scale (DYNAMIC_FLOOR..=1).
    dynamic: f32,
    /// The frame's busy time, smoothed, in milliseconds.
    busy: Option<f32>,
    since_step: f32,
    since_poll: f32,
    memory_cool_down: f32,
    /// iOS sent a memory warning (`didReceiveMemoryWarning`) since the guard last looked.
    memory_warned: bool,
}

impl Default for Governor {
    fn default() -> Self {
        Self {
            device: DeviceState::default(),
            heat: 0,
            cool_for: 0.0,
            dynamic: 1.0,
            busy: None,
            since_step: 0.0,
            since_poll: POLL,
            memory_cool_down: 0.0,
            memory_warned: false,
        }
    }
}

impl Governor {
    /// The seconds since the last reading of the device's state when it is time to read it
    /// again (`dt` seconds since the last frame).
    pub fn poll_due(&mut self, dt: f32) -> Option<f32> {
        self.since_poll += dt;
        (self.since_poll >= POLL).then(|| std::mem::take(&mut self.since_poll))
    }
    /// A new reading of the device, `dt` seconds after the previous one. Heat steps the game
    /// down at once and back up one level after `COOL_DOWN` seconds cooler.
    pub fn observe(&mut self, device: DeviceState, phone: &Phone, dt: f32) {
        self.device = device;
        self.memory_cool_down = (self.memory_cool_down - dt).max(0.0);
        let target = if phone.heat_protection {
            match device.thermal {
                Thermal::Nominal | Thermal::Fair => 0,
                Thermal::Serious => 1,
                Thermal::Critical => 2,
            }
        } else {
            0
        };
        if target > self.heat {
            self.heat = target;
            self.cool_for = 0.0;
        } else if target < self.heat {
            self.cool_for += dt;
            if self.cool_for >= COOL_DOWN || !phone.heat_protection {
                self.heat -= 1;
                self.cool_for = 0.0;
            }
        } else {
            self.cool_for = 0.0;
        }
    }
    /// The heat protection's level: 0 as set, 1 hot, 2 very hot.
    pub fn heat(&self) -> u8 {
        self.heat
    }
    fn low_power(&self, phone: &Phone) -> bool {
        phone.low_power && self.device.low_power
    }
    /// The frame cap the governor puts on `limit` (the game's own); `in_world`: playing, not in
    /// a menu without a world or over a paused one.
    pub fn frame_cap(&self, phone: &Phone, limit: i32, in_world: bool) -> i32 {
        let mut cap = limit;
        if phone.calm_menus && !in_world {
            cap = cap.min(60);
        }
        if self.low_power(phone) {
            cap = cap.min(30);
        }
        match self.heat {
            0 => {}
            1 => cap = cap.min(60),
            _ => cap = cap.min(30),
        }
        cap
    }
    /// Seconds without input before the Idle Battery Saver starts.
    pub const IDLE_AFTER: f32 = 60.0;
    /// The Idle Battery Saver's frame cap and how dark the view gets (0..1).
    pub const IDLE_FPS: i32 = 10;
    pub const IDLE_DIM: f32 = 0.55;
    /// Whether the Idle Battery Saver holds the game now: `idle` seconds since the last input,
    /// while playing in a world.
    pub fn idle(phone: &Phone, idle: f32, in_world: bool) -> bool {
        phone.idle_saver && in_world && idle >= Self::IDLE_AFTER
    }
    /// The share of Resolution Scale the world renders at now.
    pub fn resolution(&self, phone: &Phone) -> f32 {
        let mut r = if phone.dynamic_resolution {
            self.dynamic
        } else {
            1.0
        };
        if self.low_power(phone) {
            r *= 0.85;
        }
        r *= match self.heat {
            0 => 1.0,
            1 => 0.85,
            _ => 0.7,
        };
        r.max(0.4)
    }
    /// One frame that kept the game busy for `busy_ms` (its work and the wait for a drawable),
    /// of the `period_ms` a frame may take at the cap, `dt` seconds after the last. Dynamic
    /// resolution steps down while frames take more than 90% of it and back up under 65%;
    /// true when it stepped.
    pub fn frame(&mut self, phone: &Phone, busy_ms: f32, period_ms: f32, dt: f32) -> bool {
        if !phone.dynamic_resolution {
            let stepped = self.dynamic != 1.0;
            self.dynamic = 1.0;
            self.busy = None;
            return stepped;
        }
        let smoothed = match self.busy {
            Some(b) => b + (busy_ms - b) * 0.1,
            None => busy_ms,
        };
        self.busy = Some(smoothed);
        self.since_step += dt;
        if self.since_step < DYNAMIC_INTERVAL {
            return false;
        }
        self.since_step = 0.0;
        let before = self.dynamic;
        if smoothed > period_ms * 0.9 {
            self.dynamic = (self.dynamic - DYNAMIC_STEP).max(DYNAMIC_FLOOR);
        } else if smoothed < period_ms * 0.65 {
            self.dynamic = (self.dynamic + DYNAMIC_STEP).min(1.0);
        }
        // Rounded to the step, so the sizes repeat (and the world's targets aren't remade
        // for a hair's difference).
        self.dynamic = (self.dynamic / DYNAMIC_STEP).round() * DYNAMIC_STEP;
        self.dynamic != before
    }
    /// The render distance the memory guard wants instead of `distance`, once per cool-down,
    /// when the app comes close to iOS's memory limit.
    pub fn memory_distance(&mut self, phone: &Phone, distance: i32) -> Option<i32> {
        let warned = std::mem::take(&mut self.memory_warned);
        let low = warned
            || self
                .device
                .free_memory_mib
                .is_some_and(|free| free < LOW_MEMORY_MIB);
        if !phone.memory_guard || !low || self.memory_cool_down > 0.0 {
            return None;
        }
        let lower = (distance - 2).max(MEMORY_MIN_DISTANCE);
        if lower >= distance {
            return None;
        }
        self.memory_cool_down = MEMORY_COOL_DOWN;
        Some(lower)
    }
    /// iOS's memory warning: the guard acts at once (a warning comes before iOS ends the app).
    pub fn warn_memory(&mut self) {
        self.memory_warned = true;
        self.memory_cool_down = 0.0;
    }
    /// The corner dot's colour while heat or Low Power Mode holds the game back: red very hot,
    /// orange hot, yellow Low Power Mode.
    pub fn indicator(&self, phone: &Phone) -> Option<u32> {
        if !phone.indicator {
            return None;
        }
        match self.heat {
            2 => Some(crate::hud::rgba(0xE0, 0x3E, 0x2F, 0xFF)),
            1 => Some(crate::hud::rgba(0xD9, 0x77, 0x57, 0xFF)),
            _ if self.low_power(phone) => Some(crate::hud::rgba(0xF2, 0xC1, 0x4E, 0xFF)),
            _ => None,
        }
    }
    /// One line for the iPhone page: what the game does now and why.
    pub fn status(&self, phone: &Phone, cap: i32, scale_percent: u32) -> String {
        let mut parts = Vec::new();
        parts.push(if cap >= 260 || cap <= 0 {
            "Now: no frame cap".to_owned()
        } else {
            format!("Now: {cap} FPS cap")
        });
        let res = (scale_percent as f32 * self.resolution(phone)).round() as u32;
        parts.push(format!("{res}% resolution"));
        parts.push(format!("Heat: {}", self.device.thermal.label()));
        if self.device.low_power {
            parts.push("Low Power Mode on".to_owned());
        }
        if let Some(free) = self.device.free_memory_mib {
            parts.push(format!("{:.1} GB free", free as f32 / 1024.0));
        }
        if let Some(battery) = self.device.battery_percent {
            parts.push(if self.device.charging {
                format!("Battery {battery}% (charging)")
            } else {
                format!("Battery {battery}%")
            });
        }
        parts.join(" · ")
    }
}

/// The status line the iPhone page shows (`Governor::status`), set by the game.
static STATUS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_status(line: String) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = line;
}
pub fn status() -> String {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether MetalFX runs on this device (set by the renderer once it has one).
static METALFX: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_metalfx_supported(on: bool) {
    METALFX.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub fn metalfx_supported() -> bool {
    METALFX.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_languages_become_game_codes() {
        assert_eq!(language_code("de-DE").as_deref(), Some("de_de"));
        assert_eq!(language_code("de").as_deref(), Some("de_de"));
        assert_eq!(language_code("pt-BR").as_deref(), Some("pt_br"));
        assert_eq!(language_code("ja-JP").as_deref(), Some("ja_jp"));
        assert_eq!(language_code("ja").as_deref(), Some("ja_jp"));
        assert_eq!(language_code("zh-Hans-CN").as_deref(), Some("zh_cn"));
        assert_eq!(language_code("zh-Hant-TW").as_deref(), Some("zh_tw"));
        assert_eq!(language_code("en-DE").as_deref(), None, "English is the default");
        assert_eq!(language_code("fr-DE").as_deref(), Some("fr_fr"));
        assert_eq!(language_code("xx-YY"), None);
    }

    fn hot(thermal: Thermal) -> DeviceState {
        DeviceState {
            thermal,
            ..Default::default()
        }
    }

    #[test]
    fn round_trips() {
        let p = Phone {
            preset: PhonePreset::Smooth,
            calm_menus: false,
            metalfx: true,
            dynamic_resolution: true,
            heat_protection: false,
            low_power: false,
            memory_guard: false,
            metal_hud: true,
            diagnostics: true,
            indicator: false,
            idle_saver: false,
            screenshots_to_photos: false,
            pause_info: false,
            volume_buttons: VolumeButtons::Hotbar,
            charging_boost: true,
            follow_ios: false,
            tv_screen: false,
            camera_background: true,
            portrait: true,
            log_viewer: true,
            screen_margin: [4, 2],
            apply_at_start: true,
        };
        assert_eq!(Phone::parse(&p.serialize()), p);
        assert_eq!(Phone::parse(""), Phone::default());
    }

    #[test]
    fn presets_write_ordinary_settings() {
        let mut s = crate::settings::Settings::default();
        s.horizon.taa = true;
        apply_preset(PhonePreset::Battery, &mut s);
        assert_eq!(s.max_fps, 30);
        assert_eq!(s.render_distance, 6);
        assert_eq!(s.horizon.resolution_scale, 70);
        assert!(s.phone.metalfx && !s.horizon.taa);
        assert_eq!(s.phone.preset, PhonePreset::Battery);
        // Custom keeps what is there.
        apply_preset(PhonePreset::Custom, &mut s);
        assert_eq!(s.max_fps, 30);
        assert_eq!(s.phone.preset, PhonePreset::Custom);
    }

    #[test]
    fn heat_steps_down_at_once_and_up_after_a_cool_down() {
        let phone = Phone::default();
        let mut g = Governor::default();
        g.observe(hot(Thermal::Critical), &phone, 1.0);
        assert_eq!(g.frame_cap(&phone, 120, true), 30);
        assert_eq!(g.resolution(&phone), 0.7);
        g.observe(hot(Thermal::Fair), &phone, 29.0);
        assert_eq!(g.heat(), 2, "still within the cool-down");
        g.observe(hot(Thermal::Fair), &phone, 1.0);
        assert_eq!(g.heat(), 1);
        assert_eq!(g.frame_cap(&phone, 120, true), 60);
        g.observe(hot(Thermal::Fair), &phone, 30.0);
        assert_eq!(g.heat(), 0);
        assert_eq!(g.frame_cap(&phone, 120, true), 120);
        // A warm spell in between starts the wait again.
        g.observe(hot(Thermal::Serious), &phone, 1.0);
        g.observe(hot(Thermal::Nominal), &phone, 20.0);
        g.observe(hot(Thermal::Serious), &phone, 1.0);
        g.observe(hot(Thermal::Nominal), &phone, 20.0);
        assert_eq!(g.heat(), 1);
    }

    #[test]
    fn heat_protection_off_keeps_the_settings() {
        let phone = Phone {
            heat_protection: false,
            ..Default::default()
        };
        let mut g = Governor::default();
        g.observe(hot(Thermal::Critical), &phone, 1.0);
        assert_eq!(g.frame_cap(&phone, 120, true), 120);
        assert_eq!(g.resolution(&phone), 1.0);
    }

    #[test]
    fn low_power_mode_and_menus_lower_the_cap() {
        let phone = Phone::default();
        let mut g = Governor::default();
        assert_eq!(g.frame_cap(&phone, 120, false), 60);
        assert_eq!(g.frame_cap(&phone, 20, false), 20);
        let calm_off = Phone {
            calm_menus: false,
            ..Default::default()
        };
        assert_eq!(g.frame_cap(&calm_off, 120, false), 120);
        let low = DeviceState {
            low_power: true,
            ..Default::default()
        };
        g.observe(low, &phone, 1.0);
        assert_eq!(g.frame_cap(&phone, 120, true), 30);
        assert_eq!(g.resolution(&phone), 0.85);
    }

    #[test]
    fn dynamic_resolution_follows_the_frame_time() {
        let phone = Phone {
            dynamic_resolution: true,
            ..Default::default()
        };
        let mut g = Governor::default();
        // 16.7 ms frames at a 60 FPS cap: too slow, down a step a second, to the floor.
        let mut steps = 0;
        for _ in 0..1000 {
            if g.frame(&phone, 16.7, 16.7, 0.0167) {
                steps += 1;
            }
        }
        assert_eq!(steps, 8);
        assert!((g.resolution(&phone) - DYNAMIC_FLOOR).abs() < 1e-4);
        // Fast frames: back up to the full resolution.
        for _ in 0..2000 {
            g.frame(&phone, 6.0, 16.7, 0.0167);
        }
        assert_eq!(g.resolution(&phone), 1.0);
        // In between, it stays.
        for _ in 0..200 {
            g.frame(&phone, 13.0, 16.7, 0.0167);
        }
        assert_eq!(g.resolution(&phone), 1.0);
        // Switched off: the full resolution at once.
        for _ in 0..200 {
            g.frame(&phone, 30.0, 16.7, 0.0167);
        }
        assert!(g.resolution(&phone) < 1.0);
        assert!(g.frame(&Phone::default(), 30.0, 16.7, 0.0167));
        assert_eq!(g.resolution(&Phone::default()), 1.0);
    }

    #[test]
    fn memory_guard_lowers_the_distance_once_per_cool_down() {
        let phone = Phone::default();
        let mut g = Governor::default();
        let low = DeviceState {
            free_memory_mib: Some(200),
            ..Default::default()
        };
        assert_eq!(g.memory_distance(&phone, 8), None, "no reading yet");
        g.observe(low, &phone, 1.0);
        assert_eq!(g.memory_distance(&phone, 8), Some(6));
        assert_eq!(g.memory_distance(&phone, 6), None, "cooling down");
        g.observe(low, &phone, MEMORY_COOL_DOWN);
        assert_eq!(g.memory_distance(&phone, 6), Some(4));
        g.observe(low, &phone, MEMORY_COOL_DOWN);
        assert_eq!(g.memory_distance(&phone, 4), None, "already at the floor");
        let plenty = DeviceState {
            free_memory_mib: Some(2000),
            ..Default::default()
        };
        g.observe(plenty, &phone, MEMORY_COOL_DOWN);
        assert_eq!(g.memory_distance(&phone, 8), None);
    }

    #[test]
    fn the_status_line_says_what_runs() {
        let phone = Phone::default();
        let mut g = Governor::default();
        g.observe(
            DeviceState {
                thermal: Thermal::Serious,
                low_power: true,
                free_memory_mib: Some(1536),
                battery_percent: Some(64),
                charging: true,
            },
            &phone,
            1.0,
        );
        let line = g.status(&phone, 30, 100);
        assert_eq!(
            line,
            "Now: 30 FPS cap · 72% resolution · Heat: Hot · Low Power Mode on · 1.5 GB free · Battery 64% (charging)"
        );
    }

    #[test]
    fn the_corner_dot_shows_what_holds_the_game_back() {
        let phone = Phone::default();
        let mut g = Governor::default();
        assert_eq!(g.indicator(&phone), None);
        let low = DeviceState {
            low_power: true,
            ..Default::default()
        };
        g.observe(low, &phone, 1.0);
        assert!(g.indicator(&phone).is_some());
        g.observe(hot(Thermal::Critical), &phone, 1.0);
        let red = g.indicator(&phone);
        assert!(red.is_some());
        let off = Phone {
            indicator: false,
            ..Default::default()
        };
        assert_eq!(g.indicator(&off), None);
    }

    #[test]
    fn the_launchers_preset_is_written_once() {
        let mut s = crate::settings::Settings::default();
        s.phone.preset = PhonePreset::Balanced;
        assert!(!take_launcher_preset(&mut s));
        assert_eq!(s.max_fps, crate::settings::Settings::default().max_fps);
        s.phone.apply_at_start = true;
        assert!(take_launcher_preset(&mut s));
        assert_eq!((s.max_fps, s.render_distance), (60, 8));
        assert!(!s.phone.apply_at_start);
        assert!(!take_launcher_preset(&mut s));
    }
}
