//! Video Settings laid out as Sodium's options screen (`VideoSettingsScreen`): the pages down
//! the left (General, Quality, Performance, Advanced, then Shader Packs where Iris adds its
//! page), each option one flat row with its control on the right (a tick box, the value, or a
//! slider), and the description of the option under the pointer in a box beside the list.
//! Vanilla's and Horizon's video options share the pages; the shader packs are picked on the
//! last one. Changes apply at once, as everywhere else in Horizon's options.
use super::*;
use crate::hud::rgba;
use crate::widgets::Kind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Quality,
    Performance,
    Advanced,
    Shaders,
    /// iPhone and iPad: the settings that cost the device the most, its presets, and what the
    /// game does on its own (`crate::phone`).
    Phone,
}
impl Tab {
    /// The settings pages, in the list's order (Shader Packs has its own heading).
    pub const SETTINGS: [Tab; 4] = [Tab::General, Tab::Quality, Tab::Performance, Tab::Advanced];
    /// The pages this device lists: the iPhone page first on iPhone and iPad.
    pub fn pages() -> &'static [Tab] {
        if cfg!(target_os = "ios") {
            &[Tab::Phone, Tab::General, Tab::Quality, Tab::Performance, Tab::Advanced]
        } else {
            &Self::SETTINGS
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Tab::Phone => {
                if cfg!(target_os = "ios") {
                    "iPhone"
                } else {
                    "Phone"
                }
            }
            Tab::General => "General",
            Tab::Quality => "Quality",
            Tab::Performance => "Performance",
            Tab::Advanced => "Advanced",
            Tab::Shaders => "Shader Packs",
        }
    }
}

