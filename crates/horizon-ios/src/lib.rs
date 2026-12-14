//! iPhone and iPad support that needs Objective-C calls, kept out of the crates that forbid unsafe
//! code: controllers through Apple's GameController framework (gilrs has no iOS backend), and the
//! Performance page's system parts: thermal state, Low Power Mode and free memory, the display's
//! frame rate range (ProMotion), MetalFX upscaling, the Metal Performance HUD and MetricKit.
//!
//! Every function here exists on every platform so callers need no `cfg`; off iOS they report
//! nothing.

/// One controller's state now, in the positional layout Horizon's pads use (`gamepad::Button`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PadReading {
    /// South (A / ×), East (B / ○), West (X / □), North (Y / △).
    pub face: [bool; 4],
    /// Left and right bumpers (LB / L1, RB / R1).
    pub bumpers: [bool; 2],
    /// Left and right triggers, 0..1.
    pub triggers: [f32; 2],
    /// View / Share / Create and Menu / Options.
    pub select: bool,
    pub start: bool,
    /// Left and right stick clicks.
    pub stick_clicks: [bool; 2],
    /// Up, down, left, right.
    pub dpad: [bool; 4],
    /// The sticks, -1..1, up positive.
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub kind: PadKind,
}

/// Which symbols the controller has on its buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadKind {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
}

impl PadKind {
    /// From the controller's `productCategory` ("DualSense", "DualShock 4", "Xbox One",
    /// "Switch Pro Controller", "MFi", ...).
    pub fn of_category(category: &str) -> Self {
        let c = category.to_ascii_lowercase();
        if c.contains("dualsense") || c.contains("dualshock") {
            PadKind::PlayStation
        } else if c.contains("switch") || c.contains("joy-con") || c.contains("nintendo") {
            PadKind::Nintendo
        } else {
            PadKind::Xbox
        }
    }
}

/// The controller the player is using: the one the system calls current, else the first
/// connected one with a full gamepad profile, with its product category. `None` without one
/// (and always off iOS).
pub fn read_pad() -> Option<(PadReading, String)> {
    imp::read_pad()
}

/// Open a link in the system browser (Safari). Call it on the main thread. Off iOS: false.
pub fn open_url(url: &str) -> bool {
    imp::open_url(url)
}

/// Put text on the system clipboard (UIPasteboard), to paste elsewhere. Off iOS: false.
pub fn copy_text(text: &str) -> bool {
    imp::copy_text(text)
}

/// The system clipboard's text (UIPasteboard), `None` when it holds none. iOS shows its
/// "pasted from" banner the first time. Off iOS: `None`.
pub fn paste_text() -> Option<String> {
    imp::paste_text()
}

/// The app's version (`CFBundleShortVersionString`, e.g. "0.3.1"; test builds "0.3.0.57").
/// Off iOS: `None`.
pub fn app_version() -> Option<String> {
    imp::app_version()
}

/// Hand an update's .ipa to the sideloading app that installed Horizon: SideStore
/// (`sidestore://install?url=`), else AltStore (`altstore://install?url=`), which download,
/// sign and install it over this one (worlds and settings stay). Neither installed: `false`.
pub fn install_update(ipa_url: &str) -> bool {
    imp::install_update(ipa_url)
}

/// A home screen quick action (long press on the app's icon; `UIApplicationShortcutItems`),
/// a Siri suggestion, or an invite link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickAction {
    /// Open the world played last.
    ContinueWorld,
    /// Join the server joined last.
    JoinServer,
    /// An invite link was opened: join this address (a server, `host:port`, or `friend:<code>`).
    Join(String),
}

/// The URL scheme of invite links (Info.plist `CFBundleURLTypes`).
pub const INVITE_SCHEME: &str = "horizonmc";

/// An invite link for `address`: `horizonmc://join?server=<address>`.
pub fn invite_link(address: &str) -> String {
    let mut out = format!("{INVITE_SCHEME}://join?server=");
    for b in address.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The home screen widget's link that opens the world played last.
pub const CONTINUE_LINK: &str = "horizonmc://continue";

/// The address in an invite link, `None` for any other URL.
pub fn parse_invite(url: &str) -> Option<String> {
    let rest = url.strip_prefix(INVITE_SCHEME)?.strip_prefix("://join")?;
    let query = rest.trim_start_matches('/').strip_prefix('?')?;
    let value = query.split('&').find_map(|kv| kv.strip_prefix("server="))?;
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    let address = String::from_utf8(out).ok()?.trim().to_owned();
    // Something to connect to, nothing that could be a command.
    let ok = !address.is_empty()
        && address.len() <= 300
        && address.chars().all(|c| c.is_ascii_graphic());
    ok.then_some(address)
}

/// The share sheet with an invite message and a QR code of `link`. Off iOS: false.
pub fn share_invite(message: &str, link: &str) -> bool {
    imp::share_invite(message, link)
}

/// A volume button press, while the buttons are the game's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeStep {
    Up,
    Down,
}

