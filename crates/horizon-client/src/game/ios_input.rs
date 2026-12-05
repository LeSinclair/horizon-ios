//! iPhone and iPad input from outside the touch screen, polled once a loop:
//! - home screen quick actions (Continue World: the world saved last; Join Last Server),
//! - the volume buttons as a screenshot key or hotbar steps (Options › iPhone › Volume Buttons),
//! - an iPad's hardware mouse (GCMouse: pointer locked while playing, movement turns the view,
//!   left/right/middle attack, use and pick, the wheel steps the hotbar) and keyboard
//!   (GCKeyboard: keys go through the same path as `horizon-ctl key`).
//!
//! Menus need none of this: iPadOS turns the pointer's clicks into touches there, and typed text
//! reaches text fields through the on-screen keyboard's path.
use super::{Game, Screen};
use horizon_client::gamepad;
use horizon_client::phone::VolumeButtons;
use horizon_ios::QuickAction;
use std::sync::Mutex;
use std::time::Instant;

/// A quick action the launcher received and pressed Play for: the game acts on it at its title.
static PENDING: Mutex<Option<QuickAction>> = Mutex::new(None);

pub(super) fn pass_quick_action(action: QuickAction) {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(action);
}

/// The world and server preference key in horizon.txt.
pub(super) const LAST_SERVER: &str = "lastServer";

/// Mouse buttons (left, right, middle) as the mappings they press.
const MOUSE_ACTIONS: [&str; 3] = ["key.attack", "key.use", "key.pickItem"];

/// HID usage codes (GCKeyCode) and the `horizon-ctl key` names they send.
const KEYS: &[(u16, &str)] = &[
    (4, "a"), (5, "b"), (6, "c"), (7, "d"), (8, "e"), (9, "f"), (10, "g"), (11, "h"),
    (12, "i"), (13, "j"), (14, "k"), (15, "l"), (16, "m"), (17, "n"), (18, "o"), (19, "p"),
    (20, "q"), (21, "r"), (22, "s"), (23, "t"), (24, "u"), (25, "v"), (26, "w"), (27, "x"),
    (28, "y"), (29, "z"), (30, "1"), (31, "2"), (32, "3"), (33, "4"), (34, "5"), (35, "6"),
    (36, "7"), (37, "8"), (38, "9"), (39, "0"), (40, "enter"), (41, "esc"), (42, "backspace"),
    (43, "tab"), (44, "space"), (45, "minus"), (46, "equals"), (47, "leftbracket"),
    (48, "rightbracket"), (49, "backslash"), (51, "semicolon"), (52, "quote"), (53, "backquote"),
    (54, "comma"), (55, "period"), (56, "slash"), (57, "capslock"), (58, "f1"), (59, "f2"),
    (60, "f3"), (61, "f4"), (62, "f5"), (63, "f6"), (64, "f7"), (65, "f8"), (66, "f9"),
    (67, "f10"), (68, "f11"), (69, "f12"), (75, "pageup"), (78, "pagedown"), (79, "right"),
    (80, "left"), (81, "down"), (82, "up"), (224, "ctrl"), (225, "shift"), (226, "alt"),
    (227, "super"), (228, "rctrl"), (229, "rshift"), (230, "ralt"), (231, "rsuper"),
];
/// While a text field has the keyboard, typed text already arrives as text: only these go
/// through as keys.
const TEXT_ENTRY_KEYS: [&str; 5] = ["esc", "up", "down", "left", "right"];

#[derive(Default)]
pub(super) struct IosInput {
    /// The volume buttons are the game's now.
    volume_on: bool,
    /// The pointer is locked to the game now.
    locked: bool,
    buttons: [bool; 3],
    scroll_carry: f64,
    /// HID codes held at the last poll (sent down, not yet up).
    keys: Vec<u16>,
}