/// One line of a page.
pub(super) enum VRow {
    /// Space between groups of options.
    Gap,
    Setting(Item),
    /// A button row: what it does, its label, and its tick box when it has one.
    Button(Action, Text, Option<bool>),
    /// Grey text.
    Note(String),
    /// A group's name over its options (the iPhone page).
    Heading(&'static str),
}

const MARGIN: f32 = 6.0;
const ROW: f32 = 20.0;
const GAP: f32 = 4.0;
/// A heading of the page list: a name and a grey line under it.
const HEADER: f32 = 26.0;
const SLIDER: f32 = 90.0;
/// Text inset from a row's edges.
const PAD: f32 = 6.0;

// Sodium's colours (`Colors`).
fn theme() -> u32 {
    rgba(0x94, 0xE4, 0xD3, 255)
}
fn foreground(live: bool) -> u32 {
    if live {
        u32::MAX
    } else {
        rgba(0xAA, 0xAA, 0xAA, 255)
    }
}
fn row_background(hover: bool) -> u32 {
    rgba(0, 0, 0, if hover { 0xE0 } else { 0x90 })
}

/// Where the parts of the screen go on a screen `w` by `h` GUI pixels.
pub(super) struct Geom {
    pub page_x: f32,
    pub page_w: f32,
    pub list_x: f32,
    pub list_w: f32,
    pub top: f32,
    pub bottom: f32,
    pub bar_x: f32,
    /// The description box's left edge and width; too narrow means it follows the pointer.
    pub tip_x: f32,
    pub tip_w: f32,
}
pub(super) fn geom(w: f32, h: f32) -> Geom {
    let page_w = (w * 0.24).floor().clamp(84.0, 125.0);
    let list_x = MARGIN + page_w + MARGIN;
    // The rest, less the scroll bar: the list, and the description beside it when it fits.
    let room = (w - list_x - MARGIN - 12.0).max(120.0);
    let list_w = if room >= 330.0 {
        (room - 120.0).clamp(210.0, 280.0)
    } else {
        room.min(280.0)
    }
    .floor();
    let bar_x = list_x + list_w + 3.0;
    let tip_x = bar_x + 6.0 + 5.0;
    let (top, bottom) = bounds(h);
    Geom {
        page_x: MARGIN,
        page_w,
        list_x,
        list_w,
        top,
        bottom,
        bar_x,
        tip_x,
        tip_w: (w - tip_x - MARGIN).min(200.0),
    }
}
pub(super) fn bounds(h: f32) -> (f32, f32) {
    (MARGIN, h - MARGIN)
}
/// A row's slider (`x`, `w`: the row), as `ui::slider_value` reads a control: 4 px either side.
pub(super) fn track(x: f32, w: f32) -> (f32, f32) {
    (x + w - PAD - SLIDER - 4.0, SLIDER + 8.0)
}

/// The rows of a page.
pub(super) fn rows(tab: Tab, s: &Settings) -> Vec<VRow> {
    let v = |o: Opt| VRow::Setting(Item::Vanilla(o));
    let h = |o: H| VRow::Setting(Item::Horizon(o));
    // A phone or tablet is always full screen, with Metal its only graphics API.
    let mobile = cfg!(any(target_os = "ios", target_os = "android"));
    let apple = cfg!(target_vendor = "apple");
    match tab {
        Tab::General => {
            let mut rows = vec![
                v(Opt::RenderDistance),
                h(H::LodDistance),
                v(Opt::SimulationDistance),
                VRow::Gap,
                v(Opt::Gamma),
                v(Opt::Fov),
                v(Opt::GuiScale),
            ];
            if mobile {
                // The touch controls' crosshair (also on Controls › Touch Controls).
                rows.push(v(Opt::TouchCrosshair));
            }
            if !mobile {
                rows.extend([
                    v(Opt::Fullscreen),
                    v(Opt::ExclusiveFullscreen),
                    v(Opt::ExclusiveMode),
                ]);
            }
            rows.extend([
                v(Opt::Vsync),
                v(Opt::MaxFps),
                v(Opt::InactivityFps),
                VRow::Gap,
                v(Opt::ViewBobbing),
                v(Opt::AttackIndicator),
                v(Opt::Autosave),
            ]);
            rows
        }
        Tab::Quality => {
            let mut rows = vec![
                h(H::Preset),
                VRow::Gap,
                v(Opt::Clouds),
                v(Opt::CloudRange),
                h(H::Sky),
                h(H::Fog),
                h(H::Weather),
                v(Opt::WeatherRadius),
                v(Opt::CutoutLeaves),
                v(Opt::Particles),
                v(Opt::SmoothLighting),
                v(Opt::BiomeBlend),
                v(Opt::EntityDistance),
                v(Opt::EntityShadows),
                v(Opt::Vignette),
                VRow::Gap,
                v(Opt::Mipmaps),
                v(Opt::TextureFiltering),
                v(Opt::MaxAnisotropy),
                h(H::AnimatedTextures),
                h(H::DitherCutoutMips),
                VRow::Gap,
                h(H::Antialiasing),
            ];
            if s.horizon.taa {
                rows.push(h(H::Upscaling));
            }
            rows.extend([
                h(H::ResolutionScale),
                v(Opt::MenuBlur),
                v(Opt::ChunkFade),
                v(Opt::ImprovedTransparency),
            ]);
            rows
        }
        Tab::Performance => vec![
            h(H::Workers),
            v(Opt::ChunkBuilder),
            h(H::ChunkUpdates),
            h(H::UploadBudget),
            VRow::Gap,
            h(H::CaveCulling),
            h(H::EntityCulling),
            h(H::FarDetail),
            VRow::Gap,
            h(H::BatteryMode),
            h(H::ShadowCache),
            h(H::ShaderShadowQuality),
            h(H::ShaderShadowDistance),
        ],
        Tab::Advanced => {
            let mut rows = Vec::new();
            if !apple {
                rows.push(h(H::GraphicsApi));
            }
            rows.extend([
                h(H::PresentMode),
                h(H::Pacing),
                h(H::Overlay),
                h(H::ScreenshotQuality),
                h(H::HdrSettings),
                VRow::Gap,
                VRow::Button(
                    Action::OpenClassic,
                    Text::literal(lang::get("Vanilla Video Settings...")),
                    None,
                ),
            ]);
            rows
        }
        Tab::Phone => {
            // Grouped by what they're for; each group under its name.
            let mut rows = vec![
                VRow::Heading("Performance"),
                h(H::PhonePreset),
                v(Opt::MaxFps),
                v(Opt::RenderDistance),
                v(Opt::SimulationDistance),
                h(H::ResolutionScale),
                h(H::PhoneMetalFx),
                h(H::PhoneDynamicResolution),
                VRow::Heading("Battery and Heat"),
                h(H::PhoneHeatProtection),
                h(H::PhoneLowPower),
                h(H::PhoneChargingBoost),
                h(H::PhoneCalmMenus),
                h(H::PhoneIdleSaver),
                h(H::PhoneMemoryGuard),
                h(H::PhoneIndicator),
                VRow::Heading("Screen"),
                h(H::PhoneMarginX),
                h(H::PhoneMarginY),
                h(H::PhonePortrait),
                h(H::PhonePauseInfo),
                h(H::PhoneTvScreen),
                VRow::Heading("iPhone Features"),
                h(H::PhoneVolumeButtons),
                h(H::PhonePhotos),
                h(H::PhoneFollowIos),
                h(H::PhoneCamera),
                VRow::Heading("For Bug Reports"),
                h(H::PhoneMetalHud),
                h(H::PhoneDiagnostics),
                h(H::PhoneLogViewer),
            ];
            let status = crate::phone::status();
            if !status.is_empty() {
                rows.push(VRow::Gap);
                rows.push(VRow::Note(status));
            }
            rows
        }
        Tab::Shaders => {
            let mut rows = Vec::new();
            let picked = s
                .shader_packs
                .iter()
                .position(|p| p.file == s.horizon.shader_pack);
            if let Some(pack) = picked.map(|i| &s.shader_packs[i])
                && (pack.kind == crate::shader_pack_list::Kind::Classic || !pack.options.is_empty())
            {
                rows.push(VRow::Button(
                    Action::ShaderPackSettings,
                    Text::literal(lang::get("Shader Pack Settings...")),
                    None,
                ));
                rows.push(VRow::Gap);
            }
            for (i, pack) in s.shader_packs.iter().enumerate() {
                let mut label = pack.title.clone();
                if pack.kind == crate::shader_pack_list::Kind::Horizon {
                    label.push_str(&lang::get("horizon.shader_packs.kind_horizon"));
                }
                rows.push(VRow::Button(
                    Action::PickShaderPack(i),
                    Text::literal(label),
                    Some(picked == Some(i)),
                ));
            }
            if s.shader_packs.is_empty() {
                rows.push(VRow::Note(lang::get(
                    "No shader packs yet: put their .zip files in the shaderpacks folder.",
                )));
            }
            rows.push(VRow::Gap);
            if mobile {
                rows.push(VRow::Note(lang::get(
                    "Add packs with the Files app: On My iPhone > Horizon > shaderpacks.",
                )));
            } else {
                rows.push(VRow::Button(
                    Action::OpenShaderFolder,
                    Text::literal(lang::get("Open Shader Pack Folder")),
                    None,
                ));
            }
            rows
        }
    }
}

fn height(row: &VRow) -> f32 {
    match row {
        VRow::Gap => GAP,
        _ => ROW,
    }
}
/// The list's height.
pub(super) fn content(rows: &[VRow]) -> f32 {
    rows.iter().map(height).sum::<f32>() + 2.0
}

/// An option's description and cost: the graphics screens' where they have one, else vanilla's
/// tooltip.
fn describe(item: Item, s: &Settings) -> (Cost, String) {
    if let Item::Horizon(h) = item
        && let Some((cost, text)) = phone_description(h)
    {
        return (cost, lang::get(text));
    }
    for level in [Level::Advanced, Level::Simple, Level::Hdr] {
        for row in super::rows(level) {
            if let Row::Setting(setting) = row
                && setting.item == item
            {
                return (setting.cost, lang::get(description(item, s, setting.text)));
            }
        }
    }
    if let Item::Vanilla(opt) = item {
        let key = opt.tooltip_key(s);
        if lang::has(&key) {
            return (Cost::None, lang::get(&key));
        }
        // The options the graphics screens leave to vanilla's Video Settings.
        let own = match opt {
            Opt::ExclusiveFullscreen => {
                Some((Cost::None, "Full screen in its own video mode instead of borderless."))
            }
            Opt::ExclusiveMode => Some((
                Cost::None,
                "The resolution and refresh rate exclusive full screen uses.",
            )),
            Opt::TextureFiltering => Some((
                Cost::Low,
                "How block textures are sampled: sharp pixels, or smoothed at an angle.",
            )),
            Opt::MaxAnisotropy => Some((
                Cost::Medium,
                "Keeps textures sharp at steep angles when filtering is anisotropic.",
            )),
            Opt::MenuBlur => Some((Cost::Low, "Blurs the world behind menus.")),
            Opt::TouchCrosshair => Some((
                Cost::None,
                "Aim with a crosshair instead of your finger: on servers, always, or as the control scheme says.",
            )),
            _ => None,
        };
        if let Some((cost, text)) = own {
            return (cost, lang::get(text));
        }
    }
    (Cost::None, String::new())
}

/// The iPhone page's own settings' descriptions.
fn phone_description(h: H) -> Option<(Cost, &'static str)> {
    Some(match h {
        H::PhonePreset => (
            Cost::None,
            "Battery Saver 30 FPS, Balanced 60, Smooth 120 at lower detail, Max everything. Sets the options below.",
        ),
        H::PhoneCalmMenus => (
            Cost::Saves,
            "Menus and the paused game at 60 FPS at most: the screen slows down with them.",
        ),
        H::PhoneMetalFx => (
            Cost::Saves,
            "Apple's MetalFX sharpens the world back up to the screen while Resolution Scale is under 100%.",
        ),
        H::PhoneDynamicResolution => (
            Cost::Saves,
            "Lowers the resolution (to 60%) while frames are late, raises it when there's room.",
        ),
        H::PhoneHeatProtection => (
            Cost::Saves,
            "When the phone gets hot: 60 FPS and 85% resolution; very hot: 30 FPS and 70%. Steps back after 30 s cooler.",
        ),
        H::PhoneLowPower => (
            Cost::Saves,
            "While Low Power Mode is on: 30 FPS and 85% resolution.",
        ),
        H::PhoneMemoryGuard => (
            Cost::None,
            "Lowers Render Distance by 2 when the game comes close to iOS's memory limit, before iOS closes it.",
        ),
        H::PhoneIndicator => (
            Cost::None,
            "A dot in the corner while playing: orange hot, red very hot, yellow Low Power Mode.",
        ),
        H::PhoneIdleSaver => (
            Cost::None,
            "After a minute without touching the screen in a world, the game drops to 10 frames a second and dims until you touch it again. Saves battery while you're away.",
        ),
        H::PhonePhotos => (
            Cost::None,
            "Screenshots also go into Photos (the camera roll), not only Files › Horizon › screenshots. iOS asks once for permission.",
        ),
        H::PhonePauseInfo => (
            Cost::None,
            "The battery level and the time in the pause menu's corner (the status bar stays hidden while you play).",
        ),
        H::PhoneVolumeButtons => (
            Cost::None,
            "What the volume buttons do in a world (in menus they always change the volume). Off: the volume. Screenshot: either one. Hotbar: previous / next slot. Use / Attack: up places or uses, down hits or mines. Jump / Sneak: up jumps, down turns sneaking on and off. Swap Hands / Drop. Perspective: either one. Chat / Inventory.",
        ),
        H::PhoneChargingBoost => (
            Cost::High,
            "While the phone is plugged in, the game switches to the Max preset (120 FPS, 8 chunks, full resolution). Your own settings come back when you unplug it.",
        ),
        H::PhoneFollowIos => (
            Cost::None,
            "Follows iOS: the game starts in your iPhone's language the first time, and Reduce Motion (Settings › Accessibility › Motion) turns the menu animations off.",
        ),
        H::PhoneLogViewer => (
            Cost::None,
            "The newest lines of the game's log over the game, small, in the bottom left corner. Turn it on while you reproduce a bug, then use Send log in the launcher's About tab.",
        ),
        H::PhonePortrait => (
            Cost::None,
            "The game also turns when you hold the phone upright: a tall view with the controls laid out for it. Off keeps it sideways (landscape).",
        ),
        H::PhoneCamera => (
            Cost::None,
            "Experimental: the back camera's picture shows where the sky would be, so the world floats in your room. Costs battery; iOS asks once for the camera.",
        ),
        H::PhoneTvScreen => (
            Cost::None,
            "With a TV or monitor connected (AirPlay or a cable) the game fills it and the iPhone shows chat and your position instead. Play with a controller. Off: the iPhone is mirrored.",
        ),
        H::PhoneMarginX => (
            Cost::None,
            "Moves the HUD, menus and touch buttons in from the left and right edges, so nothing hides under the rounded corners or a case. Backgrounds still fill the screen. Adds to the notch's space only where that is smaller.",
        ),
        H::PhoneMarginY => (
            Cost::None,
            "Moves the HUD, menus and touch buttons in from the top and bottom edges. Backgrounds still fill the screen. Adds to the home bar's space only where that is smaller.",
        ),
        H::PhoneMetalHud => (
            Cost::None,
            "Apple's Metal Performance HUD: frame rate, GPU time and memory in a corner.",
        ),
        H::PhoneDiagnostics => (
            Cost::None,
            "Saves iOS's daily performance reports and crash and hang diagnostics to Files > Horizon > diagnostics.",
        ),
        _ => return None,
    })
}

/// "Caption: Value" as its caption and value.
fn split_label(label: &str) -> (String, String) {
    match label.split_once(": ") {
        Some((caption, value)) => (caption.to_owned(), value.to_owned()),
        None => (label.to_owned(), String::new()),
    }
}

fn tick_box(batch: &mut HudBatch, atlas: &HudAtlas, x: f32, y: f32, on: bool, live: bool) {
    let c = if live { theme() } else { foreground(false) };
    batch.fill(atlas, x, y, 10.0, 1.0, c);
    batch.fill(atlas, x, y + 9.0, 10.0, 1.0, c);
    batch.fill(atlas, x, y, 1.0, 10.0, c);
    batch.fill(atlas, x + 9.0, y, 1.0, 10.0, c);
    if on {
        batch.fill(atlas, x + 2.0, y + 2.0, 6.0, 6.0, c);
    }
}

/// A heading of the page list: `name` in the theme's colour, `under` in grey below it.
fn heading(batch: &mut HudBatch, atlas: &HudAtlas, x: f32, y: f32, w: f32, name: &str, under: &str) {
    batch.text_styled(atlas, &Text::literal(name), x + 8.0, y + 5.0, theme(), true);
    let mut under = under.to_owned();
    while !under.is_empty() && atlas.font.width(&under) > w - 12.0 {
        under.pop();
    }
    batch.text_styled(
        atlas,
        &Text::literal(under),
        x + 8.0,
        y + 15.0,
        foreground(false),
        true,
    );
}

impl GraphicsUi {
    /// The widgets (page list, Done, the page's rows), each row with its top, and the list's
    /// height.
    pub(super) fn video_layout(
        &mut self,
        s: &Settings,
        w: f32,
        h: f32,
    ) -> (Vec<Widget>, Vec<(f32, VRow)>, f32) {
        if self.tab == Tab::Shaders {
            let (widgets, content) = self.iris_layout(s, w, h);
            return (widgets, Vec::new(), content);
        }
        let g = geom(w, h);
        let rows = rows(self.tab, s);
        let content = content(&rows);
        self.scroll.clamp(g.top, g.bottom, content);
        let mut widgets = Vec::new();
        let page = |y: f32, target: Target| Widget {
            x: g.page_x,
            y,
            w: g.page_w,
            target,
            list: false,
        };
        let mut y = g.top + HEADER;
        for &tab in Tab::pages() {
            widgets.push(page(y, Target::Button(Action::Tab(tab))));
            y += ROW;
        }
        y += MARGIN + HEADER;
        widgets.push(page(y, Target::Button(Action::Tab(Tab::Shaders))));
        widgets.push(page(g.bottom - ROW, Target::Button(Action::Done)));
        let mut y = g.top + 1.0 - self.scroll.amount;
        let mut placed = Vec::with_capacity(rows.len());
        for row in rows {
            let target = match &row {
                VRow::Setting(item) => Some(Target::Item(*item)),
                VRow::Button(action, ..) => Some(Target::Button(*action)),
                _ => None,
            };
            if let Some(target) = target {
                widgets.push(Widget {
                    x: g.list_x,
                    y,
                    w: g.list_w,
                    target,
                    list: true,
                });
            }
            let next = y + height(&row);
            placed.push((y, row));
            y = next;
        }
        (widgets, placed, content)
    }

