//! **Horizon addition:** Get Packs… on the resource pack screen and Get Shaders… on the shader
//! pack page open this screen: resource or shader packs from modrinth.com ([`crate::modrinth`],
//! the same search and install the phone launcher's Get mods › Modrinth uses), drawn with the
//! vanilla widgets. A search box, Sort (best match, downloads, follows, newest, updated) and
//! Groups (Modrinth's categories, features, resolutions or performance, plus "26.3 only"),
//! pages of 20, 50 or 100 with < >, and each pack's icon, author, downloads, follows and last
//! update. Get installs the pack into `resourcepacks/` or `shaderpacks/`; Done goes back to the
//! screen it came from, which then lists it.
use crate::{
    font::Patch,
    hud::{HudAtlas, PACK_ICON_SIZE, PACK_ICON_SLOTS},
    modrinth::{self, Job, PackKind, Query, Search, Shared, Sort},
    screen_draw::{self as d, Draw, Measure, TextField},
    text::{Style, Text},
};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Instant};

const ROW: i32 = 40;
const TOP: i32 = 46;
/// Typing pauses this long before the search runs (Return runs it at once).
const SETTLE_MS: u128 = 600;
/// The Sort and Groups buttons' width.
const PICK_W: i32 = 64;
/// The prefix of an icon blit's texture, before the icon's URL.
const ICON: &str = "modrinth-icon:";
const YELLOW: u32 = 0xFFFF55;
const GREEN: u32 = 0x55FF55;

/// What a click asks the options screen to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// A button was pressed (the click sound).
    Click,
    Done,
}

/// The chooser shown over the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    Sort,
    Groups,
}

/// A button in the chooser.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Sort(Sort),
    /// Clear every group.
    AnyGroup,
    ThisVersion,
    Group(&'static str),
}

type PanelLayout = (Vec<(i32, String)>, i32, Vec<([i32; 4], String, bool, Pick)>);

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
    /// The search shown (or asked for).
    query: Query,
    panel: Option<Panel>,
    pub focus_at: Instant,
    scroll: f64,
    panel_scroll: f64,
    /// The scroller held at this pointer y.
    held: Option<f64>,
    /// Packs already in the folder from Modrinth (project id → file), with the installs it
    /// was read after.
    installed: (usize, HashMap<String, String>),
    /// The icons this frame's draws name (texture → RGBA), for [`Self::bind_icons`].
    icons: HashMap<String, Arc<[u8]>>,
}

impl std::fmt::Debug for ModrinthScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModrinthScreen").field("kind", &self.kind).field("query", &self.query).finish()
    }
}