impl Game<'_> {
    pub(super) fn ios_input_frame(&mut self, event_loop: &dyn super::event_loop::EventLoopCtl) {
        if !cfg!(target_os = "ios") {
            return;
        }
        self.ios_quick_action();
        self.ios_volume_buttons();
        self.ios_mouse();
        self.ios_keyboard(event_loop);
    }

    fn ios_quick_action(&mut self) {
        let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(action) = pending.or_else(horizon_ios::take_quick_action) else {
            return;
        };
        if self.title.is_none() {
            self.phone_notice("Quick action", "Leave this world first");
            return;
        }
        let result = match action {
            QuickAction::ContinueWorld => match last_world() {
                Some(folder) => self.open_world(&folder, Some(&folder), None, false, None),
                None => {
                    self.phone_notice("Continue World", "There are no worlds yet");
                    return;
                }
            },
            QuickAction::JoinServer => {
                let dir = Self::options_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
                match horizon_client::ui_theme::preference(&dir, LAST_SERVER) {
                    Some(address) if !address.is_empty() => {
                        let name = self.options.player_name();
                        self.connect_server(&address, &name)
                    }
                    _ => {
                        self.phone_notice("Join Last Server", "Join a server once first");
                        return;
                    }
                }
            }
        };
        if let Err(e) = result {
            log::warn!("quick action {action:?}: {e}");
            self.phone_notice("Quick action failed", &e.to_string());
        }
    }

    fn ios_volume_buttons(&mut self) {
        let mode = self.settings.phone.volume_buttons;
        let want = mode != VolumeButtons::Off
            && self.title.is_none()
            && self.player.is_some()
            && self.screen == Screen::Playing;
        if want != self.ios_input.volume_on {
            horizon_ios::set_volume_buttons(want);
            self.ios_input.volume_on = want;
        }
        if !want {
            return;
        }
        let Some(step) = horizon_ios::take_volume_step() else {
            return;
        };
        self.last_input = Instant::now();
        match mode {
            VolumeButtons::Screenshot => self.take_screenshot(),
            VolumeButtons::Hotbar => {
                let action = match step {
                    horizon_ios::VolumeStep::Up => gamepad::HOTBAR_PREVIOUS,
                    horizon_ios::VolumeStep::Down => gamepad::HOTBAR_NEXT,
                };
                let _ = self.pad_action(action, true);
            }
            VolumeButtons::Off => {}
        }
    }

    fn ios_mouse(&mut self) {
        let mouse = horizon_ios::poll_mouse();
        let playing = mouse.is_some()
            && self.title.is_none()
            && self.player.is_some()
            && self.screen == Screen::Playing
            && self.focused;
        if playing != self.ios_input.locked {
            horizon_ios::set_pointer_locked(playing);
            self.ios_input.locked = playing;
        }
        if !playing {
            // Buttons held as play stopped are let go.
            for (i, held) in std::mem::take(&mut self.ios_input.buttons).into_iter().enumerate() {
                if held {
                    let _ = self.pad_action(MOUSE_ACTIONS[i], false);
                }
            }
            self.ios_input.scroll_carry = 0.0;
            return;
        }
        let Some(m) = mouse else {
            return;
        };
        if m.delta != (0.0, 0.0) {
            self.mouse.on_move(0.0, 0.0, m.delta.0, m.delta.1, true, true);
            self.last_input = Instant::now();
        }
        for i in 0..3 {
            if m.buttons[i] != self.ios_input.buttons[i] {
                self.ios_input.buttons[i] = m.buttons[i];
                self.last_input = Instant::now();
                if let Err(e) = self.pad_action(MOUSE_ACTIONS[i], m.buttons[i]) {
                    log::warn!("mouse {}: {e}", MOUSE_ACTIONS[i]);
                }
            }
        }
        // The wheel: a step a notch, up for the previous slot (as vanilla's scroll).
        self.ios_input.scroll_carry += m.scroll;
        while self.ios_input.scroll_carry.abs() >= 1.0 {
            let up = self.ios_input.scroll_carry > 0.0;
            self.ios_input.scroll_carry -= self.ios_input.scroll_carry.signum();
            let action = if up { gamepad::HOTBAR_PREVIOUS } else { gamepad::HOTBAR_NEXT };
            let _ = self.pad_action(action, true);
        }
    }

    fn ios_keyboard(&mut self, event_loop: &dyn super::event_loop::EventLoopCtl) {
        let codes: Vec<u16> = KEYS.iter().map(|(c, _)| *c).collect();
        let now = horizon_ios::keys_down(&codes).unwrap_or_default();
        // No world: the keys' path (`horizon-ctl key`) needs one; the title takes touches.
        let in_world = self.title.is_none() && self.player.is_some();
        let text_entry = self.ime_allowed;
        let name = |code: u16| KEYS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n);
        let released: Vec<u16> =
            self.ios_input.keys.iter().copied().filter(|k| !now.contains(k)).collect();
        let pressed: Vec<u16> =
            now.iter().copied().filter(|k| !self.ios_input.keys.contains(k)).collect();
        if released.is_empty() && pressed.is_empty() {
            return;
        }
        self.last_input = Instant::now();
        let (reply, _replies) = std::sync::mpsc::channel();
        for code in released {
            self.ios_input.keys.retain(|k| *k != code);
            if let Some(n) = name(code) {
                let _ = self.control_command(&format!("key {n} up"), &reply, event_loop);
            }
        }
        for code in pressed {
            let Some(n) = name(code) else {
                continue;
            };
            if !in_world || (text_entry && !TEXT_ENTRY_KEYS.contains(&n)) {
                continue;
            }
            self.ios_input.keys.push(code);
            if let Err(e) = self.control_command(&format!("key {n} down"), &reply, event_loop) {
                log::debug!("keyboard {n}: {e}");
            }
        }
    }
}

/// The world folder saved last (its level.dat changed last).
fn last_world() -> Option<String> {
    let saves = std::env::current_dir().ok()?.join("saves");
    std::fs::read_dir(saves)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let modified = e.path().join("level.dat").metadata().ok()?.modified().ok()?;
            Some((modified, e.file_name().to_string_lossy().into_owned()))
        })
        .max()
        .map(|(_, name)| name)
}