    pub(super) fn draw_video(
        &mut self,
        s: &Settings,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        cursor: (f32, f32),
        in_world: bool,
    ) {
        let (w, h) = (batch.width, batch.height);
        if self.tab == Tab::Shaders {
            self.draw_iris(s, batch, atlas, cursor, in_world);
            return;
        }
        let g = geom(w, h);
        let (widgets, placed, content) = self.video_layout(s, w, h);
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);

        // The page list: Horizon's pages, then the shader packs as Iris adds them.
        batch.fill(
            atlas,
            g.page_x,
            g.top,
            g.page_w,
            g.bottom - g.top,
            rgba(0, 0, 0, 0x60),
        );
        heading(
            batch,
            atlas,
            g.page_x,
            g.top,
            g.page_w,
            "Horizon",
            &lang::get("Video Settings"),
        );
        let pack = if s.horizon.shader_pack.is_empty() {
            lang::get("Off")
        } else {
            s.shader_packs
                .iter()
                .find(|p| p.file == s.horizon.shader_pack)
                .map_or_else(|| s.horizon.shader_pack.clone(), |p| p.title.clone())
        };
        heading(
            batch,
            atlas,
            g.page_x,
            g.top + HEADER + Tab::pages().len() as f32 * ROW + MARGIN,
            g.page_w,
            &lang::get("Shaders"),
            &pack,
        );
        for wd in widgets.iter().filter(|wd| !wd.list) {
            let rect = [wd.x, wd.y, wd.w, ROW];
            let hover =
                ui::hovered(cursor, wd.x, wd.y, wd.w, ROW) || self.focus == Some(wd.target);
            crate::widgets::widget_cursor(hover, true);
            match wd.target {
                Target::Button(Action::Tab(tab)) => {
                    let picked = self.tab == tab;
                    if hover || picked {
                        batch.fill(
                            atlas,
                            wd.x,
                            wd.y,
                            wd.w,
                            ROW,
                            if hover {
                                rgba(0, 0, 0, 0xE0)
                            } else {
                                rgba(255, 255, 255, 0x12)
                            },
                        );
                    }
                    if picked {
                        batch.fill(atlas, wd.x, wd.y, 3.0, ROW, theme());
                    }
                    let name = lang::get(tab.name());
                    let color = if picked { theme() } else { u32::MAX };
                    batch.text_styled(atlas, &Text::literal(&name), wd.x + 10.0, wd.y + 6.0, color, true);
                    crate::widgets::record_as(&name, rect, true, Kind::Tab(picked));
                    crate::widgets::target_as(rect, Kind::Tab(picked));
                }
                _ => {
                    // Done.
                    batch.fill(atlas, wd.x, wd.y, wd.w, ROW, row_background(hover));
                    let label = Text::literal(lang::get("gui.done"));
                    ui::centered_text(batch, atlas, &label, wd.x, wd.y + 6.0, wd.w, u32::MAX);
                    crate::widgets::record(&label.plain(), rect, true);
                    crate::widgets::target(rect);
                }
            }
        }

