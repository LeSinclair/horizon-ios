//! **Horizon addition:** Get Packs… on the resource pack screen and Get Shaders… on the shader
//! pack page open this screen: resource or shader packs from modrinth.com ([`crate::modrinth`],
//! the same search and install the phone launcher's Get mods › Modrinth uses), drawn with the
//! vanilla widgets. Get installs the pack into `resourcepacks/` or `shaderpacks/`; Done goes
//! back to the screen it came from, which then lists it.
use crate::{
    modrinth::{self, Job, PackKind, Search, Shared},
    screen_draw::{self as d, Draw, Measure, TextField},
    text::{Style, Text},
};
use std::{collections::HashMap, path::PathBuf, time::Instant};

const ROW: i32 = 36;
const TOP: i32 = 48;
/// Typing pauses this long before the search runs (Return runs it at once).
const SETTLE_MS: u128 = 600;

/// What a click asks the options screen to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// A button was pressed (the click sound).
    Click,
    Done,
}

pub struct ModrinthScreen {
    pub kind: PackKind,
    pub width: i32,
    pub height: i32,
    pub in_world: bool,
    dir: PathBuf,
    state: Shared,
    search: TextField,
    /// When the words last changed, until their search starts.
    edited: Option<Instant>,
    /// The words the shown search is for.
    query: String,
    pub focus_at: Instant,
    scroll: f64,
    /// The scroller held at this pointer y.
    held: Option<f64>,
    /// Packs already in the folder from Modrinth (project id → file), with the installs it
    /// was read after.
    installed: (usize, HashMap<String, String>),
}

impl std::fmt::Debug for ModrinthScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModrinthScreen").field("kind", &self.kind).field("query", &self.query).finish()
    }
}

impl ModrinthScreen {
    pub fn new(kind: PackKind, dir: PathBuf, width: i32, height: i32, in_world: bool) -> Self {
        let mut search = TextField::new(0, 0, 200, 20);
        search.max_length = 64;
        search.hint = Some(Text::literal("Search Modrinth").with_style(&Style {
            color: Some(d::GRAY),
            italic: Some(true),
            ..Style::default()
        }));
        search.message = "Search Modrinth".into();
        let installed = (0, modrinth::installed(&dir));
        let mut s = Self {
            kind,
            width,
            height,
            in_world,
            dir,
            state: Shared::default(),
            search,
            edited: None,
            query: String::new(),
            focus_at: Instant::now(),
            scroll: 0.0,
            held: None,
            installed,
        };
        s.resize(width, height);
        modrinth::search(&s.state, kind, "");
        s
    }

    fn title(&self) -> Text {
        Text::literal(match self.kind {
            PackKind::Resource => "Get Resource Packs from Modrinth",
            PackKind::Shader => "Get Shader Packs from Modrinth",
        })
    }

    /// Installs that finished on this screen (the pack list is read again on Done).
    pub fn installs(&self) -> usize {
        self.lock().jobs.values().filter(|j| matches!(j, Job::Done(_))).count()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, modrinth::State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        self.width = width;
        self.height = height;
        self.search.x = width / 2 - 100;
        self.search.y = 22;
        self.set_scroll(self.scroll);
    }

    /// The list's left edge and width.
    fn list_x(&self) -> (i32, i32) {
        let w = (self.width - 20).clamp(160, 340);
        ((self.width - w) / 2, w)
    }
    fn bottom(&self) -> i32 {
        (self.height - 36).max(TOP + ROW)
    }
    fn done_button(&self) -> (i32, i32) {
        (self.width / 2 - 75, self.height - 28)
    }

    fn projects(&self) -> Option<Vec<modrinth::Project>> {
        match &self.lock().search {
            Search::Done { kind, projects, .. } if *kind == self.kind => Some(projects.clone()),
            _ => None,
        }
    }
    fn content(&self) -> i32 {
        self.projects().map_or(0, |p| p.len() as i32 * ROW + 4)
    }
    fn max_scroll(&self) -> f64 {
        (self.content() - (self.bottom() - TOP)).max(0) as f64
    }
    fn set_scroll(&mut self, v: f64) {
        self.scroll = v.clamp(0.0, self.max_scroll());
    }
    fn scroll_bar_x(&self) -> i32 {
        let (x, w) = self.list_x();
        x + w + 2
    }
    fn scroller_height(&self) -> i32 {
        let h = self.bottom() - TOP;
        let content = self.content().max(1);
        (h * h / content).clamp(32, (h - 8).max(32))
    }

    /// Starts the search for the typed words once typing paused; call every frame.
    pub fn tick(&mut self) {
        if self.edited.is_some_and(|at| at.elapsed().as_millis() >= SETTLE_MS) {
            self.run_search();
        }
    }
    fn run_search(&mut self) {
        self.edited = None;
        let query = self.search.value.trim().to_owned();
        if query != self.query || matches!(self.lock().search, Search::Failed { .. }) {
            self.query = query.clone();
            self.scroll = 0.0;
            modrinth::search(&self.state, self.kind, &query);
        }
    }

