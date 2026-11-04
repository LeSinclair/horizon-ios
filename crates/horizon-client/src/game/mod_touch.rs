//! Touch controls for native mods (iPhone and iPad): mods are made for a keyboard and a mouse
//! wheel, so their keys get buttons. A **Mods** button beside the camera view opens the Mod
//! Controls panel: every key the built-in mods declare (Options › Mods' key rows), plus the keys
//! some mods read without declaring them ([`EXTRA`]) and their mouse-wheel steps. Each action can
//! be held from the panel or **pinned**: pinned actions are round buttons down the right edge
//! while playing (and in inventories for the ones made for them), held like keys, so a zoom can be
//! held with one thumb while the other looks around.
//!
//! A press is the key the player bound for the mod (`native_mod_key`), sent as the keyboard sends
//! it (`native_key`, and `native_panel_key` for item panels). A key a mod leaves unbound
//! (`key.keyboard.unknown`) gets a spare F13–F25 key of its own when it is first used here.
//! The pins are kept per instance in horizon.txt (`touchModPins`).
use super::{Game, Screen};
use horizon_client::hud::{HudBatch, rgba};
use horizon_client::text::Text;

/// A mod's key or wheel step, as the panel lists it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModAction {
    pub(super) mod_id: String,
    /// The mod's own name for the key (`native_mod_key`), or [`WHEEL_UP`] / [`WHEEL_DOWN`].
    pub(super) name: String,
    pub(super) default: String,
    pub(super) label: String,
    /// It acts on an open inventory (a recipe viewer's keys): its pin shows there too.
    pub(super) menu: bool,
}

pub(super) const WHEEL_UP: &str = "wheel+";
pub(super) const WHEEL_DOWN: &str = "wheel-";
const UNBOUND: &str = "key.keyboard.unknown";
const PREFERENCE: &str = "touchModPins";

/// Keys mods read through `native_mod_key` without listing them on their Options › Mods page,
/// and their mouse-wheel steps: (mod, name, default key, label, for inventories).
const EXTRA: &[(&str, &str, &str, &str, bool)] = &[
    ("astral_cruiser", "seat", "key.keyboard.v", "Seat", false),
    ("astral_cruiser", "panel", "key.keyboard.n", "Panel", false),
    ("astral_cruiser", "stop", "key.keyboard.b", "Stop", false),
    ("astral_cruiser", "help", "key.keyboard.h", "Help", false),
    ("astral_cruiser", "gun1", "key.keyboard.1", "Turrets", false),
    ("astral_cruiser", "gun2", "key.keyboard.2", "Nose guns", false),
    ("astral_cruiser", "gun3", "key.keyboard.3", "Belly beam", false),
    ("astral_cruiser", "gun4", "key.keyboard.4", "Main beam", false),
    ("astral_cruiser", WHEEL_UP, "", "Faster", false),
    ("astral_cruiser", WHEEL_DOWN, "", "Slower", false),
    ("jei", "recipe", "key.keyboard.r", "Recipes", true),
    ("jei", "uses", "key.keyboard.u", "Uses", true),
    ("recipes", "recipe", "key.keyboard.r", "Recipes", true),
    ("recipes", "uses", "key.keyboard.u", "Uses", true),
    ("mousetricks", "sort", "key.keyboard.r", "Sort", true),
    ("zoom", WHEEL_UP, "", "Zoom in", false),
    ("zoom", WHEEL_DOWN, "", "Zoom out", false),
    ("classic_zoom", WHEEL_UP, "", "Zoom in", false),
    ("classic_zoom", WHEEL_DOWN, "", "Zoom out", false),
    ("freelook", WHEEL_UP, "", "Look wheel +", false),
    ("freelook", WHEEL_DOWN, "", "Look wheel -", false),
    ("fair_freecam", WHEEL_UP, "", "Speed +", false),
    ("fair_freecam", WHEEL_DOWN, "", "Speed -", false),
    ("freecam_plus", WHEEL_UP, "", "Speed +", false),
    ("freecam_plus", WHEEL_DOWN, "", "Speed -", false),
];

/// Declared keys that act on inventories (their pins show in menus too).
const MENU_KEYS: &[(&str, &str)] = &[("inventory_profiles", "")];

/// What the panel and the pins remember.
#[derive(Default)]
pub(super) struct ModTouch {
    /// The panel is open (over the game, which keeps running).
    pub(super) open: bool,
    /// The panel's first row (it pages).
    first: usize,
    /// Fingers holding a mod's key: the finger, and the key name sent.
    held: Vec<(u64, String)>,
    /// The pins (`mod/name`), read from horizon.txt once.
    pins: Option<Vec<String>>,
}