        // The page's rows, cut to the list.
        let in_list = cursor.0 >= g.list_x
            && cursor.0 < g.list_x + g.list_w
            && cursor.1 >= g.top
            && cursor.1 < g.bottom;
        let start = batch.vertices.len();
        let mark = crate::widgets::targets_mark();
        let mut described: Option<(Item, f32)> = None;
        for (y, row) in &placed {
            let y = *y;
            if y + ROW <= g.top || y >= g.bottom {
                continue;
            }
            let (x, rw) = (g.list_x, g.list_w);
            let rect = [x, y, rw, ROW];
            let row_hover = in_list && ui::hovered(cursor, x, y, rw, ROW);
            match row {
                VRow::Gap => {}
                VRow::Heading(name) => {
                    let name = lang::get(name);
                    batch.text_styled(atlas, &Text::literal(name), x + 2.0, y + 8.0, theme(), true);
                    batch.fill(atlas, x, y + ROW - 2.0, rw, 1.0, rgba(0x94, 0xE4, 0xD3, 0x70));
                }
                VRow::Note(text) => {
                    let lines = atlas.font.split(&Text::literal(text), rw - 2.0 * PAD);
                    let top = if lines.len() > 1 { y + 1.0 } else { y + 6.0 };
                    for (i, line) in lines.iter().take(2).enumerate() {
                        batch.text_styled(
                            atlas,
                            line,
                            x + PAD,
                            top + i as f32 * 10.0,
                            foreground(false),
                            true,
                        );
                    }
                }
                VRow::Button(action, label, tick) => {
                    let hover = row_hover || self.focus == Some(Target::Button(*action));
                    crate::widgets::widget_cursor(hover, true);
                    batch.fill(atlas, x, y, rw, ROW, row_background(hover));
                    batch.text_styled(atlas, label, x + PAD, y + 6.0, u32::MAX, true);
                    match tick {
                        Some(on) => tick_box(batch, atlas, x + rw - PAD - 10.0, y + 5.0, *on, true),
                        None => {
                            let more = Text::literal(">");
                            let mw = atlas.font.width_text(&more);
                            batch.text_styled(atlas, &more, x + rw - PAD - mw, y + 6.0, theme(), true);
                        }
                    }
                    crate::widgets::record(&label.plain(), rect, true);
                    crate::widgets::target(rect);
                }
                VRow::Setting(item) => {
                    let item = *item;
                    let focused = self.focus == Some(Target::Item(item));
                    let dragging = self.dragging == Some(item);
                    let hover = row_hover || focused || dragging;
                    let blocked = item.blocked(s);
                    let live = blocked.is_none();
                    crate::widgets::widget_cursor(row_hover, live);
                    batch.fill(atlas, x, y, rw, ROW, row_background(hover));
                    let label = item.label(s);
                    let (caption, value) = split_label(&label.plain());
                    batch.text_styled(
                        atlas,
                        &Text::literal(caption),
                        x + PAD,
                        y + 6.0,
                        foreground(live),
                        true,
                    );
                    if let Some(on) = item.switch(s) {
                        tick_box(batch, atlas, x + rw - PAD - 10.0, y + 5.0, on, live);
                        crate::widgets::record(&label.plain(), rect, live);
                        if live {
                            crate::widgets::target(rect);
                        }
                    } else if let Some(at) = item.slider(s) {
                        let (tx, tw) = track(x, rw);
                        let (bx, bw) = (tx + 4.0, tw - 8.0);
                        let at = at.clamp(0.0, 1.0);
                        let fill = if live { theme() } else { foreground(false) };
                        batch.fill(atlas, bx, y + 9.0, bw, 2.0, rgba(255, 255, 255, 0x40));
                        batch.fill(atlas, bx, y + 9.0, (bw * at).floor(), 2.0, fill);
                        let thumb = if live && (hover || self.can_change_value && focused) {
                            u32::MAX
                        } else {
                            fill
                        };
                        batch.fill(atlas, bx + (bw * at).floor() - 2.0, y + 5.0, 4.0, 10.0, thumb);
                        let value = Text::literal(value);
                        let vw = atlas.font.width_text(&value);
                        batch.text_styled(atlas, &value, bx - 6.0 - vw, y + 6.0, foreground(live), true);
                        let kind = Kind::Slider {
                            value: at,
                            track: [bx, bw],
                        };
                        let control = [tx, y, tw, ROW];
                        crate::widgets::record_as(&label.plain(), control, live, kind);
                        if live {
                            crate::widgets::target_as(control, kind);
                        }
                    } else {
                        let value = Text::literal(value);
                        let vw = atlas.font.width_text(&value);
                        let color = if live { theme() } else { foreground(false) };
                        batch.text_styled(atlas, &value, x + rw - PAD - vw, y + 6.0, color, true);
                        crate::widgets::record(&label.plain(), rect, live);
                        if live {
                            crate::widgets::target(rect);
                        }
                    }
                    if row_hover || (focused && described.is_none()) || dragging {
                        described = Some((item, y));
                    }
                }
            }
        }
        batch.clip_since(start, g.list_x, g.top, g.list_x + g.list_w, g.bottom);
        crate::widgets::clip_targets(mark, g.top, g.bottom);
        ui::scrollbar(batch, atlas, g.bar_x, g.top, g.bottom, content, self.scroll.amount);

