//! The launcher's window (`horizon_client::launcher`): it opens the window the game later
//! plays in, draws the launcher with the bundled fonts, and on Play makes the instance's
//! folder the game folder and hands the window to the loading screen (`start_client`).
use super::*;
use horizon_client::launcher::{Action, Instance, Launcher};
use horizon_client::ui_theme::Ui;
use std::sync::atomic::AtomicBool;
use winit::event::{Ime, MouseButton, MouseScrollDelta, TouchPhase};

/// The game was started from the launcher: its Quit comes back here instead of ending the app.
static FROM_LAUNCHER: AtomicBool = AtomicBool::new(false);
/// Quit was pressed: the app goes back to the launcher at the next loop.
static BACK: AtomicBool = AtomicBool::new(false);
/// The content mods the first Play of this run loaded: their blocks, items and other registries
/// are set once per run, so another instance's different mods need the app reopened.
static LOADED_MODS: std::sync::Mutex<Option<std::collections::BTreeSet<String>>> =
    std::sync::Mutex::new(None);
/// The game folder the launcher started in: Play makes an instance's folder the current one,
/// so the launcher a Quit comes back to must not take the current folder for it.
static ROOT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// The content mods among `enabled` (an instance's `mod.<id>:true` lines): built-in native mods
/// switched on there are no content mods, and change nothing a second Play can't redo.
fn content_mods(enabled: std::collections::BTreeSet<String>) -> std::collections::BTreeSet<String> {
    let natives: Vec<String> = horizon_client::launcher::built_in_natives()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    enabled
        .into_iter()
        .filter(|id| {
            !horizon_client::loading_screen::is_built_in(id) && !natives.contains(id)
        })
        .collect()
}

/// Whether Quit goes back to the launcher (the game came from it).
pub(super) fn quits_to_launcher() -> bool {
    FROM_LAUNCHER.load(Ordering::Relaxed)
}
/// Quit: back to the launcher at the next loop (the caller saved and stopped what was running).
pub(super) fn back_to_launcher() {
    BACK.store(true, Ordering::Relaxed);
}
/// Quit was asked for since the last call.
pub(super) fn take_back() -> bool {
    BACK.swap(false, Ordering::Relaxed)
}

pub(super) struct LauncherApp {
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    atlas: HudAtlas,
    launcher: Launcher,
    /// The pointer in physical pixels.
    pointer: (f64, f64),
    /// The finger the launcher follows (the first down).
    finger: Option<u64>,
    /// The on-screen keyboard is asked for.
    keyboard: bool,
    play: Option<Instance>,
    api: horizon_client::graphics::GraphicsApi,
    /// The instance whose Screen Margin (iPhone page) the launcher uses now.
    margin_from: Option<std::path::PathBuf>,
    /// The instance's Follow iOS Settings: the launcher's light or dark look follows iOS's.
    follow_ios: bool,
    pub(super) error: Option<Box<dyn std::error::Error>>,
}

impl LauncherApp {
    pub(super) fn new() -> Result<Self> {
        let root = match ROOT.get() {
            Some(root) => root.clone(),
            None => ROOT.get_or_init(|| std::env::current_dir().unwrap_or_default()).clone(),
        };
        // Back from an instance: the game folder is the current one again.
        std::env::set_current_dir(&root)?;
        let settings = Settings::load(&root.join("options.txt"));
        horizon_client::hud::GUI_SCALE.store(settings.gui_scale, Ordering::Relaxed);
        // The startup intro plays over the launcher.
        horizon_client::intro::start(&root);
        let crashed = horizon_client::safe_start::crashed_last_time(&root);
        let mut launcher = Launcher::new(root);
        if crashed {
            launcher.offer_safe_start();
        }
        Ok(Self {
            window: None,
            renderer: None,
            atlas: HudAtlas::boot(),
            launcher,
            pointer: (0.0, 0.0),
            finger: None,
            keyboard: false,
            play: None,
            api: settings.horizon.api,
            margin_from: None,
            follow_ios: true,
            error: None,
        })
        .map(|mut app| {
            // From the first frame, not only after a game set it.
            app.follow_margin();
            app
        })
    }

    /// Back from a game (its Quit): the launcher again in the same window, with a renderer of
    /// its own (the game's was dropped first: one surface per window).
    pub(super) fn back(window: Arc<Window>) -> Result<Self> {
        let mut app = Self::new()?;
        horizon_client::ui_theme::reset_atlas();
        let renderer = loading_renderer(window.clone(), false, Some(&app.atlas), None, None, app.api)?;
        window.set_ime_allowed(false);
        window.request_redraw();
        app.window = Some(window);
        app.renderer = Some(renderer);
        log::info!("Horizon: back in the launcher");
        Ok(app)
    }