/// A spot the panel or the pins answer.
#[derive(Clone, Debug, PartialEq)]
enum Spot {
    Toggle,
    Close,
    Page(i32),
    Hold(usize),
    Pin(usize),
    Pinned(usize),
}

fn inside([x, y, w, h]: [f32; 4], at: (f32, f32)) -> bool {
    at.0 >= x - 2.0 && at.0 < x + w + 2.0 && at.1 >= y - 2.0 && at.1 < y + h + 2.0
}

impl Game<'_> {
    /// Every action of the built-in native mods, by mod.
    pub(super) fn mod_actions(&self) -> Vec<ModAction> {
        let mut out = Vec::new();
        for row in &self.settings.mods.installed {
            let Some(page) = &row.native else { continue };
            if self.settings.mods.disabled.contains(&row.id) {
                continue;
            }
            for [name, label, default] in &page.keys {
                out.push(ModAction {
                    mod_id: row.id.clone(),
                    name: name.clone(),
                    default: default.clone(),
                    label: label.clone(),
                    menu: MENU_KEYS.iter().any(|(m, _)| *m == row.id),
                });
            }
            for &(id, name, default, label, menu) in EXTRA {
                if id == row.id && !out.iter().any(|a| a.mod_id == id && a.name == name) {
                    out.push(ModAction {
                        mod_id: id.into(),
                        name: name.into(),
                        default: default.into(),
                        label: label.into(),
                        menu,
                    });
                }
            }
        }
        out
    }

    /// A mod's title for the panel (`Zoom 2.0.0` → `Zoom`).
    fn mod_title(&self, id: &str) -> String {
        self.settings
            .mods
            .installed
            .iter()
            .find(|r| r.id == id)
            .map(|r| {
                let t = r.title.trim();
                match t.rsplit_once(' ') {
                    Some((name, v)) if v.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
                        name.to_owned()
                    }
                    _ => t.to_owned(),
                }
            })
            .unwrap_or_else(|| id.to_owned())
    }

    fn pins(&mut self) -> &Vec<String> {
        if self.touch.mods.pins.is_none() {
            let dir = Self::options_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let pins = horizon_client::ui_theme::preference(&dir, PREFERENCE)
                .map(|v| {
                    v.split(';')
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            self.touch.mods.pins = Some(pins);
        }
        self.touch.mods.pins.as_ref().unwrap()
    }

    fn toggle_pin(&mut self, action: &ModAction) {
        let key = format!("{}/{}", action.mod_id, action.name);
        let mut pins = self.pins().clone();
        if let Some(i) = pins.iter().position(|p| *p == key) {
            pins.remove(i);
        } else if pins.len() < 8 {
            pins.push(key);
        }
        let dir = Self::options_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let value = pins.join(";");
        horizon_client::ui_theme::set_preference(
            &dir,
            PREFERENCE,
            (!value.is_empty()).then_some(value.as_str()),
        );
        self.touch.mods.pins = Some(pins);
    }

    /// The pinned actions that show now (in an inventory, only those made for one).
    fn pinned_actions(&mut self, in_menu: bool) -> Vec<ModAction> {
        let pins = self.pins().clone();
        let actions = self.mod_actions();
        pins.iter()
            .filter_map(|p| {
                actions
                    .iter()
                    .find(|a| format!("{}/{}", a.mod_id, a.name) == *p)
                    .cloned()
            })
            .filter(|a| !in_menu || a.menu)
            .collect()
    }

    /// The key a press sends for `action`: the player's binding, or a spare F-key of its own
    /// when the mod leaves it unbound.
    fn mod_action_key(&mut self, action: &ModAction) -> String {
        let bound = self.native_mod_key(&action.mod_id, &action.name, &action.default);
        if bound != UNBOUND {
            return bound;
        }
        let taken: Vec<String> = self
            .settings
            .mods
            .keys
            .values()
            .flat_map(|k| k.values().cloned())
            .collect();
        let Some(spare) = (13..=25)
            .map(|n| format!("key.keyboard.f{n}"))
            .find(|k| !taken.contains(k))
        else {
            return bound;
        };
        self.settings
            .mods
            .keys
            .entry(action.mod_id.clone())
            .or_default()
            .insert(action.name.clone(), spare.clone());
        let dir = Self::options_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
        self.settings.mods.save(&dir);
        spare
    }

    /// A finger presses (or lets go of) a mod's action.
    fn mod_action(&mut self, finger: u64, action: &ModAction, pressed: bool) {
        if action.name == WHEEL_UP || action.name == WHEEL_DOWN {
            if pressed {
                let mut claimed = false;
                let steps = if action.name == WHEEL_UP { 1.0 } else { -1.0 };
                self.native_wheel(steps, &mut claimed);
            }
            return;
        }
        if pressed {
            let key = self.mod_action_key(action);
            self.native_panel_key(&key);
            self.native_key(&key, true);
            self.touch.mods.held.push((finger, key));
        }
    }

    /// A finger lifted: the key it held goes up. True when it was holding one.
    pub(super) fn mod_touch_release(&mut self, finger: u64) -> bool {
        let Some(i) = self.touch.mods.held.iter().position(|(f, _)| *f == finger) else {
            return false;
        };
        let (_, key) = self.touch.mods.held.remove(i);
        self.native_key(&key, false);
        true
    }

    /// The Mods button: right of the top row's camera view button, the same size (or where the
    /// player moved it in the touch layout editor).
    pub(super) fn mods_button(&self, batch: &HudBatch) -> [f32; 4] {
        let layout = self.touch_layout(batch);
        layout.mods_button()
    }

    /// The pinned buttons, down the right edge from under the top row, in columns that stop
    /// above the right thumb's buttons.
    fn pinned_spots(&mut self, batch: &HudBatch, in_menu: bool) -> Vec<([f32; 4], ModAction)> {
        let layout = self.touch_layout(batch);
        // The first where the touch layout puts it (under the top right corner by default), the
        // rest down from it, then in columns to the left, above the right thumb's buttons.
        let first = layout.pins_first(in_menu);
        let (size, gap) = (first.w, 5.0 * first.w / 22.0);
        let top = first.y;
        let bottom = if in_menu {
            batch.height - 4.0
        } else {
            layout
                .controls(false)
                .into_iter()
                .filter(|(_, a)| a.x + a.w > first.x && a.x < first.x + first.w && a.y > top)
                .map(|(_, a)| a.y)
                .fold(batch.height, f32::min)
                - gap
        };
        let per_column = (((bottom - top + gap) / (size + gap)).floor() as usize).max(1);
        let right_edge = first.x;
        self.pinned_actions(in_menu)
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let (column, row) = (i / per_column, i % per_column);
                let x = right_edge - column as f32 * (size + gap);
                ([x, top + row as f32 * (size + gap), size, size], a)
            })
            .collect()
    }

    /// The panel's frame and how many lines a page holds.
    fn panel_layout(&self, batch: &HudBatch) -> ([f32; 4], usize) {
        let w = 280.0f32.min(batch.width - 20.0);
        let h = (batch.height - 30.0).min(240.0);
        let rows = ((h - PANEL_HEAD - PANEL_FOOT) / LINE).floor().max(1.0) as usize;
        ([(batch.width - w) / 2.0, (batch.height - h) / 2.0, w, h], rows)
    }

    /// The panel's lines: a mod's name over its actions.
    fn panel_lines(&self, actions: &[ModAction]) -> Vec<Line> {
        let mut out = Vec::new();
        let mut last: Option<&str> = None;
        for (i, a) in actions.iter().enumerate() {
            if last != Some(a.mod_id.as_str()) {
                out.push(Line::Mod(a.mod_id.clone()));
                last = Some(&a.mod_id);
            }
            out.push(Line::Action(i));
        }
        out
    }

    /// An action line's two buttons: Press (or Step) and the pin.
    fn line_buttons([x, _, w, _]: [f32; 4], y: f32) -> ([f32; 4], [f32; 4]) {
        let pin = [x + w - 10.0 - 18.0, y + 2.0, 18.0, LINE - 4.0];
        let hold = [pin[0] - 4.0 - 40.0, y + 2.0, 40.0, LINE - 4.0];
        (hold, pin)
    }

    fn mod_spots(&mut self, batch: &HudBatch, in_menu: bool) -> Vec<([f32; 4], Spot)> {
        let mut out = Vec::new();
        if !in_menu && self.title.is_none() && self.screen == Screen::Playing {
            out.push((self.mods_button(batch), Spot::Toggle));
        }
        if self.touch.mods.open && !in_menu {
            let (frame, rows) = self.panel_layout(batch);
            let [x, y, w, h] = frame;
            out.push(([x + w - 22.0, y + 6.0, 16.0, 16.0], Spot::Close));
            let actions = self.mod_actions();
            let lines = self.panel_lines(&actions);
            for (row, line) in lines.iter().skip(self.touch.mods.first).take(rows).enumerate() {
                if let Line::Action(i) = line {
                    let ly = y + PANEL_HEAD + row as f32 * LINE;
                    let (hold, pin) = Self::line_buttons(frame, ly);
                    out.push((hold, Spot::Hold(*i)));
                    out.push((pin, Spot::Pin(*i)));
                }
            }
            if lines.len() > rows {
                out.push(([x + 8.0, y + h - 18.0, 24.0, 14.0], Spot::Page(-1)));
                out.push(([x + w - 32.0, y + h - 18.0, 24.0, 14.0], Spot::Page(1)));
            }
            // The rest of the panel takes the touch, so nothing behind it is pressed.
            return out;
        }
        for (i, (r, _)) in self.pinned_spots(batch, in_menu).into_iter().enumerate() {
            out.push((r, Spot::Pinned(i)));
        }
        out
    }

    /// A finger lands: whether the Mods button, the panel or a pin took it.
    pub(super) fn mod_touch_down(&mut self, batch: &HudBatch, finger: u64, at: (f32, f32), in_menu: bool) -> bool {
        if self.mod_actions().is_empty() {
            return false;
        }
        let spots = self.mod_spots(batch, in_menu);
        let hit = spots.iter().rev().find(|(r, _)| inside(*r, at)).map(|(_, s)| s.clone());
        let open = self.touch.mods.open && !in_menu;
        let Some(spot) = hit else {
            // A tap anywhere else closes the panel.
            if open {
                let (frame, _) = self.panel_layout(batch);
                if !inside(frame, at) {
                    self.touch.mods.open = false;
                }
                return true;
            }
            return false;
        };
        match spot {
            Spot::Toggle => {
                self.touch.mods.open = !self.touch.mods.open;
                self.touch.mods.first = 0;
            }
            Spot::Close => self.touch.mods.open = false,
            Spot::Page(dir) => {
                let (_, rows) = self.panel_layout(batch);
                let n = self.panel_lines(&self.mod_actions()).len();
                let first = self.touch.mods.first as i32 + dir * rows as i32;
                self.touch.mods.first = first.clamp(0, (n.saturating_sub(1)) as i32) as usize;
            }
            Spot::Hold(i) => {
                if let Some(a) = self.mod_actions().get(i).cloned() {
                    self.mod_action(finger, &a, true);
                }
            }
            Spot::Pin(i) => {
                if let Some(a) = self.mod_actions().get(i).cloned() {
                    self.toggle_pin(&a);
                }
            }
            Spot::Pinned(i) => {
                if let Some((_, a)) = self.pinned_spots(batch, in_menu).get(i).cloned() {
                    self.mod_action(finger, &a, true);
                }
            }
        }
        true
    }

    /// The Mods button, the panel and the pins, in the touch controls' style: dark translucent
    /// rounded plates, white marks, Horizon's violet for what's on.
    pub(super) fn draw_mod_touch(&mut self, batch: &mut HudBatch, in_menu: bool) {
        if self.mod_actions().is_empty() {
            return;
        }
        let held: Vec<String> = self.touch.mods.held.iter().map(|(_, k)| k.clone()).collect();
        let pinned = self.pinned_spots(batch, in_menu);
        let panel = self.touch.mods.open && !in_menu;
        let button = (!in_menu && self.title.is_none() && self.screen == Screen::Playing)
            .then(|| self.mods_button(batch));
        let actions = if panel { self.mod_actions() } else { Vec::new() };
        let lines = self.panel_lines(&actions);
        let pins = self.pins().clone();
        let titles: Vec<(String, String)> = lines
            .iter()
            .filter_map(|l| match l {
                Line::Mod(id) => Some((id.clone(), self.mod_title(id))),
                Line::Action(_) => None,
            })
            .collect();
        let bound: Vec<String> = actions
            .iter()
            .map(|a| self.native_mod_key(&a.mod_id, &a.name, &a.default))
            .collect();
        let opacity = (self.settings.controller.touch_opacity * 2.0).clamp(0.05, 2.0);
        let alpha = |a: u8| (f32::from(a) * opacity).min(255.0) as u8;
        let atlas = &self.gui.atlas;
        let text = |batch: &mut HudBatch, s: &str, x: f32, y: f32, colour: u32| {
            batch.text_styled(atlas, &Text::literal(s), x.round(), y.round(), colour, true);
        };
        let centred = |batch: &mut HudBatch, s: &str, [x, y, w, h]: [f32; 4], colour: u32| {
            let t = Text::literal(s);
            let tw = atlas.font.width_text(&t);
            batch.text_styled(atlas, &t, (x + (w - tw) / 2.0).round(), (y + (h - 8.0) / 2.0).round(), colour, true);
        };
        if let Some(b) = button {
            let (plate, edge) = if panel {
                (rgba(154, 134, 255, alpha(210)), rgba(200, 190, 255, alpha(230)))
            } else {
                (rgba(0, 0, 0, alpha(95)), rgba(255, 255, 255, alpha(70)))
            };
            plate_with_edge(batch, atlas, b, 4.0, plate, edge);
            // Four rounded tiles: the mods' sign.
            let (cx, cy) = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
            let tile = (b[3] * 0.24).max(2.5);
            let gap = (tile * 0.45).max(1.0);
            let ink = rgba(255, 255, 255, alpha(235));
            for (dx, dy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let x = cx + if dx < 0.0 { -gap / 2.0 - tile } else { gap / 2.0 };
                let y = cy + if dy < 0.0 { -gap / 2.0 - tile } else { gap / 2.0 };
                round_rect(batch, atlas, [x, y, tile, tile], tile * 0.3, ink);
            }
        }
        for ([x, y, w, h], a) in &pinned {
            let key = self.native_mod_key(&a.mod_id, &a.name, &a.default);
            let down = held.contains(&key);
            let (plate, edge) = if down {
                (rgba(154, 134, 255, alpha(215)), rgba(220, 212, 255, alpha(240)))
            } else {
                (rgba(0, 0, 0, alpha(95)), rgba(255, 255, 255, alpha(80)))
            };
            plate_with_edge(batch, atlas, [*x, *y, *w, *h], w / 2.0, plate, edge);
            let short: String = a.label.chars().take(4).collect();
            centred(batch, &short, [*x, *y, *w, *h], rgba(255, 255, 255, 240));
        }
        if !panel {
            return;
        }
        let (frame, rows) = self.panel_layout(batch);
        let [x, y, w, h] = frame;
        batch.fill(atlas, 0.0, 0.0, batch.width, batch.height, rgba(0, 0, 0, 110));
        plate_with_edge(batch, atlas, frame, 8.0, rgba(16, 16, 24, 238), rgba(154, 134, 255, 150));
        text(batch, "Mod Controls", x + 10.0, y + 8.0, rgba(255, 255, 255, 255));
        text(batch, "Press holds a key · pin keeps it on screen", x + 10.0, y + 19.0, rgba(150, 150, 165, 255));
        // The close button: a soft circle with an X.
        let close = [x + w - 22.0, y + 6.0, 16.0, 16.0];
        round_rect(batch, atlas, close, 8.0, rgba(255, 255, 255, 30));
        cross(batch, atlas, (close[0] + 8.0, close[1] + 8.0), 3.5, rgba(255, 255, 255, 220));
        batch.fill(atlas, x + 8.0, y + PANEL_HEAD - 4.0, w - 16.0, 1.0, rgba(255, 255, 255, 25));
        if actions.is_empty() {
            text(batch, "No mod has keys to press.", x + 10.0, y + PANEL_HEAD + 4.0, rgba(180, 180, 190, 255));
            return;
        }
        for (row, line) in lines.iter().skip(self.touch.mods.first).take(rows).enumerate() {
            let ly = y + PANEL_HEAD + row as f32 * LINE;
            match line {
                Line::Mod(id) => {
                    let title = titles.iter().find(|(i, _)| i == id).map_or(id.as_str(), |(_, t)| t.as_str());
                    text(batch, &title.to_uppercase(), x + 10.0, ly + 7.0, rgba(170, 155, 255, 255));
                }
                Line::Action(i) => {
                    let a = &actions[*i];
                    let (hold, pin) = Self::line_buttons(frame, ly);
                    let max = hold[0] - x - 20.0;
                    let mut shown = a.label.clone();
                    while atlas.font.width_text(&Text::literal(&shown)) > max && shown.len() > 3 {
                        shown.pop();
                    }
                    if shown != a.label {
                        shown.push('…');
                    }
                    text(batch, &shown, x + 16.0, ly + 6.0, rgba(235, 235, 240, 255));
                    let down = held.contains(&bound[*i]);
                    round_rect(batch, atlas, hold, hold[3] / 2.0, if down { rgba(154, 134, 255, 240) } else { rgba(255, 255, 255, 45) });
                    let verb = if a.name == WHEEL_UP || a.name == WHEEL_DOWN { "Step" } else { "Press" };
                    centred(batch, verb, hold, rgba(255, 255, 255, 240));
                    let on = pins.contains(&format!("{}/{}", a.mod_id, a.name));
                    round_rect(batch, atlas, pin, pin[3] / 2.0, if on { rgba(154, 134, 255, 240) } else { rgba(255, 255, 255, 30) });
                    pin_mark(batch, atlas, pin, if on { rgba(255, 255, 255, 250) } else { rgba(255, 255, 255, 150) });
                }
            }
        }
        if lines.len() > rows {
            let page = self.touch.mods.first / rows + 1;
            let pages = lines.len().div_ceil(rows);
            for (r, label) in [([x + 8.0, y + h - 18.0, 24.0, 14.0], "<"), ([x + w - 32.0, y + h - 18.0, 24.0, 14.0], ">")] {
                round_rect(batch, atlas, r, 7.0, rgba(255, 255, 255, 40));
                centred(batch, label, r, rgba(255, 255, 255, 230));
            }
            centred(batch, &format!("{page} / {pages}"), [x, y + h - 18.0, w, 14.0], rgba(150, 150, 165, 255));
        }
    }
}