        // The description of the option under the pointer (or focused), beside the list.
        let Some((item, y)) = described else {
            return;
        };
        let (cost, text) = describe(item, s);
        let wide = g.tip_w >= 100.0;
        let width = if wide { g.tip_w - 8.0 } else { 170.0 };
        let mut lines: Vec<(Text, u32)> = Vec::new();
        if let Some(why) = item.blocked(s) {
            for line in atlas.font.split(&Text::literal(lang::get(why)), width) {
                lines.push((line, rgba(255, 170, 85, 255)));
            }
        }
        for line in atlas.font.split(&Text::literal(text), width) {
            lines.push((line, rgba(220, 220, 220, 255)));
        }
        if cost != Cost::None {
            let impact = match cost {
                Cost::Low => "Low",
                Cost::Medium => "Medium",
                Cost::High => "High",
                Cost::Saves => "Faster",
                Cost::None => "",
            };
            let line = lang::get("Performance Impact: ") + &lang::get(impact);
            lines.push((Text::literal(line), STYLE.cost_colors[cost as usize]));
        }
        if lines.is_empty() {
            return;
        }
        if !wide {
            let plain: Vec<Text> = lines.into_iter().map(|(t, _)| t).collect();
            ui::tooltip(batch, atlas, &plain, cursor);
            return;
        }
        let box_h = lines.len() as f32 * 10.0 + 6.0;
        let by = y.min(g.bottom - box_h).max(g.top);
        batch.fill(atlas, g.tip_x, by, g.tip_w, box_h, rgba(0, 0, 0, 0xE0));
        batch.fill(atlas, g.tip_x, by, 1.0, box_h, theme());
        for (i, (line, color)) in lines.iter().enumerate() {
            batch.text_styled(atlas, line, g.tip_x + 5.0, by + 4.0 + i as f32 * 10.0, *color, true);
        }
    }
}

// ---- the Shader Packs page, as Iris lays it out (`ShaderPackScreen`) ----

/// The page's picks, applied by Apply or Done (Iris's `TopButtonRowEntry.shadersEnabled` and
/// the list's selected entry).
#[derive(Clone, Debug, PartialEq)]
pub struct IrisPick {
    pub enabled: bool,
    /// The pack picked in the list (its file).
    pub selected: Option<String>,
}

impl IrisPick {
    fn applied(s: &Settings) -> Self {
        Self {
            enabled: !s.horizon.shader_pack.is_empty(),
            selected: (!s.horizon.shader_pack.is_empty()).then(|| s.horizon.shader_pack.clone()),
        }
    }
    /// The pack Apply uses: the picked one while shaders are enabled.
    fn target(&self, s: &Settings) -> Option<usize> {
        if !self.enabled {
            return None;
        }
        let file = self.selected.as_ref()?;
        s.shader_packs.iter().position(|p| &p.file == file)
    }
}

/// An Iris list row's height, and the list's width.
const IRIS_ROW: f32 = 20.0;
const IRIS_LIST_W: f32 = 300.0;

pub(super) struct IrisGeom {
    pub list_x: f32,
    pub list_w: f32,
    pub bar_x: f32,
}
pub(super) fn iris_geom(w: f32) -> IrisGeom {
    let list_w = IRIS_LIST_W.min(w - 24.0).max(120.0);
    let list_x = ((w - list_w) / 2.0).floor();
    IrisGeom {
        list_x,
        list_w,
        bar_x: (list_x + list_w + 6.0).min(w - 8.0),
    }
}
/// The list between the title and the two button rows (Iris: 32 to the height less 58).
pub(super) fn iris_bounds(h: f32) -> (f32, f32) {
    (32.0, (h - 58.0).max(52.0))
}
/// The list's rows: Shaders: Enabled, the packs, then the note on adding packs.
pub(super) fn iris_content(s: &Settings) -> f32 {
    (s.shader_packs.len() as f32 + 2.0) * IRIS_ROW + 8.0
}
/// The two button rows under the list: Open Shader Pack Folder…, Get Shaders… (Horizon's
/// Modrinth finder) and Shader Pack Settings…, then Cancel, Apply and Done (Iris's 152 and 100
/// wide buttons, narrower on a small screen).
fn iris_buttons(w: f32, h: f32) -> [([f32; 3], Action); 6] {
    let wide = (152.0f32).min((w - 16.0) / 3.0 - 3.0);
    let third = (100.0f32).min((w - 16.0) / 3.0 - 3.0);
    let cx = (w / 2.0).floor();
    let (upper, lower) = (h - 51.0, h - 27.0);
    [
        ([cx - wide / 2.0 - 4.0 - wide, upper, wide], Action::OpenShaderFolder),
        ([cx - wide / 2.0, upper, wide], Action::GetShaders),
        ([cx + wide / 2.0 + 4.0, upper, wide], Action::ShaderPackSettings),
        ([cx - third / 2.0 - 4.0 - third, lower, third], Action::IrisCancel),
        ([cx - third / 2.0, lower, third], Action::IrisApply),
        ([cx + third / 2.0 + 4.0, lower, third], Action::IrisDone),
    ]
}