/// An iPad's hardware mouse since the last poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MouseState {
    /// Movement in points (y down).
    pub delta: (f64, f64),
    /// Scroll wheel steps (up positive).
    pub scroll: f64,
    /// Left, right, middle.
    pub buttons: [bool; 3],
}

/// Before the event loop starts: notices a launch from a quick action. Off iOS: nothing.
pub fn early_setup() {
    imp::early_setup()
}

/// Once the window is there: quick actions while the app runs come through too.
pub fn watch_shortcuts() {
    imp::watch_shortcuts()
}

/// The quick action the app was opened with (or sent since), once.
pub fn take_quick_action() -> Option<QuickAction> {
    imp::take_quick_action()
}

/// A screenshot (a PNG) into Photos too. iOS asks the player once (NSPhotoLibraryAddUsageDescription).
pub fn save_to_photos(path: &std::path::Path) -> bool {
    imp::save_to_photos(path)
}

/// The volume buttons become game input (true) or the volume again (false). While on, iOS's
/// volume pop-up stays hidden and the volume is put back after each press.
pub fn set_volume_buttons(on: bool) {
    imp::set_volume_buttons(on)
}

/// A volume button press since the last call, while `set_volume_buttons(true)`.
pub fn take_volume_step() -> Option<VolumeStep> {
    imp::take_volume_step()
}

/// An iPad's pointer locked to the game (hidden, movement only) or free.
pub fn set_pointer_locked(on: bool) {
    imp::set_pointer_locked(on)
}

/// The hardware mouse's movement, scrolling and buttons since the last call; `None` without one.
pub fn poll_mouse() -> Option<MouseState> {
    imp::poll_mouse()
}

/// Which of `codes` (HID usage codes, as GCKeyCode) are held on a hardware keyboard; `None`
/// without one.
pub fn keys_down(codes: &[u16]) -> Option<Vec<u16>> {
    imp::keys_down(codes)
}

/// Let the game's sound play alongside other apps' audio (a Discord or FaceTime call, music)
/// instead of cutting it off: AVAudioSession's Ambient category. Without it the app gets iOS's
/// default SoloAmbient, which interrupts other apps as soon as the game's audio starts. Like
/// most games, Ambient goes quiet with the silent switch. Call it before any audio starts.
/// Off iOS: false.
pub fn mix_audio_with_others() -> bool {
    imp::mix_audio_with_others()
}

/// Once the game's window exists (on the main thread): the display runs at its highest refresh
/// rate (120 Hz with ProMotion) instead of 60, and the on-screen keyboard types exactly what is
/// pressed (no autocorrection, capitals or smart quotes: server addresses, commands and seeds).
/// Off iOS: nothing.
pub fn window_ready() {
    imp::request_high_frame_rate();
    imp::plain_keyboard();
}

/// The system resolver's reply to an SRV question for `name` (a Minecraft server's
/// `_minecraft._tcp` redirect), as the DNS message it received. An app on an iPhone can't read
/// the name servers from `/etc/resolv.conf`, so the protocol asks through this. Off iOS: None.
pub fn dns_query_srv(name: &str) -> Option<Vec<u8>> {
    imp::dns_query_srv(name)
}

/// How hot the device runs (`NSProcessInfo.thermalState`): iOS slows the chips down from Serious.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Thermal {
    #[default]
    Nominal,
    Fair,
    Serious,
    Critical,
}

impl Thermal {
    /// From `NSProcessInfoThermalState` (0..=3).
    pub fn of_state(state: isize) -> Self {
        match state {
            ..=0 => Thermal::Nominal,
            1 => Thermal::Fair,
            2 => Thermal::Serious,
            _ => Thermal::Critical,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Thermal::Nominal => "Cool",
            Thermal::Fair => "Warm",
            Thermal::Serious => "Hot",
            Thermal::Critical => "Very hot",
        }
    }
}

/// What the system says about the device now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceState {
    pub thermal: Thermal,
    /// Low Power Mode (Settings › Battery).
    pub low_power: bool,
    /// Memory the app may still take before iOS closes it (`os_proc_available_memory`), in MiB.
    pub free_memory_mib: Option<u32>,
    /// The battery's charge in percent (`UIDevice.batteryLevel`), where known.
    pub battery_percent: Option<u8>,
    /// Plugged in: charging, or full on the charger.
    pub charging: bool,
}

/// Thermal state, Low Power Mode and free memory now. Off iOS: all calm, memory unknown.
pub fn device_state() -> DeviceState {
    imp::device_state()
}

/// The display link's `CAFrameRateRange` (minimum, maximum, preferred) for a frame cap: the
/// display slows down with the game instead of refreshing at 120 Hz for 30 frames a second.
pub fn frame_rate_range(fps: u32) -> (f32, f32, f32) {
    let fps = fps.clamp(10, 120) as f32;
    ((fps * 2.0 / 3.0).max(10.0).round(), fps, fps)
}

/// The display's refresh rate follows a frame cap of `fps` (120 and above: ProMotion's
/// fastest). Call it on the main thread, after `window_ready`. Off iOS: nothing.
pub fn set_frame_rate(fps: u32) {
    imp::set_frame_rate(fps)
}