/// A line of the Mod Controls panel.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Mod(String),
    Action(usize),
}

/// The panel's header and footer heights, and one line's.
const PANEL_HEAD: f32 = 34.0;
const PANEL_FOOT: f32 = 22.0;
const LINE: f32 = 18.0;

/// A filled rectangle with rounded corners (`r` GUI px).
pub(super) fn round_rect(batch: &mut HudBatch, atlas: &horizon_client::hud::HudAtlas, [x, y, w, h]: [f32; 4], r: f32, colour: u32) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r < 0.5 {
        batch.fill(atlas, x, y, w, h, colour);
        return;
    }
    batch.fill(atlas, x + r, y, w - 2.0 * r, h, colour);
    batch.fill(atlas, x, y + r, r, h - 2.0 * r, colour);
    batch.fill(atlas, x + w - r, y + r, r, h - 2.0 * r, colour);
    const STEPS: usize = 6;
    for (cx, cy, start) in [
        (x + r, y + r, std::f32::consts::PI),
        (x + w - r, y + r, 1.5 * std::f32::consts::PI),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 0.5 * std::f32::consts::PI),
    ] {
        for i in 0..STEPS {
            let a0 = start + i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            let a1 = start + (i + 1) as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            let p0 = [cx + r * a0.cos(), cy + r * a0.sin()];
            let p1 = [cx + r * a1.cos(), cy + r * a1.sin()];
            batch.fill_quad(atlas, [[cx, cy], p0, p1, p1], colour);
        }
    }
}