impl GraphicsUi {
    fn iris_state(&mut self, s: &Settings) -> &IrisPick {
        self.iris.get_or_insert_with(|| IrisPick::applied(s))
    }

    /// What a press on the page does: the list's picks change the page; Apply, Done and Cancel
    /// become what the options screen acts on.
    pub(super) fn iris_action(&mut self, s: &Settings, action: Action) -> Vec<Action> {
        let back = self.before_shaders;
        match action {
            Action::IrisToggle => {
                if !s.shader_packs.is_empty() {
                    let pick = self.iris.get_or_insert_with(|| IrisPick::applied(s));
                    pick.enabled = !pick.enabled;
                }
                vec![Action::ButtonClick]
            }
            Action::IrisPick(i) => {
                let pick = self.iris.get_or_insert_with(|| IrisPick::applied(s));
                // Iris: picking a pack while shaders are off turns them on (on Apply).
                pick.enabled = true;
                pick.selected = s.shader_packs.get(i).map(|p| p.file.clone());
                vec![Action::ButtonClick]
            }
            Action::IrisApply => {
                let target = self.iris_state(s).target(s);
                vec![Action::ButtonClick, Action::SetShaderPack(target)]
            }
            Action::IrisDone => {
                let target = self.iris_state(s).target(s);
                vec![Action::ButtonClick, Action::SetShaderPack(target), Action::Tab(back)]
            }
            Action::IrisCancel => vec![Action::ButtonClick, Action::Tab(back)],
            Action::ShaderPackSettings if !iris_settings_active(s) => Vec::new(),
            other => vec![Action::ButtonClick, other],
        }
    }

    /// The page's widgets: the list's rows, then the five buttons.
    pub(super) fn iris_layout(&mut self, s: &Settings, w: f32, h: f32) -> (Vec<Widget>, f32) {
        let g = iris_geom(w);
        let (top, bottom) = iris_bounds(h);
        let content = iris_content(s);
        self.scroll.clamp(top, bottom, content);
        let mut widgets = Vec::new();
        let mut y = top + 4.0 - self.scroll.amount;
        widgets.push(Widget {
            x: g.list_x,
            y,
            w: g.list_w,
            target: Target::Button(Action::IrisToggle),
            list: true,
        });
        y += IRIS_ROW;
        for i in 0..s.shader_packs.len() {
            widgets.push(Widget {
                x: g.list_x,
                y,
                w: g.list_w,
                target: Target::Button(Action::IrisPick(i)),
                list: true,
            });
            y += IRIS_ROW;
        }
        for ([x, y, bw], action) in iris_buttons(w, h) {
            widgets.push(Widget {
                x,
                y,
                w: bw,
                target: Target::Button(action),
                list: false,
            });
        }
        (widgets, content)
    }