    /// The Get button of the row at `i` (its top `y`).
    fn get_button(&self, y: i32) -> [i32; 4] {
        let (x, w) = self.list_x();
        [x + w - 8 - 56, y + (ROW - 20) / 2, 56, 20]
    }

    pub fn click(&mut self, m: &Measure, x: f64, y: f64) -> Action {
        let p = (x.floor() as i32, y.floor() as i32);
        if self.search.contains(x, y) {
            self.search.focused = true;
            self.focus_at = Instant::now();
            self.search.click(m, x, false);
            return Action::None;
        }
        // A tap elsewhere ends the typing (and the phone keyboard): search now.
        if self.search.focused {
            self.search.focused = false;
            self.run_search();
        }
        let (bx, by) = self.done_button();
        if d::inside(p, bx, by, 150, 20) {
            return Action::Done;
        }
        if self.max_scroll() > 0.0 && d::inside(p, self.scroll_bar_x(), TOP, 6, self.bottom() - TOP) {
            self.held = Some(y);
            return Action::None;
        }
        let failed = matches!(self.lock().search, Search::Failed { .. });
        if failed {
            let r = self.retry_button();
            if d::inside(p, r[0], r[1], r[2], r[3]) {
                self.query = String::from("\u{0}");
                self.run_search();
                return Action::Click;
            }
            return Action::None;
        }
        let Some(projects) = self.projects() else {
            return Action::None;
        };
        if p.1 < TOP || p.1 >= self.bottom() {
            return Action::None;
        }
        let jobs = self.lock().jobs.clone();
        for (i, project) in projects.iter().enumerate() {
            let row_y = TOP + 2 + i as i32 * ROW - self.scroll as i32;
            let b = self.get_button(row_y);
            if d::inside(p, b[0], b[1], b[2], b[3]) {
                let busy = matches!(jobs.get(&project.id), Some(Job::Working | Job::Done(_)))
                    || self.installed.1.contains_key(&project.id);
                if busy {
                    return Action::None;
                }
                modrinth::install(&self.state, &project.id, self.dir.clone());
                return Action::Click;
            }
        }
        Action::None
    }
    fn retry_button(&self) -> [i32; 4] {
        [self.width / 2 - 50, TOP + 44, 100, 20]
    }

    pub fn drag(&mut self, y: f64) {
        let Some(from) = self.held else {
            return;
        };
        let track = (self.bottom() - TOP - self.scroller_height()).max(1) as f64;
        self.set_scroll(self.scroll + (y - from) * self.max_scroll() / track);
        self.held = Some(y);
    }
    pub fn release(&mut self) {
        self.held = None;
    }
    pub fn scroll(&mut self, amount: f64) {
        self.set_scroll(self.scroll - amount * 18.0);
    }

    pub fn search_focused(&self) -> bool {
        self.search.focused
    }
    pub fn type_text(&mut self, m: &Measure, s: &str) {
        if self.search.focused && self.search.insert_text(m, s) {
            self.edited = Some(Instant::now());
        }
    }
    pub fn erase(&mut self, m: &Measure, count: isize) {
        if self.search.focused && self.search.delete_chars(m, -count) {
            self.edited = Some(Instant::now());
        }
    }
    /// Return searches at once; the field's own keys move its cursor. True when handled.
    pub fn key(&mut self, m: &Measure, key: winit::keyboard::KeyCode, shift: bool, ctrl: bool) -> bool {
        use winit::keyboard::KeyCode as K;
        if !self.search.focused {
            return false;
        }
        if matches!(key, K::Enter | K::NumpadEnter) {
            self.search.focused = false;
            self.run_search();
            return true;
        }
        match self.search.key(m, key, shift, ctrl) {
            Some(changed) => {
                if changed {
                    self.edited = Some(Instant::now());
                }
                true
            }
            None => false,
        }
    }
    pub fn shortcut(
        &mut self,
        m: &Measure,
        shortcut: crate::clipboard::EditShortcut,
        clipboard: &mut dyn crate::clipboard::Clipboard,
    ) -> bool {
        if !self.search.focused {
            return false;
        }
        if self.search.shortcut(m, shortcut, clipboard) {
            self.edited = Some(Instant::now());
        }
        true
    }