/// A rounded plate with a 1 px edge.
pub(super) fn plate_with_edge(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    [x, y, w, h]: [f32; 4],
    r: f32,
    plate: u32,
    edge: u32,
) {
    round_rect(batch, atlas, [x, y, w, h], r, edge);
    round_rect(batch, atlas, [x + 1.0, y + 1.0, w - 2.0, h - 2.0], (r - 1.0).max(0.0), plate);
}

/// An X of two bars, `r` from its middle to each tip.
fn cross(batch: &mut HudBatch, atlas: &horizon_client::hud::HudAtlas, (cx, cy): (f32, f32), r: f32, colour: u32) {
    let k = 0.6 * std::f32::consts::FRAC_1_SQRT_2;
    for (dx, dy) in [(1.0f32, 1.0f32), (1.0, -1.0)] {
        let n = (-dy * k, dx * k);
        let a = (cx - dx * r, cy - dy * r);
        let b = (cx + dx * r, cy + dy * r);
        batch.fill_quad(
            atlas,
            [[a.0 + n.0, a.1 + n.1], [b.0 + n.0, b.1 + n.1], [b.0 - n.0, b.1 - n.1], [a.0 - n.0, a.1 - n.1]],
            colour,
        );
    }
}

/// A pin: a round head over a short needle.
fn pin_mark(batch: &mut HudBatch, atlas: &horizon_client::hud::HudAtlas, [x, y, w, h]: [f32; 4], colour: u32) {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    round_rect(batch, atlas, [cx - 2.5, cy - 4.0, 5.0, 5.0], 2.5, colour);
    batch.fill(atlas, cx - 0.5, cy + 1.0, 1.0, 3.5, colour);
}