    pub(super) fn draw_iris(
        &mut self,
        s: &Settings,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        cursor: (f32, f32),
        in_world: bool,
    ) {
        let (w, h) = (batch.width, batch.height);
        let g = iris_geom(w);
        let (top, bottom) = iris_bounds(h);
        let (widgets, content) = self.iris_layout(s, w, h);
        let pick = self.iris_state(s).clone();
        let applied = s.horizon.shader_pack.clone();
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
        ui::list_background(batch, atlas, top, bottom, in_world);
        ui::separators(batch, atlas, top, bottom, in_world);
        // The title, and under it what the page is for (grey italics in Iris).
        let title = Text::literal(lang::get("Shader Packs"));
        ui::centered_text(batch, atlas, &title, 0.0, 8.0, w, u32::MAX);
        let sub = Text::literal(lang::get("Select a shader pack"));
        ui::centered_text(batch, atlas, &sub, 0.0, 20.0, w, rgba(0xAA, 0xAA, 0xAA, 255));

        let in_list = cursor.1 >= top && cursor.1 < bottom;
        let start = batch.vertices.len();
        let mark = crate::widgets::targets_mark();
        let mut pack_index = 0usize;
        for wd in widgets.iter().filter(|wd| wd.list) {
            if wd.y + IRIS_ROW <= top || wd.y >= bottom {
                if matches!(wd.target, Target::Button(Action::IrisPick(_))) {
                    pack_index += 1;
                }
                continue;
            }
            let rect = [wd.x, wd.y, wd.w, IRIS_ROW - 2.0];
            let hover = (in_list && ui::hovered(cursor, wd.x, wd.y, wd.w, IRIS_ROW - 2.0))
                || self.focus == Some(wd.target);
            match wd.target {
                Target::Button(Action::IrisToggle) => {
                    // Shaders: Enabled / Disabled / No Packs Present, a full-width button.
                    let label = if s.shader_packs.is_empty() {
                        lang::get("Shaders: No Packs Present")
                    } else if pick.enabled {
                        lang::get("Shaders: Enabled")
                    } else {
                        lang::get("Shaders: Disabled")
                    };
                    ui::button(
                        batch,
                        atlas,
                        wd.x,
                        wd.y,
                        wd.w,
                        IRIS_ROW - 2.0,
                        &Text::literal(label),
                        !s.shader_packs.is_empty(),
                        hover,
                    );
                    crate::widgets::target(rect);
                }
                Target::Button(Action::IrisPick(i)) => {
                    pack_index += 1;
                    let Some(pack) = s.shader_packs.get(i) else {
                        continue;
                    };
                    let selected = pick.selected.as_deref() == Some(pack.file.as_str());
                    // The picked row: the list's selection outline (white edge, black inside).
                    if selected {
                        let edge = if hover { u32::MAX } else { rgba(0x80, 0x80, 0x80, 255) };
                        batch.fill(atlas, wd.x, wd.y, wd.w, IRIS_ROW - 2.0, edge);
                        batch.fill(atlas, wd.x + 1.0, wd.y + 1.0, wd.w - 2.0, IRIS_ROW - 4.0, rgba(0, 0, 0, 255));
                    } else if hover {
                        batch.fill(atlas, wd.x, wd.y, wd.w, IRIS_ROW - 2.0, rgba(255, 255, 255, 0x20));
                    }
                    let mut name = pack.title.clone();
                    if pack.kind == crate::shader_pack_list::Kind::Horizon {
                        name.push_str(&lang::get("horizon.shader_packs.kind_horizon"));
                    }
                    while atlas.font.width(&name) > wd.w - 12.0 && name.chars().count() > 3 {
                        name.pop();
                    }
                    // Yellow: the pack in use; grey while shaders are off.
                    let colour = if pick.enabled && applied == pack.file {
                        rgba(0xFF, 0xF2, 0x63, 255)
                    } else if !pick.enabled && !hover {
                        rgba(0xA2, 0xA2, 0xA2, 255)
                    } else {
                        u32::MAX
                    };
                    ui::centered_text(batch, atlas, &Text::literal(&name), wd.x, wd.y + 5.0, wd.w, colour);
                    crate::widgets::record(&name, rect, true);
                    crate::widgets::target(rect);
                }
                _ => {}
            }
        }
        // The last row: how packs get here.
        let note_y = top + 4.0 - self.scroll.amount + (s.shader_packs.len() as f32 + 1.0) * IRIS_ROW;
        if note_y + IRIS_ROW > top && note_y < bottom {
            let mobile = cfg!(any(target_os = "ios", target_os = "android"));
            let note = if mobile {
                "+ Add packs in Files > Horizon > shaderpacks"
            } else {
                "+ Put shader pack .zip files in shaderpacks"
            };
            let note = Text::literal(lang::get(note));
            ui::centered_text(batch, atlas, &note, g.list_x, note_y + 5.0, g.list_w, rgba(0xC2, 0xC2, 0xC2, 255));
        }
        let _ = pack_index;
        batch.clip_since(start, 0.0, top, w, bottom);
        crate::widgets::clip_targets(mark, top, bottom);
        ui::scrollbar(batch, atlas, g.bar_x, top, bottom, content, self.scroll.amount);

        // The buttons under the list.
        for wd in widgets.iter().filter(|wd| !wd.list) {
            let Target::Button(action) = wd.target else {
                continue;
            };
            let (label, active) = match action {
                // Three buttons share the row: shorter labels when it is narrow (a phone).
                Action::OpenShaderFolder if wd.w < 148.0 => ("Open Folder...", true),
                Action::OpenShaderFolder => ("Open Shader Pack Folder...", true),
                Action::GetShaders => ("Get Shaders...", true),
                Action::ShaderPackSettings if wd.w < 148.0 => ("Pack Settings...", iris_settings_active(s)),
                Action::ShaderPackSettings => ("Shader Pack Settings...", iris_settings_active(s)),
                Action::IrisCancel => ("gui.cancel", true),
                Action::IrisApply => ("Apply", true),
                _ => ("gui.done", true),
            };
            let label = Text::literal(lang::get(label));
            let hover = ui::hovered(cursor, wd.x, wd.y, wd.w, 20.0) || self.focus == Some(wd.target);
            ui::button(batch, atlas, wd.x, wd.y, wd.w, 20.0, &label, active, hover);
            if active {
                crate::widgets::target([wd.x, wd.y, wd.w, 20.0]);
            }
        }
        // Bottom left, as Iris names itself there.
        if w >= 460.0 {
            batch.text_styled(atlas, &Text::literal("Horizon shaders"), 2.0, h - 10.0, rgba(0xAA, 0xAA, 0xAA, 255), true);
        }
    }
}