    pub fn draw(&mut self, m: &Measure, mouse: (i32, i32)) -> Vec<Draw> {
        let mut out = Vec::new();
        crate::widgets::begin_screen(|| crate::widgets::ScreenInfo::new("modrinth", self.title().plain()));
        let title = self.title();
        d::string_widget(&mut out, m, &title, d::center_left(self.width / 2, m.width(&title)), 8, 0);
        let blink = self.focus_at.elapsed().as_millis() as u64;
        self.search.draw(&mut out, m, blink, None);

        let (lx, lw) = self.list_x();
        let bottom = self.bottom();
        let prefix = if self.in_world { "inworld_" } else { "" };
        d::blit(
            &mut out,
            &format!("textures/gui/{prefix}menu_list_background.png"),
            lx,
            TOP,
            ((lx + lw) as f32, (bottom + self.scroll as i32) as f32),
            lw,
            bottom - TOP,
            [32, 32],
        );
        let (search, jobs) = {
            let s = self.lock();
            (s.search.clone(), s.jobs.clone())
        };
        let done = jobs.values().filter(|j| matches!(j, Job::Done(_))).count();
        if self.installed.0 != done {
            self.installed = (done, modrinth::installed(&self.dir));
        }
        let centered = |out: &mut Vec<Draw>, text: &str, y: i32, color: u32| {
            let t = Text::literal(text).with_color(color);
            d::text(out, t.clone(), d::center_left(self.width / 2, m.width(&t)), y, d::WHITE, true);
        };
        let gray = d::GRAY;
        match &search {
            Search::Done { kind, projects, .. } if *kind == self.kind => {
                if projects.is_empty() {
                    centered(&mut out, "Nothing found. Try other words.", TOP + 20, gray);
                }
                self.set_scroll(self.scroll);
                out.push(Draw::Scissor {
                    x0: lx.clamp(0, self.width),
                    y0: TOP.clamp(0, self.height),
                    x1: (lx + lw).clamp(0, self.width),
                    y1: bottom.clamp(0, self.height),
                });
                let text_w = lw - 8 - 56 - 12 - 6;
                for (i, p) in projects.iter().enumerate() {
                    let y = TOP + 2 + i as i32 * ROW - self.scroll as i32;
                    if y + ROW < TOP || y > bottom {
                        continue;
                    }
                    let downloads = match p.downloads {
                        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
                        n if n >= 1_000 => format!("{:.0}k", n as f64 / 1e3),
                        n => n.to_string(),
                    };
                    let name = Text::literal(p.title.clone());
                    d::string_widget(&mut out, m, &name, lx + 6, y + 4, text_w);
                    let line = Text::literal(format!("{downloads} downloads · {}", p.description)).with_color(gray);
                    d::string_widget(&mut out, m, &line, lx + 6, y + 16, text_w);
                    let (label, active) = match jobs.get(&p.id) {
                        Some(Job::Working) => ("Getting...", false),
                        Some(Job::Done(_)) => ("Installed", false),
                        _ if self.installed.1.contains_key(&p.id) => ("Installed", false),
                        Some(Job::Failed(_)) => ("Retry", true),
                        None => ("Get", true),
                    };
                    let b = self.get_button(y);
                    let hover = active && d::inside(mouse, b[0], b[1], b[2], b[3]) && mouse.1 >= TOP && mouse.1 < bottom;
                    crate::widgets::widget_cursor(hover, active);
                    d::button(&mut out, m, &Text::literal(label), b[0], b[1], b[2], b[3], active, hover);
                    if let Some(Job::Failed(e)) = jobs.get(&p.id)
                        && hover
                    {
                        d::tooltip(&mut out, m, &Text::literal(e.clone()), mouse);
                    }
                }
                out.push(Draw::NoScissor);
            }
            Search::Failed { error, .. } => {
                centered(&mut out, "Modrinth didn't answer", TOP + 14, 0xFFFFFF);
                centered(&mut out, error, TOP + 28, gray);
                let r = self.retry_button();
                let hover = d::inside(mouse, r[0], r[1], r[2], r[3]);
                crate::widgets::widget_cursor(hover, true);
                d::button(&mut out, m, &Text::literal("Try Again"), r[0], r[1], r[2], r[3], true, hover);
            }
            _ => centered(&mut out, "Searching Modrinth...", TOP + 20, gray),
        }
        d::blit(&mut out, &format!("textures/gui/{prefix}header_separator.png"), lx, TOP - 2, (0.0, 0.0), lw, 2, [32, 2]);
        d::blit(&mut out, &format!("textures/gui/{prefix}footer_separator.png"), lx, bottom, (0.0, 0.0), lw, 2, [32, 2]);
        if self.max_scroll() > 0.0 {
            let h = bottom - TOP;
            let sh = self.scroller_height();
            let sy = TOP + (self.scroll / self.max_scroll() * (h - sh) as f64) as i32;
            d::sprite(&mut out, "widget/scroller_background", self.scroll_bar_x(), TOP, 6, h);
            d::sprite(&mut out, "widget/scroller", self.scroll_bar_x(), sy, 6, sh);
        }
        let (bx, by) = self.done_button();
        let hover = d::inside(mouse, bx, by, 150, 20);
        crate::widgets::widget_cursor(hover, true);
        d::button(&mut out, m, &Text::translate("gui.done", &[]), bx, by, 150, 20, true, hover);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_fits_a_phone_and_a_window() {
        for (w, h) in [(320, 180), (427, 240), (640, 360)] {
            let s = ModrinthScreen::new(PackKind::Resource, std::env::temp_dir(), w, h, false);
            let (x, lw) = s.list_x();
            assert!(x >= 0 && x + lw + 8 <= w, "{w}x{h}");
            assert!(s.bottom() + 2 <= s.done_button().1);
            let b = s.get_button(TOP);
            assert!(b[0] > x && b[0] + b[2] <= x + lw);
        }
    }
}