    pub(super) fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Horizon")
            .with_window_icon(horizon_client::window::icon());
        #[cfg(target_os = "linux")]
        let attributes = winit::platform::wayland::WindowAttributesExtWayland::with_name(
            attributes, "horizon", "horizon",
        );
        #[cfg(target_os = "ios")]
        let attributes = horizon_client::window::ios_attributes(attributes);
        let attributes = horizon_client::window::with_start_size(attributes, [1280.0, 720.0]);
        let made = event_loop
            .create_window(attributes)
            .map_err(Into::into)
            .and_then(|window| {
                #[cfg(target_os = "ios")]
                horizon_ios::window_ready();
                let window = Arc::new(window);
                horizon_client::telemetry::note_display(&window);
                let renderer =
                    loading_renderer(window.clone(), false, Some(&self.atlas), None, None, self.api)?;
                Ok((window, renderer))
            });
        match made {
            Ok((window, renderer)) => {
                window.request_redraw();
                self.window = Some(window);
                self.renderer = Some(renderer);
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn size(&self) -> [u32; 2] {
        self.renderer
            .as_ref()
            .map_or([1280, 720], |r| [r.config.width, r.config.height])
    }

    /// The pointer (physical pixels) in the launcher's dp.
    fn dp(&self, (x, y): (f64, f64)) -> (f32, f32) {
        let mut batch = HudBatch::new(self.size());
        let gui = (
            (x as f32 - batch.offset[0]) / batch.scale,
            (y as f32 - batch.offset[1]) / batch.scale,
        );
        Ui::new(&self.atlas, &mut batch, gui).cursor
    }

    fn act(&mut self, action: Option<Action>) {
        match action {
            Some(Action::Play(instance)) => self.play = Some(instance),
            Some(Action::OpenUrl(url)) => {
                #[cfg(target_os = "ios")]
                horizon_ios::open_url(&url);
                #[cfg(not(target_os = "ios"))]
                super::packs::open_uri(&url);
            }
            Some(Action::InstallUpdate { ipa, page }) => {
                // iOS lets no app replace itself: the sideloading app installs it over this one.
                #[cfg(target_os = "ios")]
                if !horizon_ios::install_update(&ipa) {
                    log::warn!("update: no SideStore or AltStore, opening {page}");
                    horizon_ios::open_url(&page);
                }
                #[cfg(not(target_os = "ios"))]
                {
                    let _ = ipa;
                    super::packs::open_uri(&page);
                }
            }
            Some(Action::ShareFile(path)) => {
                #[cfg(target_os = "ios")]
                horizon_ios::share_file(&path);
                #[cfg(not(target_os = "ios"))]
                if let Some(dir) = path.parent() {
                    log::info!("Horizon: log bundle {}", path.display());
                    super::packs::open_uri(&dir.to_string_lossy());
                }
            }
            // Exit: everything the launcher keeps is saved as it changes.
            Some(Action::Quit) => horizon_client::phone::ios::go_home(),
            Some(Action::Paste) => {
                #[cfg(target_os = "ios")]
                let text = horizon_ios::paste_text().unwrap_or_default();
                #[cfg(not(target_os = "ios"))]
                let text = {
                    use horizon_client::clipboard::Clipboard;
                    horizon_client::clipboard::SystemClipboard::default().get()
                };
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                if !text.is_empty() {
                    self.launcher.type_text(&text);
                }
            }
            Some(Action::CopyText(text)) => {
                #[cfg(target_os = "ios")]
                horizon_ios::copy_text(&text);
                #[cfg(not(target_os = "ios"))]
                log::info!("Horizon: sign-in code {text}");
            }
            None => {}
        }
    }

    pub(super) fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WindowId,
        mut event: WindowEvent,
    ) {
        let Some(window) = self.window.clone().filter(|w| w.id() == id) else {
            return;
        };
        follow_keymap(&mut event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x, position.y);
                let at = self.dp(self.pointer);
                self.launcher.pointer_moved(at);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let at = self.dp(self.pointer);
                if state == ElementState::Pressed {
                    self.launcher.pointer_down(at);
                } else {
                    let action = self.launcher.pointer_up(at);
                    self.act(action);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / 2.0,
                };
                self.launcher.scroll_by(lines);
            }
            WindowEvent::Touch(touch) => {
                let phys = (touch.location.x, touch.location.y);
                let at = self.dp(phys);
                match touch.phase {
                    TouchPhase::Started if self.finger.is_none() => {
                        self.finger = Some(touch.id);
                        self.launcher.pointer_down(at);
                    }
                    TouchPhase::Moved if self.finger == Some(touch.id) => {
                        self.launcher.pointer_moved(at);
                    }
                    TouchPhase::Ended if self.finger == Some(touch.id) => {
                        self.finger = None;
                        let action = self.launcher.pointer_up(at);
                        self.act(action);
                    }
                    TouchPhase::Cancelled if self.finger == Some(touch.id) => {
                        self.finger = None;
                        // Lifted nowhere: no tap.
                        self.launcher.pointer_up((-1e6, -1e6));
                    }
                    _ => {}
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Backspace) => self.launcher.backspace(),
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => {
                        self.launcher.enter()
                    }
                    PhysicalKey::Code(KeyCode::Escape) => self.launcher.escape(),
                    _ => {
                        if let Some(text) = &event.text {
                            self.launcher.type_text(text);
                        }
                    }
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => self.launcher.type_text(&text),
            _ => {}
        }
    }