/// Apple's Metal Performance HUD (frame rate, GPU time, memory) over the game, through the
/// layer's `developerHUDProperties` (iOS 16). False where it can't be set (and off iOS).
pub fn set_metal_hud(surface: &wgpu::Surface<'_>, on: bool) -> bool {
    imp::set_metal_hud(surface, on)
}

/// Physical pixels the on-screen keyboard covers at the bottom of the screen (0 while hidden,
/// and off iOS). Main thread.
pub fn keyboard_height() -> f32 {
    imp::keyboard_height()
}

/// Camera Sky: the back camera's picture behind the game's (see-through) sky, or not. Call it
/// on the main thread after each resize too (the picture follows the window). Off iOS: false.
pub fn set_camera_background(surface: &wgpu::Surface<'_>, on: bool) -> bool {
    imp::set_camera_background(surface, on)
}

/// MetricKit's reports (a day's CPU, GPU, memory, heat and battery use, and diagnostics of hangs
/// and crashes) are written as JSON into `dir` as iOS delivers them; `None` stops. Off iOS: false.
pub fn set_diagnostics(dir: Option<&std::path::Path>) -> bool {
    imp::set_diagnostics(dir)
}

/// A tap of the Taptic Engine (`UIImpactFeedbackGenerator`, `UISelectionFeedbackGenerator`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Haptic {
    /// A touch button pressed, a block placed, a swing.
    Light,
    /// A block broken.
    Medium,
    /// Taking damage.
    Heavy,
    /// A hotbar slot picked.
    Selection,
}

/// Play a haptic tap. Call it on the main thread. Off iOS: nothing.
pub fn haptic(kind: Haptic) {
    imp::haptic(kind)
}

/// Core Motion's device motion (gyroscope and accelerometer, fused) starts or stops, for gyro
/// aiming. False where there is no gyroscope (and off iOS).
pub fn set_gyro(on: bool) -> bool {
    imp::set_gyro(on)
}

/// The device's motion now: how fast it turns and which way is down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    /// Rotation rate around the device's x, y and z axes (x to the right and y up in portrait,
    /// z out of the screen), radians a second, right-handed.
    pub rate: [f64; 3],
    /// Gravity in the device's axes, in g.
    pub gravity: [f64; 3],
}

impl Motion {
    /// Which landscape side is down: 1 with the portrait right edge (+x) up, -1 with it down;
    /// `None` while the phone lies too flat to tell (keep the last).
    pub fn side(&self) -> Option<f32> {
        let x = self.gravity[0];
        (x.abs() > 0.3).then_some(if x < 0.0 { 1.0 } else { -1.0 })
    }
    /// The view's turn the motion asks for, radians a second: [to the right, downwards]. Turning
    /// the phone left or right about the world's vertical turns the view the same way; tilting
    /// its top edge away from the player looks down (the phone is a window onto the world, as
    /// a camera's view). `side` is [`Motion::side`]'s.
    pub fn look(&self, side: f32) -> [f32; 2] {
        let g = self.gravity;
        let len = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
        if len < 0.1 {
            return [0.0, 0.0];
        }
        let up = g.map(|v| -v / len);
        let left = self.rate[0] * up[0] + self.rate[1] * up[1] + self.rate[2] * up[2];
        let look_down = self.rate[1] * f64::from(side);
        [-left as f32, look_down as f32]
    }
}

/// The device's motion since `set_gyro(true)`, once Core Motion has a reading. Off iOS: None.
pub fn motion() -> Option<Motion> {
    imp::motion()
}

/// MetalFX's spatial upscaler: the world, rendered smaller, upscaled to the screen's size by
/// Apple's own scaler (sharper than stretching it). Keeps its scaler between frames.
/// The share sheet (AirDrop, Files, Messages...) for the file at `path`. On the main thread.
pub fn share_file(path: &std::path::Path) -> bool {
    imp::share_file(path)
}

/// From now on, .zip files opened with Horizon (AirDrop, Files' share button) are copied into
/// `saves`. On the main thread.
pub fn watch_opened_files(saves: &std::path::Path) {
    imp::watch_opened_files(saves)
}

/// Import World: the Files picker for world .zips, copied into the saves folder
/// `watch_opened_files` named (`take_opened` turns true). On the main thread.
pub fn pick_world_zips() -> bool {
    imp::pick_world_zips()
}

/// Whether a file was opened with Horizon since the last call (the world list unpacks it).
pub fn take_opened() -> bool {
    imp::take_opened()
}

pub struct MetalFx(imp::MetalFx);

impl Default for MetalFx {
    fn default() -> Self {
        Self::new()
    }
}