/// `s` as a label, clipped with "..." when wider than `w`.
fn fit(m: &Measure, s: &str, w: i32) -> Text {
    let t = Text::literal(s);
    if m.width(&t) <= w { t } else { d::clip(m, &t, w) }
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
            query: Query::new(kind),
            panel: None,
            focus_at: Instant::now(),
            scroll: 0.0,
            panel_scroll: 0.0,
            held: None,
            installed,
            icons: HashMap::new(),
        };
        s.resize(width, height);
        modrinth::search(&s.state, &s.query);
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
        let (x, w) = self.list_x();
        self.search.x = x + 1;
        self.search.y = 20;
        self.search.width = w - 2 * (PICK_W + 4) - 2;
        self.set_scroll(self.offset());
    }

    /// The list's left edge and width.
    fn list_x(&self) -> (i32, i32) {
        let w = (self.width - 20).clamp(160, 360);
        ((self.width - w) / 2, w)
    }
    fn bottom(&self) -> i32 {
        (self.height - 30).max(TOP + ROW)
    }
    /// The Sort and Groups buttons.
    fn pick_buttons(&self) -> [[i32; 4]; 2] {
        let (x, w) = self.list_x();
        let right = x + w;
        [[right - 2 * PICK_W - 4, 20, PICK_W, 20], [right - PICK_W, 20, PICK_W, 20]]
    }
    /// The footer: previous page, next page, Done, page size.
    fn footer(&self) -> [[i32; 4]; 4] {
        let (x, w) = self.list_x();
        let y = self.height - 25;
        // < 1/57 > on the left, the page size on the right, Done between.
        let (left, right) = (x + 106, x + w - 64);
        let done_w = (right - left).clamp(40, 150);
        let done_x = left + (right - left - done_w) / 2;
        [[x, y, 20, 20], [x + 82, y, 20, 20], [done_x, y, done_w, 20], [x + w - 60, y, 60, 20]]
    }

    fn results(&self) -> Option<(Vec<modrinth::Project>, usize)> {
        match &self.lock().search {
            Search::Done { query, projects, total } if query.kind == self.kind => {
                Some((projects.clone(), *total))
            }
            _ => None,
        }
    }
    fn content(&self) -> i32 {
        if self.panel.is_some() {
            return self.panel_layout().1;
        }
        self.results().map_or(0, |(p, _)| p.len() as i32 * ROW + 16)
    }
    fn offset(&self) -> f64 {
        if self.panel.is_some() { self.panel_scroll } else { self.scroll }
    }
    fn max_scroll(&self) -> f64 {
        (self.content() - (self.bottom() - TOP)).max(0) as f64
    }
    fn set_scroll(&mut self, v: f64) {
        let v = v.clamp(0.0, self.max_scroll());
        if self.panel.is_some() {
            self.panel_scroll = v;
        } else {
            self.scroll = v;
        }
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
        let text = self.search.value.trim().to_owned();
        if text != self.query.text || matches!(self.lock().search, Search::Failed { .. }) {
            self.query.text = text;
            self.query.page = 0;
            self.start();
        }
    }
    /// Runs [`Self::query`] and shows it from its top.
    fn start(&mut self) {
        self.scroll = 0.0;
        modrinth::search(&self.state, &self.query);
    }

    /// The Get button of the row whose top is `y`.
    fn get_button(&self, y: i32) -> [i32; 4] {
        let (x, w) = self.list_x();
        [x + w - 6 - 50, y + (ROW - 20) / 2, 50, 20]
    }

    /// The chooser's headings (y, text), its height, and its buttons (rect, label, chosen,
    /// pick), in screen coordinates before scrolling.
    fn panel_layout(&self) -> PanelLayout {
        let (x, w) = self.list_x();
        let cols = ((w - 8) / 84).max(2);
        let bw = (w - 8 - (cols - 1) * 4) / cols;
        let mut sections: Vec<(String, Vec<(String, bool, Pick)>)> = Vec::new();
        match self.panel {
            Some(Panel::Sort) => sections.push((
                "Sort by".into(),
                Sort::ALL
                    .iter()
                    .map(|s| (s.label().to_owned(), *s == self.query.sort, Pick::Sort(*s)))
                    .collect(),
            )),
            Some(Panel::Groups) => {
                sections.push((
                    "Show".into(),
                    vec![
                        ("All groups".into(), self.query.groups.is_empty(), Pick::AnyGroup),
                        (
                            format!("{} only", modrinth::GAME_VERSION),
                            self.query.this_version,
                            Pick::ThisVersion,
                        ),
                    ],
                ));
                for (heading, tags) in self.kind.groups() {
                    sections.push((
                        (*heading).to_owned(),
                        tags.iter()
                            .map(|t| {
                                let on = self.query.groups.iter().any(|g| g == t);
                                (modrinth::group_label(t), on, Pick::Group(t))
                            })
                            .collect(),
                    ));
                }
            }
            None => {}
        }
        let (mut headings, mut buttons) = (Vec::new(), Vec::new());
        let mut y = TOP + 4;
        for (heading, items) in sections {
            headings.push((y, heading));
            y += 12;
            let rows = (items.len() as i32 + cols - 1) / cols;
            for (i, (label, on, pick)) in items.into_iter().enumerate() {
                let (c, r) = (i as i32 % cols, i as i32 / cols);
                buttons.push(([x + 4 + c * (bw + 4), y + r * 22, bw, 20], label, on, pick));
            }
            y += rows * 22 + 4;
        }
        (headings, y - TOP, buttons)
    }

    fn groups_label(&self) -> String {
        let n = self.query.groups.len() + usize::from(self.query.this_version);
        match (n, self.query.groups.first()) {
            (0, _) => "All groups".into(),
            (1, Some(g)) => modrinth::group_label(g),
            (1, None) => format!("{} only", modrinth::GAME_VERSION),
            _ => format!("{n} groups"),
        }
    }

    fn pick(&mut self, pick: Pick) {
        match pick {
            Pick::Sort(s) => {
                self.query.sort = s;
                self.panel = None;
            }
            Pick::AnyGroup => {
                self.query.groups.clear();
                self.query.this_version = false;
            }
            Pick::ThisVersion => self.query.this_version = !self.query.this_version,
            Pick::Group(tag) => {
                if let Some(i) = self.query.groups.iter().position(|g| g == tag) {
                    self.query.groups.remove(i);
                } else {
                    self.query.groups.push(tag.to_owned());
                }
            }
        }
        self.query.page = 0;
        self.start();
    }

    pub fn click(&mut self, m: &Measure, x: f64, y: f64) -> Action {
        let p = (x.floor() as i32, y.floor() as i32);
        if self.search.contains(x, y) {
            self.search.focused = true;
            self.panel = None;
            self.focus_at = Instant::now();
            self.search.click(m, x, false);
            return Action::None;
        }
        // A tap elsewhere ends the typing (and the phone keyboard): search now.
        if self.search.focused {
            self.search.focused = false;
            self.run_search();
        }
        let [sort, groups] = self.pick_buttons();
        for (r, panel) in [(sort, Panel::Sort), (groups, Panel::Groups)] {
            if d::inside(p, r[0], r[1], r[2], r[3]) {
                self.panel = if self.panel == Some(panel) { None } else { Some(panel) };
                self.panel_scroll = 0.0;
                return Action::Click;
            }
        }
        let [prev, next, done, size] = self.footer();
        if d::inside(p, done[0], done[1], done[2], done[3]) {
            if self.panel.take().is_some() {
                return Action::Click;
            }
            return Action::Done;
        }
        if d::inside(p, size[0], size[1], size[2], size[3]) {
            let sizes = modrinth::PAGE_SIZES;
            let i = sizes.iter().position(|s| *s == self.query.per_page).unwrap_or(0);
            // The first result shown stays on the page it lands on.
            let first = self.query.page * self.query.per_page;
            self.query.per_page = sizes[(i + 1) % sizes.len()];
            self.query.page = first / self.query.per_page;
            self.start();
            return Action::Click;
        }
        if let Some((_, total)) = self.results() {
            let pages = self.query.pages(total);
            if d::inside(p, prev[0], prev[1], prev[2], prev[3]) && self.query.page > 0 {
                self.query.page -= 1;
                self.start();
                return Action::Click;
            }
            if d::inside(p, next[0], next[1], next[2], next[3]) && self.query.page + 1 < pages {
                self.query.page += 1;
                self.start();
                return Action::Click;
            }
        }
        if self.max_scroll() > 0.0 && d::inside(p, self.scroll_bar_x(), TOP, 6, self.bottom() - TOP) {
            self.held = Some(y);
            return Action::None;
        }
        if p.1 < TOP || p.1 >= self.bottom() {
            return Action::None;
        }
        if self.panel.is_some() {
            let shift = self.panel_scroll as i32;
            for (r, _, _, pick) in self.panel_layout().2 {
                if d::inside(p, r[0], r[1] - shift, r[2], r[3]) {
                    self.pick(pick);
                    return Action::Click;
                }
            }
            return Action::None;
        }
        let failed = matches!(self.lock().search, Search::Failed { .. });
        if failed {
            let r = self.retry_button();
            if d::inside(p, r[0], r[1], r[2], r[3]) {
                self.start();
                return Action::Click;
            }
            return Action::None;
        }
        let Some((projects, _)) = self.results() else {
            return Action::None;
        };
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
        self.set_scroll(self.offset() + (y - from) * self.max_scroll() / track);
        self.held = Some(y);
    }
    pub fn release(&mut self) {
        self.held = None;
    }
    pub fn scroll(&mut self, amount: f64) {
        self.set_scroll(self.offset() - amount * 18.0);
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
    /// Return searches at once; the field's own keys move its cursor; Escape closes the
    /// chooser. True when handled.
    pub fn key(&mut self, m: &Measure, key: winit::keyboard::KeyCode, shift: bool, ctrl: bool) -> bool {
        use winit::keyboard::KeyCode as K;
        if !self.search.focused {
            return key == K::Escape && self.panel.take().is_some();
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

    /// Points this frame's icon blits at the atlas's pack icon slots and writes the icons
    /// into them (as the pack screen does; this screen covers it).
    pub fn bind_icons(&self, draws: &mut [Draw], atlas: &HudAtlas, patches: &mut Vec<Patch>) {
        let mut slots = 0..PACK_ICON_SLOTS;
        for draw in draws {
            let Draw::Blit { texture, .. } = draw else {
                continue;
            };
            let Some(icon) = self.icons.get(texture.as_str()) else {
                continue;
            };
            let Some(slot) = slots.next() else {
                return;
            };
            let sprite = format!("horizon/pack-icon{slot}");
            let Some(rect) = atlas.sprites.get(&sprite) else {
                return;
            };
            patches.push(Patch {
                x: (rect.u0 * atlas.width as f32).round() as u32,
                y: (rect.v0 * atlas.height as f32).round() as u32,
                width: PACK_ICON_SIZE,
                height: PACK_ICON_SIZE,
                rgba: icon.to_vec(),
            });
            *texture = sprite;
        }
    }

    pub fn draw(&mut self, m: &Measure, mouse: (i32, i32)) -> Vec<Draw> {
        let now = crate::hud_overlays::now_ms();
        let mut out = Vec::new();
        self.icons.clear();
        crate::widgets::begin_screen(|| crate::widgets::ScreenInfo::new("modrinth", self.title().plain()));
        let title = self.title();
        d::string_widget(&mut out, m, &title, d::center_left(self.width / 2, m.width(&title)), 6, 0);
        let blink = self.focus_at.elapsed().as_millis() as u64;
        self.search.draw(&mut out, m, blink, None);
        let [sort_b, groups_b] = self.pick_buttons();
        for (r, label, panel) in [
            (sort_b, self.query.sort.label().to_owned(), Panel::Sort),
            (groups_b, self.groups_label(), Panel::Groups),
        ] {
            let hover = d::inside(mouse, r[0], r[1], r[2], r[3]);
            crate::widgets::widget_cursor(hover, true);
            let open = self.panel == Some(panel);
            let mut text = fit(m, &label, r[2] - 6);
            if open {
                text = text.with_color(YELLOW);
            }
            d::button(&mut out, m, &text, r[0], r[1], r[2], r[3], true, hover || open, now);
        }

        let (lx, lw) = self.list_x();
        let bottom = self.bottom();
        let prefix = if self.in_world { "inworld_" } else { "" };
        d::blit(
            &mut out,
            &format!("textures/gui/{prefix}menu_list_background.png"),
            lx,
            TOP,
            ((lx + lw) as f32, (bottom + self.offset() as i32) as f32),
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
        let half = self.width / 2;
        let centered = |out: &mut Vec<Draw>, text: &str, y: i32, color: u32| {
            let t = Text::literal(text).with_color(color);
            d::text(out, t.clone(), d::center_left(half, m.width(&t)), y, d::WHITE, true);
        };
        let gray = d::GRAY;
        let in_list = mouse.1 >= TOP && mouse.1 < bottom;
        let scissor = Draw::Scissor {
            x0: lx.clamp(0, self.width),
            y0: TOP.clamp(0, self.height),
            x1: (lx + lw).clamp(0, self.width),
            y1: bottom.clamp(0, self.height),
        };
        let mut total = None;
        if self.panel.is_some() {
            self.set_scroll(self.panel_scroll);
            out.push(scissor);
            let shift = self.panel_scroll as i32;
            let (headings, _, buttons) = self.panel_layout();
            for (y, heading) in headings {
                let t = Text::literal(heading).with_color(YELLOW);
                d::text(&mut out, t, lx + 6, y - shift + 1, d::WHITE, true);
            }
            for (r, label, on, _) in buttons {
                let y = r[1] - shift;
                if y + r[3] < TOP || y > bottom {
                    continue;
                }
                let hover = in_list && d::inside(mouse, r[0], y, r[2], r[3]);
                crate::widgets::widget_cursor(hover, true);
                let mut text = fit(m, &label, r[2] - 6);
                if on {
                    text = text.with_color(YELLOW);
                }
                d::button(&mut out, m, &text, r[0], y, r[2], r[3], true, hover || on, now);
            }
            out.push(Draw::NoScissor);
        } else {
            match &search {
                Search::Done { query, projects, total: all } if query.kind == self.kind => {
                    total = Some(*all);
                    if projects.is_empty() {
                        let hint = if query.groups.is_empty() && !query.this_version {
                            "Nothing found. Try other words."
                        } else {
                            "Nothing found. Try fewer groups."
                        };
                        centered(&mut out, hint, TOP + 20, gray);
                    }
                    self.set_scroll(self.scroll);
                    out.push(scissor);
                    let text_x = lx + 42;
                    let text_w = lw - 42 - 50 - 12;
                    let mut tip = None;
                    for (i, p) in projects.iter().enumerate() {
                        let y = TOP + 2 + i as i32 * ROW - self.scroll as i32;
                        if y + ROW < TOP || y > bottom {
                            continue;
                        }
                        // The icon (the unknown pack picture until it's here).
                        let icon = p
                            .icon_url
                            .as_deref()
                            .and_then(|u| Some((u, modrinth::icon(&self.state, u)?)));
                        let texture = match icon {
                            Some((url, rgba)) => {
                                let key = format!("{ICON}{url}");
                                self.icons.insert(key.clone(), rgba);
                                key
                            }
                            None => "textures/misc/unknown_pack.png".to_owned(),
                        };
                        d::blit(&mut out, &texture, lx + 4, y + 2, (0.0, 0.0), 32, 32, [32, 32]);
                        // Title, by author.
                        let mut name = Text::literal(p.title.clone());
                        if !p.author.is_empty() {
                            name = name.append(Text::literal(format!(" by {}", p.author)).with_color(gray));
                        }
                        d::string_widget(&mut out, m, &name, text_x, y + 2, text_w);
                        // Downloads, follows, last update, and whether it lists this version.
                        let mut stats = Text::literal(format!("↓{} ", modrinth::short_count(p.downloads)))
                            .append(
                                Text::literal(format!("♥{}", modrinth::short_count(p.follows)))
                                    .with_color(0xFF7777),
                            );
                        let ago = modrinth::ago(&p.updated);
                        if !ago.is_empty() {
                            stats = stats.append(Text::literal(format!(" · {ago}")).with_color(gray));
                        }
                        if p.for_this_version() {
                            stats = stats.append(
                                Text::literal(format!(" · {}", modrinth::GAME_VERSION)).with_color(GREEN),
                            );
                        }
                        d::string_widget(&mut out, m, &stats, text_x, y + 13, text_w);
                        let line = Text::literal(p.description.clone()).with_color(gray);
                        d::string_widget(&mut out, m, &line, text_x, y + 24, text_w);

                        let (label, active) = match jobs.get(&p.id) {
                            Some(Job::Working) => ("...", false),
                            Some(Job::Done(_)) => ("Installed", false),
                            _ if self.installed.1.contains_key(&p.id) => ("Installed", false),
                            Some(Job::Failed(_)) => ("Retry", true),
                            None => ("Get", true),
                        };
                        let b = self.get_button(y);
                        let hover = active && in_list && d::inside(mouse, b[0], b[1], b[2], b[3]);
                        crate::widgets::widget_cursor(hover, active);
                        let label = fit(m, label, b[2] - 4);
                        d::button(&mut out, m, &label, b[0], b[1], b[2], b[3], active, hover, now);
                        if let Some(Job::Failed(e)) = jobs.get(&p.id)
                            && hover
                        {
                            tip = Some(e.clone());
                        } else if in_list && d::inside(mouse, lx, y, b[0] - lx - 2, ROW) {
                            // The whole description and the groups.
                            let mut t = p.description.clone();
                            if !p.groups.is_empty() {
                                let groups: Vec<String> =
                                    p.groups.iter().map(|g| modrinth::group_label(g)).collect();
                                t = format!("{t}\n{}", groups.join(", "));
                            }
                            tip = Some(t);
                        }
                    }
                    if !projects.is_empty() {
                        let end = TOP + 2 + projects.len() as i32 * ROW - self.scroll as i32;
                        let note = format!(
                            "{} packs · page {} of {}",
                            group_digits(*all),
                            query.page + 1,
                            group_digits(query.pages(*all))
                        );
                        centered(&mut out, &note, end + 3, gray);
                    }
                    out.push(Draw::NoScissor);
                    if let Some(t) = tip
                        && !t.is_empty()
                    {
                        d::tooltip(&mut out, m, &Text::literal(t), mouse);
                    }
                }
                Search::Failed { error, .. } => {
                    centered(&mut out, "Modrinth didn't answer", TOP + 14, 0xFFFFFF);
                    centered(&mut out, error, TOP + 28, gray);
                    let r = self.retry_button();
                    let hover = d::inside(mouse, r[0], r[1], r[2], r[3]);
                    crate::widgets::widget_cursor(hover, true);
                    d::button(&mut out, m, &Text::literal("Try Again"), r[0], r[1], r[2], r[3], true, hover, now);
                }
                _ => centered(&mut out, "Searching Modrinth...", TOP + 20, gray),
            }
        }
        d::blit(&mut out, &format!("textures/gui/{prefix}header_separator.png"), lx, TOP - 2, (0.0, 0.0), lw, 2, [32, 2]);
        d::blit(&mut out, &format!("textures/gui/{prefix}footer_separator.png"), lx, bottom, (0.0, 0.0), lw, 2, [32, 2]);
        if self.max_scroll() > 0.0 {
            let h = bottom - TOP;
            let sh = self.scroller_height();
            let sy = TOP + (self.offset() / self.max_scroll() * (h - sh) as f64) as i32;
            d::sprite(&mut out, "widget/scroller_background", self.scroll_bar_x(), TOP, 6, h);
            d::sprite(&mut out, "widget/scroller", self.scroll_bar_x(), sy, 6, sh);
        }
        // Footer: < page > · Done · page size.
        let [prev, next, done_b, size] = self.footer();
        let pages = total.map(|t| self.query.pages(t));
        let page_text = match pages {
            Some(n) => format!("{}/{}", self.query.page + 1, n),
            None => format!("{}/...", self.query.page + 1),
        };
        let can_prev = self.query.page > 0 && pages.is_some();
        let can_next = pages.is_some_and(|n| self.query.page + 1 < n);
        for (r, label, active) in [(prev, "<", can_prev), (next, ">", can_next)] {
            let hover = active && d::inside(mouse, r[0], r[1], r[2], r[3]);
            crate::widgets::widget_cursor(hover, active);
            d::button(&mut out, m, &Text::literal(label), r[0], r[1], r[2], r[3], active, hover, now);
        }
        let page = fit(m, &page_text, next[0] - prev[0] - 24);
        let mid = (prev[0] + 20 + next[0]) / 2;
        d::text(&mut out, page.clone(), d::center_left(mid, m.width(&page)), prev[1] + 6, d::WHITE, true);
        let size_label = fit(m, &format!("{} / page", self.query.per_page), size[2] - 4);
        let hover = d::inside(mouse, size[0], size[1], size[2], size[3]);
        crate::widgets::widget_cursor(hover, true);
        d::button(&mut out, m, &size_label, size[0], size[1], size[2], size[3], true, hover, now);
        let hover = d::inside(mouse, done_b[0], done_b[1], done_b[2], done_b[3]);
        crate::widgets::widget_cursor(hover, true);
        let done_label = if self.panel.is_some() {
            fit(m, "Show Packs", done_b[2] - 4)
        } else {
            Text::translate("gui.done", &[])
        };
        d::button(&mut out, m, &done_label, done_b[0], done_b[1], done_b[2], done_b[3], true, hover, now);
        out
    }
}

/// 12345 → "12,345".
fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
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
            assert!(s.bottom() + 2 <= s.footer()[0][1]);
            let b = s.get_button(TOP);
            assert!(b[0] > x + 42 && b[0] + b[2] <= x + lw);
            // Search, Sort, Groups side by side in the list's width.
            let [sort, groups] = s.pick_buttons();
            assert!(s.search.x + s.search.width < sort[0] && sort[0] + sort[2] < groups[0]);
            assert!(groups[0] + groups[2] <= x + lw);
            // The footer's buttons don't overlap.
            let f = s.footer();
            for i in 0..3 {
                assert!(f[i][0] + f[i][2] <= f[i + 1][0], "{w}x{h} footer {i}: {f:?}");
            }
            assert!(f[3][0] + f[3][2] <= x + lw);
        }
    }

    #[test]
    fn groups_toggle_and_pages_reset() {
        let mut s = ModrinthScreen::new(PackKind::Shader, std::env::temp_dir(), 427, 240, false);
        s.query.page = 3;
        s.panel = Some(Panel::Groups);
        s.pick(Pick::Group("pbr"));
        assert_eq!(s.query.groups, vec!["pbr".to_owned()]);
        assert_eq!(s.query.page, 0);
        assert_eq!(s.groups_label(), "PBR");
        s.pick(Pick::ThisVersion);
        assert_eq!(s.groups_label(), "2 groups");
        s.pick(Pick::Group("pbr"));
        s.pick(Pick::AnyGroup);
        assert!(s.query.groups.is_empty() && !s.query.this_version);
        s.panel = Some(Panel::Sort);
        s.pick(Pick::Sort(Sort::Newest));
        assert_eq!(s.query.sort, Sort::Newest);
        assert_eq!(s.panel, None);
        // Every chooser button sits in the list's width.
        for panel in [Panel::Sort, Panel::Groups] {
            s.panel = Some(panel);
            let (x, w) = s.list_x();
            for (r, ..) in s.panel_layout().2 {
                assert!(r[0] >= x && r[0] + r[2] <= x + w);
            }
        }
    }

    #[test]
    fn digits_group() {
        assert_eq!(group_digits(39236), "39,236");
        assert_eq!(group_digits(100), "100");
        assert_eq!(group_digits(1_000_000), "1,000,000");
    }
}