/// Shader Pack Settings… works for the pack in use when it has settings.
fn iris_settings_active(s: &Settings) -> bool {
    s.shader_packs
        .iter()
        .find(|p| p.file == s.horizon.shader_pack)
        .is_some_and(|p| p.kind == crate::shader_pack_list::Kind::Classic || !p.options.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Settings {
        Settings::default()
    }

    #[test]
    fn every_page_has_rows_and_every_option_a_description() {
        let s = s();
        for tab in Tab::SETTINGS.into_iter().chain([Tab::Phone]) {
            let rows = rows(tab, &s);
            assert!(rows.iter().any(|r| matches!(r, VRow::Setting(_))), "{tab:?}");
            for row in &rows {
                if let VRow::Setting(item) = row {
                    let (_, text) = describe(*item, &s);
                    assert!(!text.is_empty(), "{item:?} on {tab:?} has no description");
                }
            }
        }
    }

    #[test]
    fn the_phone_page_picks_presets_and_switches() {
        let mut s = s();
        let preset = Item::Horizon(H::PhonePreset);
        // Custom, then Battery Saver: its values land in the ordinary settings.
        preset.cycle(&mut s, false, [1920, 1080]);
        assert_eq!(s.phone.preset, crate::phone::PhonePreset::Battery);
        assert_eq!((s.max_fps, s.render_distance), (30, 6));
        // Changing one of them leaves the preset.
        Item::Vanilla(Opt::RenderDistance).cycle(&mut s, false, [1920, 1080]);
        assert_eq!(s.phone.preset, crate::phone::PhonePreset::Custom);
        // A switch only flips itself, and keeps the graphics preset.
        s.horizon.preset = crate::graphics::Preset::Balanced;
        let heat = Item::Horizon(H::PhoneHeatProtection);
        assert_eq!(heat.switch(&s), Some(true));
        heat.cycle(&mut s, false, [1920, 1080]);
        assert_eq!(heat.switch(&s), Some(false));
        assert_eq!(s.horizon.preset, crate::graphics::Preset::Balanced);
        // MetalFX takes over from TAA.
        s.phone.metalfx = false;
        s.horizon.taa = true;
        Item::Horizon(H::PhoneMetalFx).cycle(&mut s, false, [1920, 1080]);
        assert!(s.phone.metalfx && !s.horizon.taa);
    }

    #[test]
    fn no_option_is_on_two_pages() {
        let s = s();
        let mut seen = Vec::new();
        for tab in Tab::SETTINGS {
            for row in rows(tab, &s) {
                if let VRow::Setting(item) = row {
                    assert!(!seen.contains(&item), "{item:?} twice");
                    seen.push(item);
                }
            }
        }
    }

    #[test]
    fn a_click_on_a_page_shows_it_and_a_tick_box_row_toggles() {
        let mut s = s();
        let mut ui = GraphicsUi::default();
        let (w, h) = (640.0, 360.0);
        let (widgets, ..) = ui.video_layout(&s, w, h);
        let quality = widgets
            .iter()
            .find(|wd| wd.target == Target::Button(Action::Tab(Tab::Quality)))
            .expect("Quality page in the list");
        let actions = ui.click(
            Level::Video,
            &mut s,
            (quality.x + 5.0, quality.y + 5.0),
            (w, h),
            [1280, 720],
            false,
            false,
        );
        assert_eq!(actions, vec![Action::ButtonClick, Action::Tab(Tab::Quality)]);
        ui.select_tab(Tab::Quality);
        let (widgets, ..) = ui.video_layout(&s, w, h);
        let sky = widgets
            .iter()
            .find(|wd| wd.target == Target::Item(Item::Horizon(H::Sky)))
            .expect("Sky on Quality");
        let before = s.horizon.sky;
        let actions = ui.click(
            Level::Video,
            &mut s,
            (sky.x + 20.0, sky.y + 5.0),
            (w, h),
            [1280, 720],
            false,
            false,
        );
        assert_eq!(actions, vec![Action::ButtonClick, Action::Changed]);
        assert_eq!(s.horizon.sky, !before);
    }

    #[test]
    fn a_slider_row_takes_its_value_from_the_slider_only() {
        let mut s = s();
        let mut ui = GraphicsUi::default();
        let (w, h) = (640.0, 360.0);
        let (widgets, ..) = ui.video_layout(&s, w, h);
        let fov = widgets
            .iter()
            .find(|wd| wd.target == Target::Item(Item::Vanilla(Opt::Fov)))
            .expect("FOV on General")
            .clone_rect();
        let before = s.fov;
        // On its caption: nothing changes.
        let press = |ui: &mut GraphicsUi, s: &mut Settings, x: f32| {
            ui.click(Level::Video, s, (x, fov.1 + 5.0), (w, h), [1280, 720], false, false)
        };
        assert!(press(&mut ui, &mut s, fov.0 + 10.0).is_empty());
        assert_eq!(s.fov, before);
        // At the slider's right end: the largest value.
        let (tx, tw) = track(fov.0, fov.2);
        assert_eq!(press(&mut ui, &mut s, tx + tw - 1.0), vec![Action::SliderDrag]);
        assert!(ui.release());
        assert!(s.fov > before);
    }

    #[test]
    fn the_iris_page_picks_then_applies_and_cancel_drops_the_pick() {
        let mut s = s();
        s.shader_packs = vec![
            crate::shader_pack_list::Entry {
                file: "BSL.zip".into(),
                title: "BSL".into(),
                kind: crate::shader_pack_list::Kind::Classic,
                options: Vec::new(),
                values: Vec::new(),
                pages: Vec::new(),
            },
            crate::shader_pack_list::Entry {
                file: "Complementary.zip".into(),
                title: "Complementary".into(),
                kind: crate::shader_pack_list::Kind::Classic,
                options: Vec::new(),
                values: Vec::new(),
                pages: Vec::new(),
            },
        ];
        let mut ui = GraphicsUi::default();
        ui.select_tab(Tab::Quality);
        ui.select_tab(Tab::Shaders);
        let (w, h) = (640.0, 360.0);
        let at = |ui: &mut GraphicsUi, s: &Settings, target: Target| {
            let (widgets, ..) = ui.video_layout(s, w, h);
            let wd = widgets.iter().find(|wd| wd.target == target).expect("on the page");
            (wd.x + 5.0, wd.y + 5.0)
        };
        let press = |ui: &mut GraphicsUi, s: &mut Settings, target: Target| {
            let p = at(ui, s, target);
            ui.click(Level::Video, s, p, (w, h), [1280, 720], false, false)
        };
        // Picking a pack changes nothing until Apply; shaders come on with it.
        assert_eq!(press(&mut ui, &mut s, Target::Button(Action::IrisPick(1))), vec![Action::ButtonClick]);
        assert!(s.horizon.shader_pack.is_empty());
        assert_eq!(
            press(&mut ui, &mut s, Target::Button(Action::IrisApply)),
            vec![Action::ButtonClick, Action::SetShaderPack(Some(1))]
        );
        // Shaders: Disabled, then Done: off, back to the page it came from.
        s.horizon.shader_pack = "Complementary.zip".into();
        press(&mut ui, &mut s, Target::Button(Action::IrisToggle));
        assert_eq!(
            press(&mut ui, &mut s, Target::Button(Action::IrisDone)),
            vec![Action::ButtonClick, Action::SetShaderPack(None), Action::Tab(Tab::Quality)]
        );
        // Cancel: back, nothing set.
        ui.select_tab(Tab::Shaders);
        press(&mut ui, &mut s, Target::Button(Action::IrisPick(0)));
        assert_eq!(
            press(&mut ui, &mut s, Target::Button(Action::IrisCancel)),
            vec![Action::ButtonClick, Action::Tab(Tab::Quality)]
        );
        // It draws.
        ui.select_tab(Tab::Shaders);
        let atlas = HudAtlas::boot();
        let mut batch = HudBatch::new([1280, 720]);
        ui.draw_video(&s, &mut batch, &atlas, (10.0, 10.0), false);
        assert!(!batch.vertices.is_empty());
    }

    #[test]
    fn the_shader_page_lists_packs_and_picks_one() {
        let mut s = s();
        s.shader_packs = vec![crate::shader_pack_list::Entry {
            file: "BSL.zip".into(),
            title: "BSL".into(),
            kind: crate::shader_pack_list::Kind::Classic,
            options: Vec::new(),
            values: Vec::new(),
            pages: Vec::new(),
        }];
        let rows = rows(Tab::Shaders, &s);
        assert!(rows.iter().any(|r| matches!(
            r,
            VRow::Button(Action::PickShaderPack(0), _, Some(false))
        )));
        s.horizon.shader_pack = "BSL.zip".into();
        let rows = super::rows(Tab::Shaders, &s);
        assert!(rows.iter().any(|r| matches!(
            r,
            VRow::Button(Action::PickShaderPack(0), _, Some(true))
        )));
        assert!(
            rows.iter()
                .any(|r| matches!(r, VRow::Button(Action::ShaderPackSettings, ..)))
        );
    }

    #[test]
    fn narrow_and_wide_screens_keep_the_list_inside() {
        for (w, h) in [(320.0, 240.0), (480.0, 270.0), (694.0, 321.0), (1920.0, 1080.0)] {
            let g = geom(w, h);
            assert!(g.list_x + g.list_w + 9.0 <= w, "{w}");
            assert!(g.list_w >= 120.0);
        }
    }

    impl Widget {
        fn clone_rect(&self) -> (f32, f32, f32) {
            (self.x, self.y, self.w)
        }
    }
}