impl MetalFx {
    pub fn new() -> Self {
        Self(imp::MetalFx::default())
    }
    /// Whether MetalFX can run on `device` (iOS 16 on an A13 or later, at Metal). Off iOS: false.
    pub fn supported(device: &wgpu::Device) -> bool {
        imp::MetalFx::supported(device)
    }
    /// Records the upscale of `input` (the world, sampled) into `output` (the screen's size;
    /// RENDER_ATTACHMENT, TEXTURE_BINDING and STORAGE_BINDING, Rgba16Float) into `encoder`, a
    /// fresh encoder used for nothing else (wgpu doesn't allow mixing its own commands with
    /// Metal's in one). False when nothing was recorded: no MetalFX here, or it failed once,
    /// and the caller stretches the world itself.
    pub fn upscale(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) -> bool {
        self.0.upscale(device, encoder, input, output)
    }
}

// ---- iOS settings, ⌘ commands, Siri, external display, nearby play ----

/// Settings › Accessibility › Motion › Reduce Motion.
pub fn reduce_motion() -> bool {
    imp::reduce_motion()
}

/// Dark mode on (`Some(true)`), light (`Some(false)`), unknown off iOS.
pub fn dark_mode() -> Option<bool> {
    imp::dark_mode()
}

/// The first preferred language as iOS writes it (`de-DE`).
pub fn preferred_language() -> Option<String> {
    imp::preferred_language()
}

/// Offer ⌘ + key commands with titles (an iPad lists them while ⌘ is held).
pub fn set_key_commands(commands: &[(&str, &str)]) {
    imp::set_key_commands(commands)
}

/// The keys of the ⌘ commands pressed since the last call.
pub fn take_key_commands() -> Vec<String> {
    imp::take_key_commands()
}

/// Siri suggestions and Spotlight: what the player does now (`continue-world`, `join-server`).
pub fn donate_activity(kind: &str, title: &str) {
    imp::donate_activity(kind, title)
}

/// Text full screen on the phone while the game is on an external display (`None` hides it).
pub fn set_companion(text: Option<&str>) {
    imp::set_companion(text)
}

/// Nearby play: advertise the world open to LAN on `port`.
pub fn nearby_host(name: &str, port: u16) {
    imp::nearby_host(name, port)
}

pub fn nearby_stop_hosting() {
    imp::nearby_stop_hosting()
}

/// Nearby play: look for hosts (on while the multiplayer screen is open).
pub fn nearby_browse(on: bool) {
    imp::nearby_browse(on)
}

/// The nearby hosts found: id and name.
pub fn nearby_hosts() -> Vec<(u32, String)> {
    imp::nearby_hosts()
}

/// Join nearby host `id`: the local address for the game to connect to.
pub fn nearby_join(id: u32) -> Result<String, String> {
    imp::nearby_join(id)
}

// ---- the launcher's extras: skin pictures, the home screen icon, the widget's folder ----

/// Show a picker for one PNG: Photos (`photos`) or Files. The bytes come later through
/// `take_picked_image`. On the main thread; false off iOS.
pub fn pick_image(photos: bool) -> bool {
    imp::pick_image(photos)
}

/// The PNG a picker brought back since the last call, or why it couldn't.
pub fn take_picked_image() -> Option<Result<Vec<u8>, String>> {
    imp::take_picked_image()
}

/// Change the home screen icon: `None` the main one, else an alternate (`AppIcon-<name>` in the
/// asset catalog). iOS shows a short notice itself. On the main thread.
pub fn set_app_icon(name: Option<&str>) -> bool {
    imp::set_app_icon(name)
}

/// The alternate icon in use, `None` for the main one.
pub fn app_icon() -> Option<String> {
    imp::app_icon()
}

/// The App Group folder the home screen widget reads, when the app has one.
pub fn app_group_dir() -> Option<std::path::PathBuf> {
    imp::app_group_dir()
}

/// Close the app the way the home gesture does: back to the home screen, then the process ends
/// (about half a second later). Elsewhere the process ends at once. Call it with everything
/// saved; on the main thread.
pub fn go_home() -> ! {
    imp::go_home()
}