    /// The selected instance's Screen Margin, as its game uses it: the launcher's layout stays
    /// the same before and after playing (a game left it set before).
    fn follow_margin(&mut self) {
        if !cfg!(target_os = "ios") {
            return;
        }
        let dir = &self.launcher.current().dir;
        if self.margin_from.as_ref() == Some(dir) {
            return;
        }
        let phone = horizon_client::phone::Phone::load(dir);
        horizon_client::hud::set_screen_margin(phone.screen_margin[0], phone.screen_margin[1]);
        self.follow_ios = phone.follow_ios;
        self.margin_from = Some(dir.clone());
    }

    fn draw(&mut self) {
        self.follow_margin();
        #[cfg(target_os = "ios")]
        horizon_client::ui_theme::set_light_theme(self.follow_ios && horizon_ios::dark_mode() == Some(false));
        let size = self.size();
        let mut batch = HudBatch::new(size);
        let cursor = (
            (self.pointer.0 as f32 - batch.offset[0]) / batch.scale,
            (self.pointer.1 as f32 - batch.offset[1]) / batch.scale,
        );
        {
            let mut ui = Ui::new(&self.atlas, &mut batch, cursor);
            self.launcher.draw(&mut ui);
            ui.finish();
        }
        horizon_client::intro::draw(&self.atlas, &mut batch, true, &[]);
        // Back from a game's Quit: its closing halves open on the launcher.
        horizon_client::loading_screen::after_frame(&self.atlas, &mut batch);
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        match renderer.render(&loading_frame(&batch)) {
            Ok(true) => {}
            Ok(false) => horizon_client::ui_theme::reset_atlas(),
            Err(e) => log::warn!("Horizon: launcher frame failed: {e}"),
        }
        // The on-screen keyboard follows the name field.
        let wants = self.launcher.wants_keyboard();
        if wants != self.keyboard
            && let Some(window) = &self.window
        {
            window.set_ime_allowed(wants);
            self.keyboard = wants;
        }
    }

    /// Once per loop: keep animating; after Play, the loading screen to switch to.
    pub(super) fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) -> Option<Box<Loading>> {
        if self.error.is_some() || horizon_threads::stop_requests() > 0 {
            event_loop.exit();
            return None;
        }
        while let Some(action) = self.launcher.take_action() {
            let play = matches!(action, Action::Play(_));
            self.act(Some(action));
            if play {
                break;
            }
        }
        // A home screen quick action: Play the instance shown, the game then opens the world
        // or server (`ios_input`).
        #[cfg(target_os = "ios")]
        if self.play.is_none()
            && let Some(action) = horizon_ios::take_quick_action()
        {
            super::ios_input::pass_quick_action(action);
            self.play = Some(self.launcher.current().clone());
        }
        if let Some(instance) = self.play.take() {
            match self.start(&instance) {
                Ok(Some(loading)) => return Some(loading),
                Ok(None) => {}
                Err(e) => {
                    log::error!("Horizon: {} didn't start: {e}", instance.name);
                    self.launcher.show_error(e.to_string());
                }
            }
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(8),
        ));
        None
    }

    /// Play `instance`: its folder is the game folder from now on.
    /// None: it needs the app reopened first (the launcher says so, with a button to close it).
    fn start(&mut self, instance: &Instance) -> Result<Option<Box<Loading>>> {
        self.launcher.home.link_shared(&instance.dir)?;
        let mods = content_mods(horizon_client::mod_list::ModList::load(&instance.dir).enabled);
        {
            let mut loaded = LOADED_MODS.lock().unwrap();
            match loaded.as_ref() {
                Some(before) if *before != mods => {
                    self.launcher.show_reopen(format!(
                        "{} has other content mods than the game played before. Their blocks and items load \
                         once per run: close Horizon here, then tap its icon again and press Play.",
                        instance.name
                    ));
                    return Ok(None);
                }
                Some(_) => {}
                None => *loaded = Some(mods),
            }
        }
        std::env::set_current_dir(&instance.dir)?;
        horizon_client::safe_start::arm(&self.launcher.home.root);
        log::info!("Horizon: playing instance {} ({})", instance.name, instance.dir.display());
        let options = Options::read()?.ok_or("no options")?;
        if let Some(error) = missing_resources(&options.resources) {
            return Err(error.into());
        }
        let mut loading = start_client(options, true)?.ok_or("the game didn't start")?;
        FROM_LAUNCHER.store(true, Ordering::Relaxed);
        if let Some(window) = &self.window {
            window.set_ime_allowed(false);
        }
        loading.window = self.window.take();
        loading.renderer = self.renderer.take();
        loading.boot = std::mem::replace(&mut self.atlas, HudAtlas::boot());
        horizon_client::ui_theme::reset_atlas();
        horizon_client::hud::GUI_SCALE.store(loading.settings.gui_scale, Ordering::Relaxed);
        Ok(Some(loading))
    }
}