#[cfg(not(target_os = "ios"))]
mod imp {
    pub fn go_home() -> ! {
        std::process::exit(0)
    }
    pub fn haptic(_kind: super::Haptic) {}
    pub fn share_invite(_message: &str, _link: &str) -> bool {
        false
    }
    pub fn pick_world_zips() -> bool {
        false
    }
    pub fn share_file(_path: &std::path::Path) -> bool {
        false
    }
    pub fn watch_opened_files(_saves: &std::path::Path) {}
    pub fn take_opened() -> bool {
        false
    }
    pub fn set_gyro(_on: bool) -> bool {
        false
    }
    pub fn motion() -> Option<super::Motion> {
        None
    }
    pub fn request_high_frame_rate() {}
    pub fn device_state() -> super::DeviceState {
        super::DeviceState::default()
    }
    pub fn set_frame_rate(_fps: u32) {}
    pub fn set_metal_hud(_surface: &wgpu::Surface<'_>, _on: bool) -> bool {
        false
    }
    pub fn set_camera_background(_surface: &wgpu::Surface<'_>, _on: bool) -> bool {
        false
    }
    pub fn keyboard_height() -> f32 {
        0.0
    }
    pub fn set_diagnostics(_dir: Option<&std::path::Path>) -> bool {
        false
    }
    #[derive(Default)]
    pub struct MetalFx;
    impl MetalFx {
        pub fn supported(_device: &wgpu::Device) -> bool {
            false
        }
        pub fn upscale(
            &mut self,
            _device: &wgpu::Device,
            _encoder: &mut wgpu::CommandEncoder,
            _input: &wgpu::Texture,
            _output: &wgpu::Texture,
        ) -> bool {
            false
        }
    }
    pub fn plain_keyboard() {}
    pub fn dns_query_srv(_name: &str) -> Option<Vec<u8>> {
        None
    }
    pub fn mix_audio_with_others() -> bool {
        false
    }
    pub fn read_pad() -> Option<(super::PadReading, String)> {
        None
    }
    pub fn open_url(_url: &str) -> bool {
        false
    }
    pub fn copy_text(_text: &str) -> bool {
        false
    }
    pub fn paste_text() -> Option<String> {
        None
    }
    pub fn early_setup() {}
    pub fn app_version() -> Option<String> {
        None
    }
    pub fn install_update(_ipa_url: &str) -> bool {
        false
    }
    pub fn watch_shortcuts() {}
    pub fn take_quick_action() -> Option<super::QuickAction> {
        None
    }
    pub fn save_to_photos(_path: &std::path::Path) -> bool {
        false
    }
    pub fn set_volume_buttons(_on: bool) {}
    pub fn take_volume_step() -> Option<super::VolumeStep> {
        None
    }
    pub fn set_pointer_locked(_on: bool) {}
    pub fn poll_mouse() -> Option<super::MouseState> {
        None
    }
    pub fn reduce_motion() -> bool {
        false
    }
    pub fn dark_mode() -> Option<bool> {
        None
    }
    pub fn preferred_language() -> Option<String> {
        None
    }
    pub fn set_key_commands(_commands: &[(&str, &str)]) {}
    pub fn take_key_commands() -> Vec<String> {
        Vec::new()
    }
    pub fn donate_activity(_kind: &str, _title: &str) {}
    pub fn set_companion(_text: Option<&str>) {}
    pub fn nearby_host(_name: &str, _port: u16) {}
    pub fn nearby_stop_hosting() {}
    pub fn nearby_browse(_on: bool) {}
    pub fn nearby_hosts() -> Vec<(u32, String)> {
        Vec::new()
    }
    pub fn nearby_join(_id: u32) -> Result<String, String> {
        Err("nearby play needs an iPhone or iPad".into())
    }
    pub fn keys_down(_codes: &[u16]) -> Option<Vec<u16>> {
        None
    }
    pub fn pick_image(_photos: bool) -> bool {
        false
    }
    pub fn take_picked_image() -> Option<Result<Vec<u8>, String>> {
        None
    }
    pub fn set_app_icon(_name: Option<&str>) -> bool {
        false
    }
    pub fn app_icon() -> Option<String> {
        None
    }
    pub fn app_group_dir() -> Option<std::path::PathBuf> {
        None
    }
}

#[cfg(target_os = "ios")]
mod imp {
    use super::{PadKind, PadReading};
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

    mod perf;
    pub use perf::{MetalFx, device_state, set_diagnostics, set_frame_rate, set_metal_hud};
    mod feel;
    pub use feel::{haptic, motion, set_gyro};
    mod files;
    pub use files::{pick_world_zips, share_file, take_opened, watch_opened_files};
    mod system;
    pub use system::{
        early_setup, keys_down, poll_mouse, save_to_photos, set_pointer_locked,
        set_volume_buttons, take_quick_action, take_volume_step, watch_shortcuts,
    };
    mod ui;
    pub use ui::{share_invite, 
        dark_mode, donate_activity, preferred_language, reduce_motion, set_companion,
        set_key_commands, take_key_commands,
    };
    mod keyboard;
    pub use keyboard::keyboard_height;
    mod camera;
    pub use camera::set_camera_background;
    mod nearby;
    pub use nearby::{nearby_browse, nearby_host, nearby_hosts, nearby_join, nearby_stop_hosting};
    mod extras;
    pub use extras::{app_group_dir, app_icon, go_home, pick_image, set_app_icon, take_picked_image};

    /// The display link `request_high_frame_rate` made (null before), whose frame rate range
    /// `set_frame_rate` changes. Only touched on the main thread.
    static LINK: AtomicPtr<objc2::runtime::AnyObject> = AtomicPtr::new(std::ptr::null_mut());

    // CADisplayLink; wgpu links QuartzCore too.
    #[link(name = "QuartzCore", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "resolv")]
    unsafe extern "C" {
        /// `res_query` (resolv.h renames it): one question to the system's name servers, the
        /// reply's length or -1.
        fn res_9_query(
            dname: *const std::ffi::c_char,
            class: std::ffi::c_int,
            kind: std::ffi::c_int,
            answer: *mut u8,
            anslen: std::ffi::c_int,
        ) -> std::ffi::c_int;
    }

    /// `res_query` keeps its state in one global: one question at a time (pings run in threads).
    static RESOLVER: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub fn dns_query_srv(name: &str) -> Option<Vec<u8>> {
        let name = std::ffi::CString::new(name).ok()?;
        let mut answer = vec![0u8; 4096];
        let _one = RESOLVER.lock().unwrap_or_else(|e| e.into_inner());
        // Safety: a NUL-terminated name and a buffer of the length given; class IN (1), type
        // SRV (33).
        let len =
            unsafe { res_9_query(name.as_ptr(), 1, 33, answer.as_mut_ptr(), answer.len() as _) };
        if len <= 0 {
            return None;
        }
        answer.truncate((len as usize).min(answer.len()));
        Some(answer)
    }

    /// `CAFrameRateRange`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FrameRateRange {
        minimum: f32,
        maximum: f32,
        preferred: f32,
    }
    impl FrameRateRange {
        fn of(range: (f32, f32, f32)) -> Self {
            Self {
                minimum: range.0,
                maximum: range.1,
                preferred: range.2,
            }
        }
    }
    // Safety: three floats, as QuartzCore declares the struct.
    unsafe impl objc2::Encode for FrameRateRange {
        const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
            "CAFrameRateRange",
            &[
                <f32 as objc2::Encode>::ENCODING,
                <f32 as objc2::Encode>::ENCODING,
                <f32 as objc2::Encode>::ENCODING,
            ],
        );
    }

    /// A display link asking for 120 frames a second, kept for the app's life. iOS runs a
    /// ProMotion display at 60 Hz for an app unless something asks for more (Info.plist's
    /// CADisableMinimumFrameDurationOnPhone allows it); the game's Metal frames, drawn from its own
    /// loop, then come as fast as the display.
    pub fn request_high_frame_rate() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
        use objc2::{ClassType, class, msg_send, sel};
        use objc2_foundation::NSString;
        static DONE: AtomicBool = AtomicBool::new(false);
        if DONE.swap(true, Ordering::Relaxed) {
            return;
        }
        extern "C-unwind" fn tick(_this: &AnyObject, _cmd: Sel, _link: *mut AnyObject) {}
        let class = match AnyClass::get(c"HorizonFrameRateTarget") {
            Some(class) => class,
            None => {
                let Some(mut builder) =
                    ClassBuilder::new(c"HorizonFrameRateTarget", NSObject::class())
                else {
                    return;
                };
                // Safety: the method's signature matches the selector (`tick:` takes the link).
                unsafe {
                    builder.add_method(sel!(tick:), tick as extern "C-unwind" fn(_, _, _));
                }
                builder.register()
            }
        };
        // Safety: QuartzCore's and Foundation's documented methods; the target and the link live
        // as long as the app (the run loop keeps the link, the link its target).
        unsafe {
            let target: Option<Retained<AnyObject>> = msg_send![class, new];
            let Some(target) = target else {
                return;
            };
            let link: *mut AnyObject = msg_send![
                class!(CADisplayLink),
                displayLinkWithTarget: &*target,
                selector: sel!(tick:)
            ];
            if link.is_null() {
                return;
            }
            let ranged: Bool =
                msg_send![link, respondsToSelector: sel!(setPreferredFrameRateRange:)];
            if ranged.as_bool() {
                let range = FrameRateRange::of(super::frame_rate_range(120));
                let _: () = msg_send![link, setPreferredFrameRateRange: range];
            } else {
                let _: () = msg_send![link, setPreferredFramesPerSecond: 120isize];
            }
            let run_loop: *mut AnyObject = msg_send![class!(NSRunLoop), mainRunLoop];
            let mode = NSString::from_str("kCFRunLoopCommonModes");
            let _: () = msg_send![link, addToRunLoop: run_loop, forMode: &*mode];
            std::mem::forget(target);
            LINK.store(link, Ordering::Release);
        }
    }

    /// The text-input traits of winit's view (`WinitUIView`, which declares none), so the
    /// keyboard doesn't change what is typed: no autocorrection, spell checking, capitals, smart
    /// quotes, dashes or spaces.
    pub fn plain_keyboard() {
        use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
        static DONE: AtomicBool = AtomicBool::new(false);
        let Some(class) = AnyClass::get(c"WinitUIView") else {
            return;
        };
        if DONE.swap(true, Ordering::Relaxed) {
            return;
        }
        // UITextAutocorrectionTypeNo, UITextSpellCheckingTypeNo, UITextSmartQuotesTypeNo, ... = 1.
        extern "C-unwind" fn no(_this: &AnyObject, _cmd: Sel) -> isize {
            1
        }
        // UITextAutocapitalizationTypeNone = 0.
        extern "C-unwind" fn none(_this: &AnyObject, _cmd: Sel) -> isize {
            0
        }
        let class = class as *const AnyClass as *mut AnyClass;
        let methods: [(
            &std::ffi::CStr,
            extern "C-unwind" fn(&AnyObject, Sel) -> isize,
        ); 6] = [
            (c"autocorrectionType", no),
            (c"spellCheckingType", no),
            (c"smartQuotesType", no),
            (c"smartDashesType", no),
            (c"smartInsertDeleteType", no),
            (c"autocapitalizationType", none),
        ];
        for (name, imp) in methods {
            // Safety: NSInteger getters with no arguments ("q@:"), as UITextInputTraits declares
            // these properties; adding them to winit's view class before its keyboard shows.
            unsafe {
                let imp: Imp =
                    std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel) -> isize, Imp>(imp);
                objc2::ffi::class_replaceMethod(class, Sel::register(name), imp, c"q@:".as_ptr());
            }
        }
    }

    // AVAudioSession lives in AVFAudio, which nothing else links.
    #[link(name = "AVFAudio", kind = "framework")]
    unsafe extern "C" {}

    /// `[[AVAudioSession sharedInstance] setCategory:AVAudioSessionCategoryAmbient error:nil]`,
    /// then `setActive:YES`.
    pub fn mix_audio_with_others() -> bool {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject, Bool};
        use objc2_foundation::NSString;
        let Some(class) = AnyClass::get(c"AVAudioSession") else {
            return false;
        };
        // Safety: AVFAudio's documented class method and instance methods; the category string
        // is the value of the AVAudioSessionCategoryAmbient constant; errors aren't asked for.
        unsafe {
            let session: *mut AnyObject = msg_send![class, sharedInstance];
            if session.is_null() {
                return false;
            }
            let category = NSString::from_str("AVAudioSessionCategoryAmbient");
            let no_error: *mut *mut AnyObject = std::ptr::null_mut();
            let set: Bool = msg_send![session, setCategory: &*category, error: no_error];
            let _: Bool = msg_send![session, setActive: Bool::YES, error: no_error];
            set.as_bool()
        }
    }

    /// `[UIPasteboard generalPasteboard].string = text`.
    pub fn copy_text(text: &str) -> bool {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;
        // Safety: UIKit's documented class method and property setter, with a valid NSString.
        unsafe {
            let board: *mut AnyObject = msg_send![class!(UIPasteboard), generalPasteboard];
            if board.is_null() {
                return false;
            }
            let string = NSString::from_str(text);
            let _: () = msg_send![board, setString: &*string];
        }
        true
    }

    /// `[UIPasteboard generalPasteboard].string`.
    pub fn paste_text() -> Option<String> {
        use objc2::runtime::AnyObject;
        use objc2::rc::Retained;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;
        // Safety: UIKit's documented class method and property getter; the string is retained.
        unsafe {
            let board: *mut AnyObject = msg_send![class!(UIPasteboard), generalPasteboard];
            if board.is_null() {
                return None;
            }
            let text: Option<Retained<NSString>> = msg_send![board, string];
            text.map(|t| t.to_string())
        }
    }

    pub fn app_version() -> Option<String> {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;
        // Safety: NSBundle's documented class method and method, with an NSString key.
        unsafe {
            let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
            if bundle.is_null() {
                return None;
            }
            let key = NSString::from_str("CFBundleShortVersionString");
            let value: Option<Retained<NSString>> =
                msg_send![bundle, objectForInfoDictionaryKey: &*key];
            value.map(|v| v.to_string())
        }
    }

    /// `sidestore://` or `altstore://install?url=…`, the first the system can open
    /// (`LSApplicationQueriesSchemes` lists both).
    pub fn install_update(ipa_url: &str) -> bool {
        use objc2::runtime::{AnyObject, Bool};
        use objc2::{class, msg_send};
        use objc2_foundation::{NSString, NSURL};
        let encoded: String = ipa_url
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect();
        for scheme in ["sidestore", "altstore"] {
            let link = format!("{scheme}://install?url={encoded}");
            // Safety: UIKit's documented class method and `canOpenURL:` on the main thread.
            let can = unsafe {
                let Some(url) = NSURL::URLWithString(&NSString::from_str(&link)) else {
                    continue;
                };
                let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
                if app.is_null() {
                    return false;
                }
                let can: Bool = msg_send![app, canOpenURL: &*url];
                can.as_bool()
            };
            if can {
                log::info!("update: handing {ipa_url} to {scheme}");
                return open_url(&link);
            }
        }
        false
    }

    /// `[[UIApplication sharedApplication] openURL:options:completionHandler:]`.
    pub fn open_url(url: &str) -> bool {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::{NSDictionary, NSString, NSURL};
        // Safety: UIKit's documented class method and instance method, on the main thread (the
        // caller's promise), with a valid NSURL, an empty options dictionary and no handler.
        unsafe {
            let Some(link) = NSURL::URLWithString(&NSString::from_str(url)) else {
                return false;
            };
            let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
            if app.is_null() {
                return false;
            }
            let options = NSDictionary::<NSString, AnyObject>::new();
            let none: *const AnyObject = std::ptr::null();
            let _: () = msg_send![
                app,
                openURL: &*link,
                options: &*options,
                completionHandler: none
            ];
        }
        true
    }
    use objc2_game_controller::{
        GCController, GCControllerButtonInput, GCControllerDirectionPad, GCDevice,
    };

    pub fn read_pad() -> Option<(PadReading, String)> {
        // Safety: class and property reads of GameController objects, which the framework keeps
        // alive while the `Retained` handles live.
        unsafe {
            let controller = GCController::current()
                .filter(|c| c.extendedGamepad().is_some())
                .or_else(|| {
                    GCController::controllers()
                        .iter()
                        .find(|c| c.extendedGamepad().is_some())
                })?;
            let pad = controller.extendedGamepad()?;
            let pressed = |b: &GCControllerButtonInput| b.isPressed();
            let stick = |s: &GCControllerDirectionPad| [s.xAxis().value(), s.yAxis().value()];
            let dpad = pad.dpad();
            let category = controller.productCategory().to_string();
            let reading = PadReading {
                face: [
                    pressed(&pad.buttonA()),
                    pressed(&pad.buttonB()),
                    pressed(&pad.buttonX()),
                    pressed(&pad.buttonY()),
                ],
                bumpers: [pressed(&pad.leftShoulder()), pressed(&pad.rightShoulder())],
                triggers: [pad.leftTrigger().value(), pad.rightTrigger().value()],
                select: pad.buttonOptions().is_some_and(|b| pressed(&b)),
                start: pressed(&pad.buttonMenu()),
                stick_clicks: [
                    pad.leftThumbstickButton().is_some_and(|b| pressed(&b)),
                    pad.rightThumbstickButton().is_some_and(|b| pressed(&b)),
                ],
                dpad: [
                    pressed(&dpad.up()),
                    pressed(&dpad.down()),
                    pressed(&dpad.left()),
                    pressed(&dpad.right()),
                ],
                left: stick(&pad.leftThumbstick()),
                right: stick(&pad.rightThumbstick()),
                kind: PadKind::of_category(&category),
            };
            Some((reading, category))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn invite_links_round_trip() {
        for address in ["play.example.net", "192.168.1.20:25565", "friend:2A7KQ-M3XPD-ZZ"] {
            let link = super::invite_link(address);
            assert!(link.starts_with("horizonmc://join?server="));
            assert_eq!(super::parse_invite(&link).as_deref(), Some(address));
        }
        assert_eq!(super::parse_invite("horizonmc://join/?server=a.b&x=1").as_deref(), Some("a.b"));
        assert_eq!(super::parse_invite("https://join?server=a.b"), None);
        assert_eq!(super::parse_invite("horizonmc://join?server="), None);
        assert_eq!(super::parse_invite("horizonmc://join?server=a%0Ab"), None);
        assert_eq!(super::parse_invite("horizonmc://join?server=a%4"), None);
    }

    #[test]
    fn gyro_turns_with_the_phone_in_either_landscape_side() {
        // Upright in landscape, the portrait right edge up (gravity along -x).
        let upright = |rate| Motion {
            rate,
            gravity: [-1.0, 0.0, 0.0],
        };
        let side = upright([0.0; 3]).side().unwrap();
        assert_eq!(side, 1.0);
        // Turning left about the vertical (+x here) turns the view left.
        assert!(upright([1.0, 0.0, 0.0]).look(side)[0] < 0.0);
        // The top edge (+x) tipping away (positive about y) looks down.
        assert!(upright([0.0, 1.0, 0.0]).look(side)[1] > 0.0);
        // The other way round: gravity along +x, both still the same way for the player.
        let flipped = |rate| Motion {
            rate,
            gravity: [1.0, 0.0, 0.0],
        };
        let side = flipped([0.0; 3]).side().unwrap();
        assert!(flipped([-1.0, 0.0, 0.0]).look(side)[0] < 0.0);
        assert!(flipped([0.0, -1.0, 0.0]).look(side)[1] > 0.0);
        // Lying flat: turning about z (now vertical) still turns; the side can't be told.
        let flat = Motion {
            rate: [0.0, 0.0, 1.0],
            gravity: [0.0, 0.0, -1.0],
        };
        assert_eq!(flat.side(), None);
        assert!(flat.look(1.0)[0] < 0.0);
    }
    use super::*;

    #[test]
    fn controller_kinds_follow_the_product_category() {
        assert_eq!(PadKind::of_category("DualSense"), PadKind::PlayStation);
        assert_eq!(PadKind::of_category("DualShock 4"), PadKind::PlayStation);
        assert_eq!(PadKind::of_category("Xbox One"), PadKind::Xbox);
        assert_eq!(
            PadKind::of_category("Switch Pro Controller"),
            PadKind::Nintendo
        );
        assert_eq!(PadKind::of_category("MFi"), PadKind::Xbox);
    }

    #[test]
    fn the_display_slows_down_with_the_frame_cap() {
        assert_eq!(frame_rate_range(120), (80.0, 120.0, 120.0));
        assert_eq!(frame_rate_range(260), (80.0, 120.0, 120.0));
        assert_eq!(frame_rate_range(60), (40.0, 60.0, 60.0));
        assert_eq!(frame_rate_range(30), (20.0, 30.0, 30.0));
        assert_eq!(frame_rate_range(5), (10.0, 10.0, 10.0));
    }

    #[test]
    fn nothing_is_connected_off_ios() {
        if !cfg!(target_os = "ios") {
            assert_eq!(read_pad(), None);
        }
    }
}
