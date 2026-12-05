//! Touch controls for phones and tablets (Horizon's own), laid out and behaving like Minecraft:
//! Bedrock Edition's touch controls, with its three control schemes:
//!
//! - **Joystick & Tap Interact** (Bedrock's default): a joystick bottom left, and the finger aims:
//!   a tap acts on what is under it (attacks a mob, otherwise uses or places), holding still
//!   breaks the block under it (or keeps using a bow, food or shield). No crosshair.
//! - **Joystick & Crosshair** (Bedrock's split controls): the same, at the crosshair in the
//!   middle, plus Attack and Use buttons.
//! - **Classic D-Pad**: arrows bottom left with the sneak button in their middle; holding forward
//!   shows the diagonals; a double tap on forward sprints.
//!
//! As on Bedrock: Jump bottom right with Sneak beside it (swappable), Up and Down instead while
//! flying or swimming, Dismount while riding; pause and chat at the top, `...` beside the hotbar
//! opens the inventory, a tap on a slot selects it and holding one drops the item. Pushing the
//! joystick past its ring towards the front sprints.
//!
//! In menus, screens and inventories the finger is the mouse: a tap clicks, holding still and
//! then moving drags (sliders, stacks), a quick swipe scrolls, and a two-finger tap right-clicks.
//!
//! The gestures only, in GUI pixels, with no window or game types, so they can be tested
//! anywhere. `game/touch.rs` feeds it the window's touches and acts on what comes out.
use std::time::{Duration, Instant};

/// Held this long without moving, a finger on the world breaks (or uses).
pub const HOLD_TO_ATTACK: Duration = Duration::from_millis(300);
/// Lifted sooner than this without moving, a finger on the world taps.
pub const TAP: Duration = Duration::from_millis(250);
/// Held this long on a hotbar slot, the item drops.
pub const HOLD_TO_DROP: Duration = Duration::from_millis(500);
/// In menus: held this long without moving, the finger presses (and then drags).
pub const HOLD_TO_PRESS: Duration = Duration::from_millis(150);
/// Two taps on the D-pad's forward arrow within this sprint.
pub const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// How far (GUI pixels) a finger may wander and still count as holding still.
pub const SLOP: f32 = 5.0;
/// The joystick's radius (GUI pixels, at 100 % button size): pushed this far it is at full tilt.
pub const STICK_RADIUS: f32 = 26.0;
/// Pushed this far past the ring (as a share of the radius), towards the front, it sprints.
pub const SPRINT_PUSH: f32 = 1.25;
/// A fixed joystick takes a finger landing this far from its centre (share of the radius).
pub const STICK_GRAB: f32 = 1.7;
/// GUI pixels a swipe moves per scroll line in menus.
pub const SCROLL_PIXELS: f32 = 12.0;
/// A swipe let go faster than this (GUI pixels a second) keeps scrolling and slows down.
pub const FLING_START: f32 = 120.0;
/// ... until it is slower than this.
pub const FLING_STOP: f32 = 25.0;
/// How quickly a fling slows: its speed shrinks by e^-FRICTION a second.
pub const FLING_FRICTION: f32 = 3.5;

const MARGIN: f32 = 8.0;
const JUMP: f32 = 34.0;
const ARROW: f32 = 24.0;
const TOP_W: f32 = 24.0;
const TOP_H: f32 = 18.0;
const GAP: f32 = 4.0;
const HOTBAR_HALF: f32 = 91.0;
const SLOT: f32 = 20.0;
const HOTBAR_H: f32 = 22.0;

/// How the touch buttons look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonStyle {
    /// Square, a thin outline and a text label.
    #[default]
    Classic,
    /// Rounded corners with icons (arrows, chevrons, bars) where a symbol says it better.
    Rounded,
    /// Minecraft's own button texture (the resource pack's), as the menus have.
    Blocky,
}

impl ButtonStyle {
    pub const ALL: [ButtonStyle; 3] = [
        ButtonStyle::Classic,
        ButtonStyle::Rounded,
        ButtonStyle::Blocky,
    ];
    pub fn name(self) -> &'static str {
        match self {
            ButtonStyle::Classic => "classic",
            ButtonStyle::Rounded => "rounded",
            ButtonStyle::Blocky => "blocky",
        }
    }
    pub fn parse(name: &str) -> Self {
        match name {
            "rounded" => ButtonStyle::Rounded,
            "blocky" => ButtonStyle::Blocky,
            _ => ButtonStyle::Classic,
        }
    }
}

/// When the touch controls are on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TouchMode {
    /// On iPhone and iPad while no controller is playing; off on computers.
    #[default]
    Auto,
    /// Always (a touchscreen computer).
    On,
    Off,
}

impl TouchMode {
    pub const ALL: [TouchMode; 3] = [TouchMode::Auto, TouchMode::On, TouchMode::Off];
    pub fn name(self) -> &'static str {
        match self {
            TouchMode::Auto => "auto",
            TouchMode::On => "on",
            TouchMode::Off => "off",
        }
    }
    pub fn parse(name: &str) -> Self {
        match name {
            "on" => TouchMode::On,
            "off" => TouchMode::Off,
            _ => TouchMode::Auto,
        }
    }
    /// Whether the controls show: `pad_playing` is a controller driving the game right now.
    pub fn shown(self, pad_playing: bool) -> bool {
        match self {
            TouchMode::On => true,
            TouchMode::Off => false,
            TouchMode::Auto => cfg!(target_os = "ios") && !pad_playing,
        }
    }
}

/// When the crosshair comes on by itself (Joystick & Crosshair), whatever the control scheme:
/// on servers, where aiming with the finger is easy to get wrong and anti-cheats watch the reach,
/// always, or only when the scheme says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CrosshairMode {
    #[default]
    Servers,
    Always,
    Scheme,
}
impl CrosshairMode {
    pub const ALL: [CrosshairMode; 3] = [
        CrosshairMode::Servers,
        CrosshairMode::Always,
        CrosshairMode::Scheme,
    ];
    pub fn name(self) -> &'static str {
        match self {
            CrosshairMode::Servers => "servers",
            CrosshairMode::Always => "always",
            CrosshairMode::Scheme => "scheme",
        }
    }
    pub fn parse(name: &str) -> Self {
        match name {
            "always" => CrosshairMode::Always,
            "scheme" => CrosshairMode::Scheme,
            _ => CrosshairMode::Servers,
        }
    }
    /// The scheme the controls use: `scheme` as picked, or Joystick & Crosshair when this
    /// turns the crosshair on (`on_server`: playing on another computer's server).
    pub fn scheme(self, scheme: Scheme, on_server: bool) -> Scheme {
        match self {
            CrosshairMode::Always => Scheme::Crosshair,
            CrosshairMode::Servers if on_server => Scheme::Crosshair,
            _ => scheme,
        }
    }
}

/// Bedrock's control schemes (Settings › Touch › Control Scheme).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scheme {
    /// Joystick & Tap Interact.
    #[default]
    Joystick,
    /// Joystick & Crosshair.
    Crosshair,
    /// Classic D-Pad (with tap interact).
    DPad,
}

impl Scheme {
    pub const ALL: [Scheme; 3] = [Scheme::Joystick, Scheme::Crosshair, Scheme::DPad];
    pub fn name(self) -> &'static str {
        match self {
            Scheme::Joystick => "joystick",
            Scheme::Crosshair => "crosshair",
            Scheme::DPad => "dpad",
        }
    }
    pub fn parse(name: &str) -> Self {
        match name {
            "crosshair" => Scheme::Crosshair,
            "dpad" => Scheme::DPad,
            _ => Scheme::Joystick,
        }
    }
    /// The finger aims (no crosshair), as Bedrock's tap interact.
    pub fn taps_aim(self) -> bool {
        self != Scheme::Crosshair
    }
}

/// The layout options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub scheme: Scheme,
    /// The joystick appears where the thumb lands instead of staying in its place.
    pub floating_stick: bool,
    /// Jump and Sneak trade places (Bedrock's "Swap Jump and Sneak Buttons").
    pub swap_jump_sneak: bool,
    /// 0..1: the buttons' size, 0.5 is 100 % (50 % to 150 %).
    pub size: f32,
    /// Where the player moved the buttons and how big they made them, for each situation
    /// (Touch Controls › Customize Layout).
    pub layouts: Layouts,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scheme: Scheme::Joystick,
            floating_stick: false,
            swap_jump_sneak: false,
            size: 0.5,
            layouts: Layouts::default(),
        }
    }
}

/// A part of the touch controls the player can move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Piece {
    /// The joystick (or the D-pad, with its Sneak).
    Stick,
    /// Jump, and Up while flying or swimming.
    Jump,
    /// Sneak, and Down or Exit in their places.
    Sneak,
    Sprint,
    Attack,
    Use,
    Chat,
    Pause,
    View,
    /// The inventory's "..." beside the hotbar.
    Inventory,
    /// The native mods' Mods button.
    Mods,
    /// The close button (X) of inventories and chat.
    Close,
    /// The pinned mod keys' column (where the first one sits).
    Pins,
}

impl Piece {
    pub const ALL: [Piece; 13] = [
        Piece::Stick,
        Piece::Jump,
        Piece::Sneak,
        Piece::Sprint,
        Piece::Attack,
        Piece::Use,
        Piece::Chat,
        Piece::Pause,
        Piece::View,
        Piece::Inventory,
        Piece::Mods,
        Piece::Close,
        Piece::Pins,
    ];
    fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
    /// Its name in horizon-controller.txt.
    pub fn name(self) -> &'static str {
        match self {
            Piece::Stick => "stick",
            Piece::Jump => "jump",
            Piece::Sneak => "sneak",
            Piece::Sprint => "sprint",
            Piece::Attack => "attack",
            Piece::Use => "use",
            Piece::Chat => "chat",
            Piece::Pause => "pause",
            Piece::View => "view",
            Piece::Inventory => "inventory",
            Piece::Mods => "mods",
            Piece::Close => "close",
            Piece::Pins => "pins",
        }
    }
    /// What the layout editor calls it.
    pub fn label(self) -> &'static str {
        match self {
            Piece::Stick => "Joystick",
            Piece::Jump => "Jump",
            Piece::Sneak => "Sneak",
            Piece::Sprint => "Sprint",
            Piece::Attack => "Hit",
            Piece::Use => "Use",
            Piece::Chat => "Chat",
            Piece::Pause => "Pause",
            Piece::View => "View",
            Piece::Inventory => "Inventory",
            Piece::Mods => "Mods",
            Piece::Close => "Close",
            Piece::Pins => "Mod keys",
        }
    }
    /// The piece a button belongs to (the D-pad's arrows and middle go with the stick).
    fn of(control: Control, dpad: bool) -> Option<Piece> {
        Some(match control {
            Control::Jump | Control::Up => Piece::Jump,
            Control::Sneak if dpad => return None,
            Control::Sneak | Control::Down | Control::Dismount => Piece::Sneak,
            Control::Sprint => Piece::Sprint,
            Control::Attack => Piece::Attack,
            Control::Use => Piece::Use,
            Control::Chat => Piece::Chat,
            Control::Pause => Piece::Pause,
            Control::View => Piece::View,
            Control::Inventory => Piece::Inventory,
            _ => return None,
        })
    }
}

/// A piece as the player set it: its centre, as fractions of the GUI's width and height (so a
/// layout carries over between screen sizes and orientations), and its size (1 = as laid out).
/// `None`: as the layout has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub at: Option<(f32, f32)>,
    pub size: Option<f32>,
}

/// The smallest and largest size a piece can be made.
pub const MIN_SIZE: f32 = 0.5;
pub const MAX_SIZE: f32 = 2.0;

/// Every piece's [`Spot`] in one situation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Positions([Spot; 13]);

impl Positions {
    pub fn get(&self, piece: Piece) -> Option<(f32, f32)> {
        self.0[piece.index()].at
    }
    pub fn size(&self, piece: Piece) -> Option<f32> {
        self.0[piece.index()].size
    }
    pub fn set(&mut self, piece: Piece, at: Option<(f32, f32)>) {
        self.0[piece.index()].at = at.map(|(x, y)| (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
    }
    pub fn set_size(&mut self, piece: Piece, size: Option<f32>) {
        self.0[piece.index()].size = size
            .map(|k| k.clamp(MIN_SIZE, MAX_SIZE))
            .filter(|k| (k - 1.0).abs() > 0.001);
    }
    /// The piece back as the layout has it (place and size).
    pub fn reset(&mut self, piece: Piece) {
        self.0[piece.index()] = Spot::default();
    }
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|s| *s == Spot::default())
    }
    /// `jump=0.912,0.804;stick=0.1,0.75,1.3;view=-,-,0.8` (a `touchLayout…` line of
    /// horizon-controller.txt): the centre, then the size when it isn't 1; `-` keeps the place.
    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for part in text.split(';') {
            let Some((name, value)) = part.split_once('=') else {
                continue;
            };
            let Some(piece) = Piece::ALL.iter().find(|p| p.name() == name.trim()) else {
                continue;
            };
            let num = |v: Option<&str>| {
                v.and_then(|v| v.trim().parse::<f32>().ok())
                    .filter(|v| v.is_finite())
            };
            let mut fields = value.split(',');
            let (x, y, size) = (num(fields.next()), num(fields.next()), num(fields.next()));
            if let (Some(x), Some(y)) = (x, y) {
                out.set(*piece, Some((x, y)));
            }
            out.set_size(*piece, size);
        }
        out
    }
    pub fn text(&self) -> String {
        Piece::ALL
            .iter()
            .filter(|p| self.0[p.index()] != Spot::default())
            .map(|p| {
                let at = match self.get(*p) {
                    Some((x, y)) => format!("{x:.4},{y:.4}"),
                    None => "-,-".to_owned(),
                };
                match self.size(*p) {
                    Some(k) => format!("{}={at},{k:.2}", p.name()),
                    None => format!("{}={at}", p.name()),
                }
            })
            .collect::<Vec<_>>()
            .join(";")
    }
}

/// What the touch controls are showing for, each with a layout of its own (the editor switches
/// between them). A piece not set for flying, swimming or riding sits as it does walking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Situation {
    #[default]
    Walking,
    Flying,
    Swimming,
    Riding,
    /// Inventories, containers and chat: their close button and the pinned mod keys.
    Inventory,
}

impl Situation {
    pub const ALL: [Situation; 5] = [
        Situation::Walking,
        Situation::Flying,
        Situation::Swimming,
        Situation::Riding,
        Situation::Inventory,
    ];
    fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
    pub fn label(self) -> &'static str {
        match self {
            Situation::Walking => "Walking",
            Situation::Flying => "Flying",
            Situation::Swimming => "Swimming",
            Situation::Riding => "Riding",
            Situation::Inventory => "Inventory",
        }
    }
    /// Its line in horizon-controller.txt.
    pub fn key(self) -> &'static str {
        match self {
            Situation::Walking => "touchLayout",
            Situation::Flying => "touchLayoutFlying",
            Situation::Swimming => "touchLayoutSwimming",
            Situation::Riding => "touchLayoutRiding",
            Situation::Inventory => "touchLayoutInventory",
        }
    }
    /// What the player is doing in it (for the buttons it shows).
    pub fn context(self) -> Context {
        Context {
            flying: matches!(self, Situation::Flying | Situation::Swimming),
            swimming: self == Situation::Swimming,
            riding: self == Situation::Riding,
            hold_uses: false,
        }
    }
}

/// The layouts of every situation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layouts([Positions; 5]);

impl Layouts {
    pub fn get(&self, situation: Situation) -> &Positions {
        &self.0[situation.index()]
    }
    pub fn get_mut(&mut self, situation: Situation) -> &mut Positions {
        &mut self.0[situation.index()]
    }
    /// Where `piece` sits in `situation`: its own place there, else walking's.
    pub fn at(&self, situation: Situation, piece: Piece) -> Option<(f32, f32)> {
        self.get(situation)
            .get(piece)
            .or_else(|| self.get(Situation::Walking).get(piece))
    }
    /// How big `piece` is in `situation` (1: as laid out).
    pub fn size(&self, situation: Situation, piece: Piece) -> f32 {
        self.get(situation)
            .size(piece)
            .or_else(|| self.get(Situation::Walking).size(piece))
            .unwrap_or(1.0)
    }
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Positions::is_empty)
    }
}

impl Config {
    pub fn scale(&self) -> f32 {
        0.5 + self.size.clamp(0.0, 1.0)
    }
}

/// What the player is doing, which changes the buttons as on Bedrock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Context {
    /// Flying or swimming: Up and Down instead of Jump and Sneak.
    pub flying: bool,
    /// In water (with `flying`): the swimming layout is used.
    pub swimming: bool,
    pub riding: bool,
    /// The held item is used by holding (a bow, food, a shield): holding on the world uses it
    /// instead of breaking.
    pub hold_uses: bool,
}

/// A rectangle in GUI pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    fn square(center: (f32, f32), size: f32) -> Self {
        Area {
            x: center.0 - size / 2.0,
            y: center.1 - size / 2.0,
            w: size,
            h: size,
        }
    }
}

/// An on-screen button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Jump,
    Sneak,
    /// Flying or swimming: up (jump) and down (sneak, held).
    Up,
    Down,
    /// Riding: get off (sneak, held).
    Dismount,
    Inventory,
    Pause,
    Chat,
    View,
    /// Above the joystick (or the D-pad): sprint, as the sprint key (held, so a tap while
    /// walking starts sprinting, which lasts until the player stops, as vanilla's).
    Sprint,
    /// Joystick & Crosshair's action buttons.
    Attack,
    Use,
    /// The classic D-pad's arrows; the diagonals show while forward is held.
    Forward,
    Back,
    Left,
    Right,
    ForwardLeft,
    ForwardRight,
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    /// Held for as long as the finger stays.
    Hold(&'static str),
    /// One press.
    Once(&'static str),
    /// Down (sneak) held, whatever toggle sneak says: flying down, dismounting.
    Descend,
    /// What Escape does.
    Back,
    /// A D-pad arrow: a direction to move (right, forward).
    Move(f32, f32),
}

impl Control {
    pub fn press(self) -> Press {
        const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
        match self {
            Control::Jump | Control::Up => Press::Hold("key.jump"),
            Control::Sneak => Press::Hold("key.sneak"),
            Control::Sprint => Press::Hold("key.sprint"),
            Control::Down | Control::Dismount => Press::Descend,
            Control::Inventory => Press::Once("key.inventory"),
            Control::Chat => Press::Once("key.chat"),
            Control::View => Press::Once("key.togglePerspective"),
            Control::Pause => Press::Back,
            Control::Attack => Press::Hold("key.attack"),
            Control::Use => Press::Hold("key.use"),
            Control::Forward => Press::Move(0.0, 1.0),
            Control::Back => Press::Move(0.0, -1.0),
            Control::Left => Press::Move(-1.0, 0.0),
            Control::Right => Press::Move(1.0, 0.0),
            Control::ForwardLeft => Press::Move(-D, D),
            Control::ForwardRight => Press::Move(D, D),
        }
    }
    fn is_arrow(self) -> bool {
        matches!(self.press(), Press::Move(..))
    }
    fn is_forward(self) -> bool {
        matches!(
            self,
            Control::Forward | Control::ForwardLeft | Control::ForwardRight
        )
    }
    /// What the button shows.
    pub fn label(self) -> &'static str {
        match self {
            Control::Jump => "Jump",
            Control::Sneak => "Sneak",
            Control::Sprint => "Sprint",
            Control::Up => "Up",
            Control::Down => "Down",
            Control::Dismount => "Exit",
            Control::Inventory => "...",
            Control::Pause => "II",
            Control::Chat => "Chat",
            Control::View => "View",
            Control::Attack => "Hit",
            Control::Use => "Use",
            Control::Forward => "^",
            Control::Back => "v",
            Control::Left => "<",
            Control::Right => ">",
            Control::ForwardLeft => "<^",
            Control::ForwardRight => "^>",
        }
    }
}

/// Where everything goes on a GUI of `width` x `height` (already inside a phone's safe area).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub config: Config,
    pub context: Context,
}

impl Layout {
    pub fn new(width: f32, height: f32, config: Config, context: Context) -> Self {
        Self {
            width,
            height,
            config,
            context,
        }
    }

    fn scale(&self) -> f32 {
        self.config.scale()
    }

    /// Which layout is in use: the situation the player is in.
    pub fn situation(&self) -> Situation {
        let c = self.context;
        if c.riding {
            Situation::Riding
        } else if c.swimming {
            Situation::Swimming
        } else if c.flying {
            Situation::Flying
        } else {
            Situation::Walking
        }
    }

    /// How big the player made `piece` in this situation.
    fn size_of(&self, piece: Piece) -> f32 {
        self.config.layouts.size(self.situation(), piece)
    }

    /// Where the player put `piece`'s centre (GUI px), kept `half` (w/2, h/2) inside the screen.
    fn moved_to(&self, piece: Piece, half: (f32, f32)) -> Option<(f32, f32)> {
        self.moved_in(self.situation(), piece, half)
    }

    fn moved_in(&self, situation: Situation, piece: Piece, half: (f32, f32)) -> Option<(f32, f32)> {
        let (fx, fy) = self.config.layouts.at(situation, piece)?;
        let clamp = |v: f32, h: f32, max: f32| {
            if max > 2.0 * h {
                v.clamp(h, max - h)
            } else {
                max / 2.0
            }
        };
        Some((
            clamp(fx * self.width, half.0, self.width),
            clamp(fy * self.height, half.1, self.height),
        ))
    }

    /// The hotbar's slot `i` (vanilla's: 182 x 22, centred along the bottom).
    pub fn slot(&self, i: usize) -> Area {
        Area {
            x: self.width / 2.0 - HOTBAR_HALF + 1.0 + SLOT * i as f32,
            y: self.height - HOTBAR_H,
            w: SLOT,
            h: HOTBAR_H,
        }
    }

    pub fn hotbar_slot_at(&self, at: (f32, f32)) -> Option<usize> {
        (0..9).find(|&i| self.slot(i).contains(at))
    }

    fn inventory(&self) -> Area {
        Area {
            x: self.width / 2.0 + HOTBAR_HALF + 4.0,
            y: self.height - HOTBAR_H,
            w: HOTBAR_H,
            h: HOTBAR_H,
        }
    }

    /// The joystick's radius at this button size.
    pub fn stick_radius(&self) -> f32 {
        STICK_RADIUS * self.scale() * self.size_of(Piece::Stick)
    }

    /// The D-pad's arrow size.
    fn arrow(&self) -> f32 {
        ARROW * self.scale() * self.size_of(Piece::Stick)
    }

    /// The bottom of the left thumb's area for something `width` wide from the left edge: the
    /// screen's bottom, or above the hotbar's row when a narrow GUI would put it under it.
    fn left_bottom(&self, width: f32) -> f32 {
        let hotbar_left = self.width / 2.0 - HOTBAR_HALF;
        if MARGIN + width + GAP > hotbar_left {
            self.height - HOTBAR_H - GAP
        } else {
            self.height - MARGIN
        }
    }

    /// Where the joystick sits (fixed), or rests while no thumb holds it (floating).
    pub fn stick_home(&self) -> (f32, f32) {
        let r = self.stick_radius();
        if let Some(at) = self.moved_to(Piece::Stick, (r + 4.0, r + 4.0)) {
            return at;
        }
        let bottom = self.left_bottom(2.0 * r + 12.0);
        (MARGIN + r + 12.0, bottom - r - 12.0)
    }

    /// The D-pad's middle (its sneak button).
    fn dpad_center(&self) -> (f32, f32) {
        let a = self.arrow();
        if let Some(at) = self.moved_to(Piece::Stick, (a * 1.5, a * 1.5)) {
            return at;
        }
        (MARGIN + a * 1.5, self.left_bottom(a * 3.0) - a * 1.5)
    }

    /// The buttons showing now, with where they are; `diagonals`: forward is held on the D-pad.
    pub fn controls(&self, diagonals: bool) -> Vec<(Control, Area)> {
        let (w, h, k) = (self.width, self.height, self.scale());
        let ctx = self.context;
        let inventory = self.inventory();
        let mut out = vec![(Control::Inventory, inventory)];

        // The right thumb: the big button in the corner, the small one beside it (or above, when
        // the hotbar's row leaves no room).
        let (big, small) = (JUMP * k, JUMP * k * 0.85);
        let mut corner = Area {
            x: w - MARGIN - big,
            y: h - MARGIN - big,
            w: big,
            h: big,
        };
        if corner.x < inventory.x + inventory.w + GAP {
            corner.y = h - HOTBAR_H - GAP - big;
        }
        let mut beside = Area {
            x: corner.x - GAP - small,
            y: corner.y + big - small,
            w: small,
            h: small,
        };
        if beside.x < inventory.x + inventory.w + GAP && beside.y + small > inventory.y {
            beside = Area {
                x: corner.x + (big - small) / 2.0,
                y: corner.y - GAP - small,
                w: small,
                h: small,
            };
        }
        let dpad = self.config.scheme == Scheme::DPad;
        if ctx.flying {
            // Up above Down, as Bedrock stacks them.
            let up = Area {
                y: corner.y - GAP - big,
                ..corner
            };
            out.push((Control::Up, up));
            out.push((Control::Down, corner));
        } else {
            let second = if ctx.riding {
                Some(Control::Dismount)
            } else if dpad {
                // The D-pad keeps Sneak in its middle.
                None
            } else {
                Some(Control::Sneak)
            };
            match second {
                Some(second) => {
                    let (jump_at, second_at) = if self.config.swap_jump_sneak {
                        (beside, corner)
                    } else {
                        (corner, beside)
                    };
                    out.push((Control::Jump, jump_at));
                    out.push((second, second_at));
                }
                None => out.push((Control::Jump, corner)),
            }
        }

        // Joystick & Crosshair: Attack and Use above the thumb buttons.
        if self.config.scheme == Scheme::Crosshair {
            let top = out[1..].iter().map(|(_, a)| a.y).fold(corner.y, f32::min);
            let size = JUMP * k;
            let use_at = Area {
                x: w - MARGIN - size,
                y: top - GAP - size,
                w: size,
                h: size,
            };
            let attack_at = Area {
                x: use_at.x - GAP - size,
                ..use_at
            };
            out.push((Control::Attack, attack_at));
            out.push((Control::Use, use_at));
        }

        // The top: chat, pause and the camera view in the middle, as Bedrock's pause and chat.
        let (tw, th) = (TOP_W * k.min(1.2), TOP_H * k.min(1.2));
        let pause = Area {
            x: (w - tw) / 2.0,
            y: MARGIN / 2.0,
            w: tw,
            h: th,
        };
        out.push((
            Control::Chat,
            Area {
                x: pause.x - GAP - tw,
                ..pause
            },
        ));
        out.push((Control::Pause, pause));
        out.push((
            Control::View,
            Area {
                x: pause.x + tw + GAP,
                ..pause
            },
        ));

        // Sprint above the left thumb's joystick or D-pad, clear of where it takes the thumb.
        let s = JUMP * k * 0.85;
        let sprint_center = if dpad {
            let c = self.dpad_center();
            (c.0, c.1 - self.arrow() * 1.5 - GAP - s / 2.0)
        } else {
            let (home, r) = (self.stick_home(), self.stick_radius());
            (home.0, home.1 - r * STICK_GRAB - GAP - s / 2.0)
        };
        out.push((Control::Sprint, Area::square(sprint_center, s)));

        if dpad {
            let a = self.arrow();
            let c = self.dpad_center();
            out.push((Control::Forward, Area::square((c.0, c.1 - a), a)));
            out.push((Control::Back, Area::square((c.0, c.1 + a), a)));
            out.push((Control::Left, Area::square((c.0 - a, c.1), a)));
            out.push((Control::Right, Area::square((c.0 + a, c.1), a)));
            if !ctx.flying && !ctx.riding {
                out.push((Control::Sneak, Area::square(c, a)));
            }
            if diagonals {
                out.push((Control::ForwardLeft, Area::square((c.0 - a, c.1 - a), a)));
                out.push((Control::ForwardRight, Area::square((c.0 + a, c.1 - a), a)));
            }
        }
        // The pieces the player resized and moved.
        for (control, area) in &mut out {
            let Some(piece) = Piece::of(*control, dpad) else {
                continue;
            };
            let k = self.size_of(piece);
            let c = area.center();
            area.w *= k;
            area.h *= k;
            let c = self
                .moved_to(piece, (area.w / 2.0, area.h / 2.0))
                .unwrap_or(c);
            area.x = c.0 - area.w / 2.0;
            area.y = c.1 - area.h / 2.0;
        }
        out
    }

    /// The close button of inventories and chat (top right), as the Inventory layout has it.
    pub fn close_button(&self) -> Area {
        let k = self.config.layouts.size(Situation::Inventory, Piece::Close);
        let size = 20.0 * k;
        let c = self
            .moved_in(Situation::Inventory, Piece::Close, (size / 2.0, size / 2.0))
            .unwrap_or((self.width - 4.0 - 10.0 * k, 4.0 + 10.0 * k));
        Area::square(c, size)
    }

    /// The first pinned mod key (the others follow down, then in columns to the left): under
    /// the top right corner, or where the player put it (`inventory`: the Inventory layout's).
    pub fn pins_first(&self, inventory: bool) -> Area {
        let situation = if inventory {
            Situation::Inventory
        } else {
            self.situation()
        };
        let k = self.config.layouts.size(situation, Piece::Pins);
        let size = 22.0 * k;
        let c = self
            .moved_in(situation, Piece::Pins, (size / 2.0, size / 2.0))
            .unwrap_or((
                self.width - 6.0 - size / 2.0,
                (self.height * 0.36).max(30.0) + size / 2.0,
            ));
        Area::square(c, size)
    }

    /// The native mods' Mods button: right of the camera view button, its size (or where the
    /// player moved it).
    pub fn mods_button(&self) -> [f32; 4] {
        let view = self
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::View)
            .map(|(_, a)| a)
            .unwrap_or(Area {
                x: self.width / 2.0 + 30.0,
                y: MARGIN / 2.0,
                w: TOP_W,
                h: TOP_H,
            });
        let k = self.size_of(Piece::Mods);
        let (w, h) = (
            TOP_W * self.scale().min(1.2) * k,
            TOP_H * self.scale().min(1.2) * k,
        );
        let view_moved = self
            .config
            .layouts
            .at(self.situation(), Piece::View)
            .is_some()
            || (self.size_of(Piece::View) - 1.0).abs() > 0.001;
        let (x, y) = match self.moved_to(Piece::Mods, (w / 2.0, h / 2.0)) {
            Some(c) => (c.0 - w / 2.0, c.1 - h / 2.0),
            None if view_moved => {
                // View moved: the Mods button stays where it was beside it by default.
                let plain = Layout {
                    config: Config {
                        layouts: Layouts::default(),
                        ..self.config
                    },
                    ..*self
                };
                let [x, y, ..] = plain.mods_button();
                (x, y)
            }
            None => (view.x + view.w + GAP, view.y + (view.h - h) / 2.0),
        };
        [x, y, w, h]
    }

    /// Every piece the layout editor shows in this layout's situation, with where it is now:
    /// the buttons the situation has, both action buttons (Joystick & Crosshair can come on by
    /// itself on servers), the joystick's ring or the D-pad, the Mods button and the pinned mod
    /// keys; for inventories, their close button and the pinned keys.
    pub fn pieces(&self) -> Vec<(Piece, Area)> {
        if self.situation() == Situation::Inventory {
            return vec![
                (Piece::Close, self.close_button()),
                (Piece::Pins, self.pins_first(true)),
            ];
        }
        let shown = Layout {
            config: Config {
                scheme: if self.config.scheme == Scheme::DPad {
                    Scheme::DPad
                } else {
                    Scheme::Crosshair
                },
                ..self.config
            },
            ..*self
        };
        let dpad = shown.config.scheme == Scheme::DPad;
        let mut out = Vec::new();
        let stick = if dpad {
            Area::square(shown.dpad_center(), shown.arrow() * 3.0)
        } else {
            let r = shown.stick_radius();
            Area::square(shown.stick_home(), 2.0 * r)
        };
        out.push((Piece::Stick, stick));
        for (control, area) in shown.controls(false) {
            if let Some(piece) = Piece::of(control, dpad)
                && !out.iter().any(|(p, _)| *p == piece)
            {
                out.push((piece, area));
            }
        }
        let [x, y, w, h] = shown.mods_button();
        out.push((Piece::Mods, Area { x, y, w, h }));
        out.push((Piece::Pins, shown.pins_first(false)));
        out
    }

    pub fn control_at(&self, at: (f32, f32), diagonals: bool) -> Option<Control> {
        self.controls(diagonals)
            .into_iter()
            .find(|(_, a)| a.contains(at))
            .map(|(c, _)| c)
    }

    /// Where a finger takes the joystick (Joystick schemes): its centre.
    fn grabs_stick(&self, at: (f32, f32)) -> Option<(f32, f32)> {
        if self.config.scheme == Scheme::DPad {
            return None;
        }
        if self.config.floating_stick {
            (at.0 < self.width * 0.45 && at.1 > self.height * 0.3).then_some(at)
        } else {
            let home = self.stick_home();
            (distance(home, at) <= self.stick_radius() * STICK_GRAB).then_some(home)
        }
    }
}

/// Touch Controls › Customize Layout: fingers drag the pieces where the player wants them, and
/// size the touched one, in each situation's layout.
#[derive(Clone, Debug, Default)]
pub struct LayoutEditor {
    pub layouts: Layouts,
    /// The layout being changed.
    pub situation: Situation,
    /// The finger dragging a piece, and where on the piece it holds it (from its centre).
    dragging: Option<(u64, Piece, (f32, f32))>,
    /// The piece touched last (the editor outlines it; Reset and the size buttons act on it).
    pub selected: Option<Piece>,
}

impl LayoutEditor {
    pub fn new(layouts: Layouts) -> Self {
        Self {
            layouts,
            ..Self::default()
        }
    }

    /// The layout of the situation being changed, with the positions being edited.
    pub fn layout(&self, layout: &Layout) -> Layout {
        Layout {
            config: Config {
                layouts: self.layouts,
                ..layout.config
            },
            context: if self.situation == Situation::Inventory {
                Context {
                    flying: false,
                    swimming: false,
                    riding: false,
                    hold_uses: false,
                }
            } else {
                self.situation.context()
            },
            ..*layout
        }
    }

    /// Show and change another situation's layout.
    pub fn switch_to(&mut self, situation: Situation) {
        self.situation = situation;
        self.selected = None;
        self.dragging = None;
    }

    fn pieces(&self, layout: &Layout) -> Vec<(Piece, Area)> {
        let shown = self.layout(layout);
        if self.situation == Situation::Inventory {
            return vec![
                (Piece::Close, shown.close_button()),
                (Piece::Pins, shown.pins_first(true)),
            ];
        }
        shown.pieces()
    }

    /// The pieces as they sit now in the situation being changed.
    pub fn shown(&self, layout: &Layout) -> Vec<(Piece, Area)> {
        self.pieces(layout)
    }

    /// A finger lands: on a piece, it takes hold of it. True when it did.
    pub fn down(&mut self, layout: &Layout, id: u64, at: (f32, f32)) -> bool {
        if self.dragging.is_some() {
            return false;
        }
        let pieces = self.pieces(layout);
        // The topmost (last drawn) first, with a little room around small buttons.
        let hit = pieces.iter().rev().find(|(_, a)| {
            let pad = if a.w < 30.0 { 4.0 } else { 0.0 };
            at.0 >= a.x - pad
                && at.0 < a.x + a.w + pad
                && at.1 >= a.y - pad
                && at.1 < a.y + a.h + pad
        });
        let Some(&(piece, area)) = hit else {
            return false;
        };
        let c = area.center();
        self.dragging = Some((id, piece, (at.0 - c.0, at.1 - c.1)));
        self.selected = Some(piece);
        true
    }

    /// The finger moves its piece (the centre follows it, kept on screen).
    pub fn moved(&mut self, layout: &Layout, id: u64, at: (f32, f32)) {
        let Some((finger, piece, grab)) = self.dragging else {
            return;
        };
        if finger != id || layout.width <= 0.0 || layout.height <= 0.0 {
            return;
        }
        let (x, y) = (at.0 - grab.0, at.1 - grab.1);
        // Whole GUI pixels, so it sits where it was let go.
        self.layouts.get_mut(self.situation).set(
            piece,
            Some((x.round() / layout.width, y.round() / layout.height)),
        );
    }

    pub fn up(&mut self, id: u64) {
        if self.dragging.is_some_and(|(f, ..)| f == id) {
            self.dragging = None;
        }
    }

    /// A piece is being dragged.
    pub fn dragging(&self) -> Option<Piece> {
        self.dragging.map(|(_, p, _)| p)
    }

    /// The touched piece's size in this situation.
    pub fn size(&self) -> Option<f32> {
        Some(self.layouts.size(self.situation, self.selected?))
    }

    /// The touched piece bigger (`step` > 0) or smaller, by tenths, from 50 % to 200 %.
    pub fn resize(&mut self, step: f32) {
        let Some(piece) = self.selected else {
            return;
        };
        let now = self.layouts.size(self.situation, piece);
        let next = ((now + step) * 10.0).round() / 10.0;
        self.layouts
            .get_mut(self.situation)
            .set_size(piece, Some(next.clamp(MIN_SIZE, MAX_SIZE)));
    }

    /// The touched piece back as laid out in this situation (or the whole situation's layout,
    /// with none touched).
    pub fn reset(&mut self) {
        match self.selected {
            Some(piece) => self.layouts.get_mut(self.situation).reset(piece),
            None => *self.layouts.get_mut(self.situation) = Positions::default(),
        }
    }
}

/// What the game should do, from the touches while playing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Play {
    /// A key mapping goes down or up (`key.attack` and `key.use` are the mouse buttons).
    Action(&'static str, bool),
    /// The sneak key held down or let go, whatever toggle sneak says (flying down, dismount).
    Descend(bool),
    /// Select hotbar slot `i`.
    Hotbar(usize),
    /// The pause button: what Escape does.
    Back,
    /// A quick tap on the world: attack what is there if it's a mob, else use. Where the finger
    /// was (the game aims there with tap interact, at the crosshair otherwise).
    Tap((f32, f32)),
}

/// What the game should do, from the touches in a menu (GUI pixels): the mouse's events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Menu {
    Move(f32, f32),
    /// The left (false) or right (true) button.
    Press(bool),
    Release(bool),
    /// Scroll lines, positive up (as a wheel turned away): fractions of one while a finger
    /// drags a list, so it follows smoothly.
    Wheel(f32),
    /// A shift-click there (an inventory's quick move to the other side).
    QuickMove(f32, f32),
}

#[derive(Clone, Copy, Debug)]
enum Role {
    Stick {
        origin: (f32, f32),
        at: (f32, f32),
        sprinting: bool,
    },
    World {
        start: (f32, f32),
        last: (f32, f32),
        since: Instant,
        wandered: bool,
        /// Holding: the mapping held down (`key.attack`, or `key.use` for a bow or food).
        holding: Option<&'static str>,
    },
    Button(Control),
    /// On the D-pad: the arrow under the finger now (it may slide between them).
    Arrow(Control),
    /// On the hotbar: sliding along it selects the slot under the finger (a quick swipe
    /// scrolls through them); a slide never drops.
    Slot {
        slot: usize,
        since: Instant,
        dropped: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    role: Role,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuMode {
    /// Down, not yet a tap, a drag or a scroll.
    Pending,
    /// Pressed: the mouse button is down and follows the finger.
    Drag,
    Scroll,
    /// Held on a button: the pointer hovers (its tooltip shows); lifting still clicks it,
    /// as an iOS button does after a long touch.
    Peek,
    /// Moved off where it landed on a button, not scrolling: the button stays pressed while the
    /// finger is on it (or close, [`BUTTON_SLACK`]), lets go when it leaves, takes it back when
    /// it returns, and clicks only when the finger lifts on it (iOS's touch-up-inside).
    Track,
}

/// GUI pixels around a button a finger may stray and still lift on it (iOS keeps a button
/// pressed a little way outside its edges).
pub const BUTTON_SLACK: f32 = 10.0;

#[derive(Clone, Copy, Debug)]
struct MenuFinger {
    id: u64,
    start: (f32, f32),
    at: (f32, f32),
    since: Instant,
    mode: MenuMode,
    /// The scroll swipe's leftover, under a line.
    carry: f32,
    /// A scroll bar's column the finger took hold of: the pointer stays on it while dragging.
    bar_x: Option<f32>,
    /// A slider's middle row the finger landed on: a sideways move drags it at once (no hold
    /// first), with the pointer kept on that row; an up-or-down one still scrolls the list.
    slider_y: Option<f32>,
    /// A slide drags with the button down from where the finger landed instead of scrolling
    /// (an inventory with a stack on the cursor: sliding over slots splits it between them).
    slide_drags: bool,
    /// Landed on this button (x, y, w, h): holding peeks instead of pressing (`MenuMode::Peek`),
    /// and lifting clicks only on it.
    button: Option<[f32; 4]>,
    /// The screen has a scroll bar: a mainly up-or-down move off a button scrolls the list
    /// (cancelling the button); elsewhere the button follows the finger instead.
    scrolls: bool,
    /// The swipe's speed (GUI pixels a second, smoothed) and its last move, for the fling.
    velocity: f32,
    moved_at: Instant,
}

/// A swipe that was let go moving: it keeps scrolling, slowing down.
#[derive(Clone, Copy, Debug)]
struct Fling {
    velocity: f32,
    carry: f32,
    last: Instant,
}

/// The fingers on the screen and what each is doing.
#[derive(Default)]
pub struct TouchControls {
    fingers: Vec<Finger>,
    /// Look movement since the game last took it (GUI pixels).
    look: (f32, f32),
    /// The D-pad: when forward was last pressed, and whether its double tap's sprint is on.
    forward_tapped: Option<Instant>,
    dpad_sprint: bool,
    /// The Sprint button was tapped: sprinting stays on (Bedrock's sprint button) until it is
    /// tapped again or the player stops moving. Holding it needed a second thumb on the stick's side.
    sprint_latched: bool,
    /// Double-Tap Sprint (the setting, set by the game each frame): the joystick pushed
    /// forward twice quickly sprints until it leaves forward.
    pub double_tap_sprint: bool,
    /// The joystick was last pointing forward; when it last stopped; its double push sprints.
    stick_forward: bool,
    stick_forward_ended: Option<Instant>,
    stick_double: bool,
    menu: Option<MenuFinger>,
    /// A second finger in a menu: (id, when it landed); a two-finger tap right-clicks.
    second: Option<(u64, Instant)>,
    /// Fingers that belong to neither mode any more.
    ignored: Vec<u64>,
    fling: Option<Fling>,
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

impl TouchControls {
    // ---- playing ----

    /// Forward (or a forward diagonal) is held on the D-pad: the diagonals show.
    pub fn diagonals(&self) -> bool {
        self.fingers
            .iter()
            .any(|f| matches!(f.role, Role::Arrow(c) if c.is_forward()))
    }

    /// A finger lands while playing.
    pub fn down(&mut self, layout: &Layout, id: u64, at: (f32, f32), now: Instant) -> Vec<Play> {
        let mut out = Vec::new();
        let role = if let Some(control) = layout.control_at(at, self.diagonals()) {
            match control.press() {
                Press::Move(..) => {
                    if control == Control::Forward {
                        // A double tap on forward sprints until forward is let go.
                        if self
                            .forward_tapped
                            .is_some_and(|t| now.duration_since(t) <= DOUBLE_TAP)
                            && !self.dpad_sprint
                        {
                            self.dpad_sprint = true;
                            out.push(Play::Action("key.sprint", true));
                        }
                        self.forward_tapped = Some(now);
                    }
                    Role::Arrow(control)
                }
                _ if control == Control::Sprint => {
                    self.sprint_latched = !self.sprint_latched;
                    // Already held by the stick's push or the D-pad: only the latch changes.
                    if !self.stick_sprinting() && !self.dpad_sprint {
                        out.push(Play::Action("key.sprint", self.sprint_latched));
                    }
                    Role::Button(control)
                }
                press => {
                    out.extend(Self::press(press, true));
                    Role::Button(control)
                }
            }
        } else if let Some(slot) = layout.hotbar_slot_at(at) {
            out.push(Play::Hotbar(slot));
            Role::Slot {
                slot,
                since: now,
                dropped: false,
            }
        } else if let Some(origin) = layout.grabs_stick(at)
            && !self.stick_held()
        {
            Role::Stick {
                origin,
                at,
                sprinting: false,
            }
        } else {
            Role::World {
                start: at,
                last: at,
                since: now,
                wandered: false,
                holding: None,
            }
        };
        let stick_forward = match role {
            Role::Stick { origin, at, .. } => Some(Self::stick_points_forward(origin, at, layout.stick_radius())),
            _ => None,
        };
        self.fingers.retain(|f| f.id != id);
        self.fingers.push(Finger { id, role });
        if let Some(forward) = stick_forward {
            out.extend(self.stick_forward_now(forward, now));
        }
        out
    }

    /// A finger moves while playing.
    pub fn moved(&mut self, layout: &Layout, id: u64, at: (f32, f32)) -> Vec<Play> {
        let mut out = Vec::new();
        let mut look = (0.0, 0.0);
        let diagonals = self.diagonals();
        let radius = layout.stick_radius();
        let latched = self.sprint_latched;
        let double = self.stick_double;
        let mut stick_forward = None;
        if let Some(finger) = self.fingers.iter_mut().find(|f| f.id == id) {
            match &mut finger.role {
                Role::Stick {
                    origin,
                    at: now_at,
                    sprinting,
                } => {
                    *now_at = at;
                    stick_forward = Some(Self::stick_points_forward(*origin, at, radius));
                    let sprint = Self::sprint_push(*origin, at, radius);
                    if sprint != *sprinting {
                        *sprinting = sprint;
                        // The latch (or a double push) keeps the key down whatever the push does.
                        if !latched && !double {
                            out.push(Play::Action("key.sprint", sprint));
                        }
                    }
                }
                Role::World {
                    start,
                    last,
                    wandered,
                    holding,
                    ..
                } => {
                    look = (at.0 - last.0, at.1 - last.1);
                    *last = at;
                    if holding.is_none() && distance(*start, at) > SLOP {
                        *wandered = true;
                    }
                }
                Role::Arrow(arrow) => {
                    // Sliding across the D-pad changes direction, as on Bedrock; off it, the
                    // finger keeps the last arrow.
                    if let Some(c) = layout.control_at(at, diagonals).filter(|c| c.is_arrow()) {
                        *arrow = c;
                    }
                }
                Role::Slot { slot, dropped, .. } => {
                    if let Some(under) = layout.hotbar_slot_at(at).filter(|s| s != slot) {
                        *slot = under;
                        *dropped = true;
                        out.push(Play::Hotbar(under));
                    }
                }
                Role::Button(_) => {}
            }
        }
        if let Some(forward) = stick_forward {
            out.extend(self.stick_forward_now(forward, Instant::now()));
        }
        out.extend(self.end_dpad_sprint());
        self.look.0 += look.0;
        self.look.1 += look.1;
        out
    }

    /// A finger lifts (or the system cancels it) while playing.
    pub fn up(&mut self, id: u64, now: Instant) -> Vec<Play> {
        let Some(i) = self.fingers.iter().position(|f| f.id == id) else {
            return Vec::new();
        };
        let finger = self.fingers.remove(i);
        let moving = matches!(finger.role, Role::Stick { .. } | Role::Arrow(_));
        let stick = matches!(finger.role, Role::Stick { .. });
        let mut out = match finger.role {
            // The latch, not the finger, holds the sprint.
            Role::Button(Control::Sprint) => Vec::new(),
            Role::Stick {
                sprinting: true, ..
            } if self.sprint_latched => Vec::new(),
            _ => Self::release(finger, Some(now)),
        };
        if stick {
            out.extend(self.stick_forward_now(false, now));
        }
        // Stopped moving: the latched sprint ends too.
        if moving && self.sprint_latched && !self.stick_held() && !self.moving_arrow() {
            self.sprint_latched = false;
            if !self.dpad_sprint {
                out.push(Play::Action("key.sprint", false));
            }
        }
        out.extend(self.end_dpad_sprint());
        out
    }

    /// A D-pad arrow is held.
    fn moving_arrow(&self) -> bool {
        self.fingers
            .iter()
            .any(|f| matches!(f.role, Role::Arrow(_)))
    }

    /// The stick is pushed past its ring.
    fn stick_sprinting(&self) -> bool {
        self.fingers.iter().any(|f| {
            matches!(
                f.role,
                Role::Stick {
                    sprinting: true,
                    ..
                }
            )
        })
    }

    /// The D-pad's sprint ends when forward is let go.
    fn end_dpad_sprint(&mut self) -> Option<Play> {
        (self.dpad_sprint && !self.diagonals()).then(|| {
            self.dpad_sprint = false;
            // A latched sprint keeps the key down.
            (!self.sprint_latched).then_some(Play::Action("key.sprint", false))
        })?
    }

    /// Once a frame while playing: holds turn into breaking (or using) and drops.
    pub fn frame(&mut self, layout: &Layout, now: Instant) -> Vec<Play> {
        let mut out = Vec::new();
        for finger in &mut self.fingers {
            match &mut finger.role {
                Role::World {
                    since,
                    wandered: false,
                    holding,
                    ..
                } if holding.is_none() && now.duration_since(*since) >= HOLD_TO_ATTACK => {
                    let action = if layout.context.hold_uses {
                        "key.use"
                    } else {
                        "key.attack"
                    };
                    *holding = Some(action);
                    out.push(Play::Action(action, true));
                }
                Role::Slot { since, dropped, .. }
                    if !*dropped && now.duration_since(*since) >= HOLD_TO_DROP =>
                {
                    *dropped = true;
                    out.push(Play::Action("key.drop", true));
                    out.push(Play::Action("key.drop", false));
                }
                _ => {}
            }
        }
        out
    }

    /// The joystick or the D-pad as a move vector (-1..1, up positive, as a controller's left
    /// stick), while a finger holds one.
    pub fn move_vector(&self, layout: &Layout) -> Option<[f32; 2]> {
        let radius = layout.stick_radius();
        let mut arrows: Option<[f32; 2]> = None;
        for f in &self.fingers {
            match f.role {
                Role::Stick { origin, at, .. } => {
                    let (dx, dy) = (at.0 - origin.0, at.1 - origin.1);
                    let length = (dx * dx + dy * dy).sqrt();
                    if length < 2.0 {
                        return Some([0.0, 0.0]);
                    }
                    let scale = (length / radius).min(1.0) / length;
                    return Some([dx * scale, -dy * scale]);
                }
                Role::Arrow(c) => {
                    if let Press::Move(x, y) = c.press() {
                        let v = arrows.get_or_insert([0.0, 0.0]);
                        v[0] += x;
                        v[1] += y;
                    }
                }
                _ => {}
            }
        }
        arrows.map(|[x, y]| {
            let length = (x * x + y * y).sqrt();
            if length > 1.0 {
                [x / length, y / length]
            } else {
                [x, y]
            }
        })
    }

    /// The joystick's centre and knob while held (GUI pixels), and whether it sprints.
    pub fn stick(&self, layout: &Layout) -> Option<((f32, f32), (f32, f32), bool)> {
        let radius = layout.stick_radius();
        self.fingers.iter().find_map(|f| match f.role {
            Role::Stick {
                origin,
                at,
                sprinting,
            } => {
                let (dx, dy) = (at.0 - origin.0, at.1 - origin.1);
                let length = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
                let k = length.min(radius) / length;
                Some((origin, (origin.0 + dx * k, origin.1 + dy * k), sprinting))
            }
            _ => None,
        })
    }

    /// A finger holds this button (or arrow) now, to draw it pressed.
    pub fn held(&self, control: Control) -> bool {
        self.fingers.iter().any(|f| match f.role {
            Role::Button(c) | Role::Arrow(c) => c == control,
            _ => false,
        })
    }

    /// Sprinting from the joystick's push or the D-pad's double tap.
    pub fn sprinting(&self) -> bool {
        self.sprint_latched
            || self.dpad_sprint
            || self.stick_double
            || self.fingers.iter().any(|f| {
                matches!(
                    f.role,
                    Role::Stick {
                        sprinting: true,
                        ..
                    }
                )
            })
    }

    /// Where the finger aims on the world (tap interact): the first finger on the world.
    pub fn aim_point(&self, layout: &Layout) -> Option<(f32, f32)> {
        if !layout.config.scheme.taps_aim() {
            return None;
        }
        self.fingers.iter().find_map(|f| match f.role {
            Role::World { last, .. } => Some(last),
            _ => None,
        })
    }

    /// The look movement since the last call (GUI pixels; right and down positive).
    pub fn take_look(&mut self) -> (f32, f32) {
        std::mem::take(&mut self.look)
    }

    fn stick_held(&self) -> bool {
        self.fingers
            .iter()
            .any(|f| matches!(f.role, Role::Stick { .. }))
    }

    /// The joystick points forward: pushed at least half way, within 45° of straight ahead.
    fn stick_points_forward(origin: (f32, f32), at: (f32, f32), radius: f32) -> bool {
        let (dx, dy) = (at.0 - origin.0, at.1 - origin.1);
        -dy > radius * 0.5 && -dy > dx.abs()
    }

    /// Double-Tap Sprint: the stick turned to forward (or away from it) at `now`.
    fn stick_forward_now(&mut self, forward: bool, now: Instant) -> Option<Play> {
        if forward == self.stick_forward {
            return None;
        }
        self.stick_forward = forward;
        let others = self.sprint_latched || self.stick_sprinting() || self.dpad_sprint;
        if !forward {
            self.stick_forward_ended = Some(now);
            if std::mem::take(&mut self.stick_double) && !others {
                return Some(Play::Action("key.sprint", false));
            }
            return None;
        }
        let quick = self
            .stick_forward_ended
            .is_some_and(|t| now.duration_since(t) <= DOUBLE_TAP);
        if self.double_tap_sprint && quick && !self.stick_double {
            self.stick_double = true;
            return (!others).then_some(Play::Action("key.sprint", true));
        }
        None
    }

    fn sprint_push(origin: (f32, f32), at: (f32, f32), radius: f32) -> bool {
        let (dx, dy) = (at.0 - origin.0, at.1 - origin.1);
        // Past the ring, and within 45° of straight ahead.
        (dx * dx + dy * dy).sqrt() > radius * SPRINT_PUSH && -dy > dx.abs()
    }

    fn press(press: Press, down: bool) -> Vec<Play> {
        match press {
            Press::Hold(action) => vec![Play::Action(action, down)],
            Press::Once(action) if down => {
                vec![Play::Action(action, true), Play::Action(action, false)]
            }
            Press::Descend => vec![Play::Descend(down)],
            Press::Back if down => vec![Play::Back],
            _ => Vec::new(),
        }
    }

    fn release(finger: Finger, now: Option<Instant>) -> Vec<Play> {
        match finger.role {
            Role::Stick { sprinting, .. } if sprinting => vec![Play::Action("key.sprint", false)],
            Role::World {
                holding: Some(action),
                ..
            } => vec![Play::Action(action, false)],
            Role::World {
                since,
                wandered: false,
                last,
                ..
            } if now.is_some_and(|now| now.duration_since(since) < TAP) => vec![Play::Tap(last)],
            Role::Button(control) => Self::press(control.press(), false),
            _ => Vec::new(),
        }
    }

    /// Everything the fingers hold goes up (a screen opened, the window lost focus, the
    /// controls were turned off). The fingers still down are ignored until they lift.
    pub fn release_all(&mut self) -> Vec<Play> {
        let mut out = Vec::new();
        for finger in std::mem::take(&mut self.fingers) {
            out.extend(Self::release(finger, None));
            self.ignored.push(finger.id);
        }
        let latched = std::mem::take(&mut self.sprint_latched);
        let double = std::mem::take(&mut self.stick_double);
        self.stick_forward = false;
        if std::mem::take(&mut self.dpad_sprint) || latched || double {
            out.push(Play::Action("key.sprint", false));
        }
        self.look = (0.0, 0.0);
        out
    }

    // ---- menus ----

    /// A finger lands in a menu.
    /// A finger lands in a menu. `bar`: the column (x) of a scroll bar under it, which it takes
    /// hold of at once, as the mouse pressing it (a swipe there would scroll the other way).
    pub fn menu_down(
        &mut self,
        id: u64,
        at: (f32, f32),
        now: Instant,
        bar: Option<f32>,
    ) -> Vec<Menu> {
        if self.ignored.contains(&id) {
            return Vec::new();
        }
        match self.menu {
            None => {
                // A finger on the list stops a fling.
                self.fling = None;
                self.menu = Some(MenuFinger {
                    id,
                    start: at,
                    at,
                    since: now,
                    mode: if bar.is_some() {
                        MenuMode::Drag
                    } else {
                        MenuMode::Pending
                    },
                    carry: 0.0,
                    bar_x: bar,
                    slider_y: None,
                    slide_drags: false,
                    button: None,
                    scrolls: false,
                    velocity: 0.0,
                    moved_at: now,
                });
                match bar {
                    Some(x) => vec![Menu::Move(x, at.1), Menu::Press(false)],
                    // The pointer goes there at once, so the screen shows what is under it.
                    None => vec![Menu::Move(at.0, at.1)],
                }
            }
            Some(_) if self.second.is_none() => {
                self.second = Some((id, now));
                Vec::new()
            }
            Some(_) => Vec::new(),
        }
    }

    /// The menu finger `id` just landed on a slider whose middle row is `y` (GUI px).
    pub fn menu_on_slider(&mut self, id: u64, y: f32) {
        if let Some(finger) = self
            .menu
            .as_mut()
            .filter(|f| f.id == id && f.bar_x.is_none())
        {
            finger.slider_y = Some(y);
        }
    }

    /// The menu finger `id` just landed where a slide should drag rather than scroll (an
    /// inventory while a stack is carried): a tap still clicks, a two-finger tap still
    /// right-clicks, and a slide presses where it landed and drags over the slots, as the mouse
    /// splits a stack evenly.
    pub fn menu_slide_drags(&mut self, id: u64) {
        if let Some(finger) = self
            .menu
            .as_mut()
            .filter(|f| f.id == id && f.bar_x.is_none())
        {
            finger.slide_drags = true;
        }
    }

    /// The menu finger `id` just landed on the button `rect` (x, y, w, h), on a screen that
    /// `scrolls` or not. It behaves as an iOS button: pressed while the finger is on it, a hold
    /// shows its tooltip, sliding off lets go and back on takes it again, and it clicks when the
    /// finger lifts on it. On a scrolling screen an up-or-down swipe scrolls instead.
    pub fn menu_on_button(&mut self, id: u64, rect: [f32; 4], scrolls: bool) {
        if let Some(finger) = self
            .menu
            .as_mut()
            .filter(|f| f.id == id && f.bar_x.is_none() && f.slider_y.is_none() && !f.slide_drags)
        {
            finger.button = Some(rect);
            finger.scrolls = scrolls;
        }
    }

    pub fn menu_moved(&mut self, id: u64, at: (f32, f32), now: Instant) -> Vec<Menu> {
        let Some(finger) = self.menu.as_mut().filter(|f| f.id == id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let dy = at.1 - finger.at.1;
        finger.at = at;
        let dt = now.duration_since(finger.moved_at).as_secs_f32();
        if dt > 0.0 {
            // Smoothed over the last few moves.
            let k = (dt / 0.05).min(1.0);
            finger.velocity += (dy / dt - finger.velocity) * k;
        }
        finger.moved_at = now;
        if finger.mode == MenuMode::Pending
            && let Some(row) = finger.slider_y
            && distance(finger.start, at) > SLOP
            && (at.0 - finger.start.0).abs() >= (at.1 - finger.start.1).abs()
        {
            // Sideways on a slider: take hold of it where the finger landed, then follow.
            out.push(Menu::Move(finger.start.0, row));
            out.push(Menu::Press(false));
            finger.mode = MenuMode::Drag;
        }
        if finger.mode == MenuMode::Pending
            && finger.slide_drags
            && self.second.is_none()
            && distance(finger.start, at) > SLOP
        {
            // A slide over an inventory: the button goes down where the finger landed.
            out.push(Menu::Move(finger.start.0, finger.start.1));
            out.push(Menu::Press(false));
            finger.mode = MenuMode::Drag;
        }
        if matches!(finger.mode, MenuMode::Pending | MenuMode::Peek)
            && finger.button.is_some()
            && distance(finger.start, at) > SLOP
        {
            // Off a button: an up-or-down swipe on a list scrolls it (the press is cancelled,
            // as in an iOS scroll view); anything else keeps the button, which follows the
            // finger on and off.
            let (mx, my) = ((at.0 - finger.start.0).abs(), (at.1 - finger.start.1).abs());
            if finger.scrolls && my >= mx {
                finger.mode = MenuMode::Scroll;
                finger.carry = at.1 - finger.start.1 - dy;
                out.push(Menu::Move(-10_000.0, -10_000.0));
            } else {
                finger.mode = MenuMode::Track;
            }
        }
        if finger.mode == MenuMode::Pending && distance(finger.start, at) > SLOP {
            // Moved before it was held long enough to press: a swipe scrolls. (A late enough
            // move was already pressed by `menu_frame` and drags instead.)
            finger.mode = if now.duration_since(finger.since) < HOLD_TO_PRESS {
                MenuMode::Scroll
            } else {
                out.push(Menu::Press(false));
                MenuMode::Drag
            };
            if finger.mode == MenuMode::Scroll {
                finger.carry = at.1 - finger.start.1 - dy;
            }
        }
        match finger.mode {
            MenuMode::Drag => out.push(Menu::Move(
                finger.bar_x.unwrap_or(at.0),
                finger.slider_y.unwrap_or(at.1),
            )),
            MenuMode::Peek => {}
            MenuMode::Track => {
                // The pointer shows the button pressed while the finger is on it (or close),
                // and leaves it while the finger is away.
                let (x, y) = finger.button.and_then(|r| on_rect(r, at)).unwrap_or(at);
                out.push(Menu::Move(x, y));
            }
            MenuMode::Scroll => {
                // Smooth: the list follows the finger by fractions of a line (the game rounds
                // for screens that only step whole lines).
                finger.carry += dy;
                if finger.carry != 0.0 {
                    out.push(Menu::Wheel(finger.carry / SCROLL_PIXELS));
                    finger.carry = 0.0;
                }
            }
            MenuMode::Pending => {}
        }
        out
    }

    pub fn menu_up(&mut self, id: u64, now: Instant, cancelled: bool) -> Vec<Menu> {
        if let Some(i) = self.ignored.iter().position(|&f| f == id) {
            self.ignored.remove(i);
            return Vec::new();
        }
        if let Some((second, since)) = self.second
            && second == id
        {
            self.second = None;
            // Both fingers down briefly and the first didn't move: a right click where it is.
            if !cancelled
                && now.duration_since(since) < TAP
                && let Some(first) = self.menu.as_mut()
                && first.mode == MenuMode::Pending
            {
                first.mode = MenuMode::Scroll;
                first.carry = 0.0;
                return vec![
                    Menu::Move(first.at.0, first.at.1),
                    Menu::Press(true),
                    Menu::Release(true),
                ];
            }
            return Vec::new();
        }
        let Some(finger) = self.menu.filter(|f| f.id == id) else {
            return Vec::new();
        };
        self.menu = None;
        match finger.mode {
            MenuMode::Pending if !cancelled => vec![
                Menu::Move(finger.at.0, finger.at.1),
                Menu::Press(false),
                Menu::Release(false),
            ],
            MenuMode::Drag => vec![Menu::Release(false)],
            // Lifted on its button (or close): it clicks there; off it, nothing, and the
            // pointer leaves with the finger so no tooltip stays.
            MenuMode::Peek | MenuMode::Track if !cancelled => {
                match finger.button.and_then(|r| on_rect(r, finger.at)) {
                    Some((x, y)) => vec![
                        Menu::Move(x, y),
                        Menu::Press(false),
                        Menu::Release(false),
                        Menu::Move(-10_000.0, -10_000.0),
                    ],
                    None => vec![Menu::Move(-10_000.0, -10_000.0)],
                }
            }
            MenuMode::Peek | MenuMode::Track => vec![Menu::Move(-10_000.0, -10_000.0)],
            MenuMode::Scroll => {
                // Let go while still moving: it carries on (not after the finger stopped).
                let still = now.duration_since(finger.moved_at) > Duration::from_millis(80);
                if !cancelled && !still && finger.velocity.abs() > FLING_START {
                    self.fling = Some(Fling {
                        velocity: finger.velocity,
                        carry: finger.carry,
                        last: now,
                    });
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Once a frame in a menu: a finger held still long enough presses, and a fling scrolls on.
    pub fn menu_frame(&mut self, now: Instant) -> Vec<Menu> {
        if let Some(fling) = self.fling.as_mut() {
            let dt = now.duration_since(fling.last).as_secs_f32().min(0.1);
            fling.last = now;
            fling.carry += fling.velocity * dt;
            fling.velocity *= (-FLING_FRICTION * dt).exp();
            let lines = fling.carry / SCROLL_PIXELS;
            fling.carry = 0.0;
            if fling.velocity.abs() < FLING_STOP {
                self.fling = None;
            }
            if lines != 0.0 {
                return vec![Menu::Wheel(lines)];
            }
        }
        if self.second.is_some() {
            return Vec::new();
        }
        match self.menu.as_mut() {
            Some(f)
                if f.mode == MenuMode::Pending
                    && f.button.is_some()
                    && now.duration_since(f.since) >= HOLD_TO_PRESS =>
            {
                f.mode = MenuMode::Peek;
                vec![Menu::Move(f.at.0, f.at.1)]
            }
            Some(f)
                if f.mode == MenuMode::Pending && now.duration_since(f.since) >= HOLD_TO_PRESS =>
            {
                f.mode = MenuMode::Drag;
                vec![Menu::Move(f.at.0, f.at.1), Menu::Press(false)]
            }
            _ => Vec::new(),
        }
    }

    /// The menu's finger lets go of what it holds (a menu closed under it); it and any second
    /// finger are ignored until they lift.
    pub fn menu_release_all(&mut self) -> Vec<Menu> {
        self.fling = None;
        let mut out = Vec::new();
        if let Some(f) = self.menu.take() {
            if f.mode == MenuMode::Drag {
                out.push(Menu::Release(false));
            }
            self.ignored.push(f.id);
        }
        if let Some((id, _)) = self.second.take() {
            self.ignored.push(id);
        }
        out
    }

    /// Leave finger `id` alone until it lifts (it did something of its own, such as opening
    /// the chat).
    pub fn ignore(&mut self, id: u64) {
        if !self.ignored.contains(&id) {
            self.ignored.push(id);
        }
    }

    /// A finger left over from the other mode, still down.
    pub fn is_ignored(&self, id: u64) -> bool {
        self.ignored.contains(&id)
    }

    /// Forget a finger that lifted (any mode).
    pub fn forget(&mut self, id: u64) {
        self.ignored.retain(|&f| f != id);
    }

    /// Fingers are down while playing.
    pub fn playing_fingers(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// A finger is down in a menu.
    pub fn menu_fingers(&self) -> bool {
        self.menu.is_some() || self.second.is_some()
    }
}

/// Where a finger at `at` presses the button `rect`: the nearest point inside it, if the
/// finger is on it or within [`BUTTON_SLACK`] of it.
fn on_rect([x, y, w, h]: [f32; 4], at: (f32, f32)) -> Option<(f32, f32)> {
    let near = at.0 >= x - BUTTON_SLACK
        && at.0 < x + w + BUTTON_SLACK
        && at.1 >= y - BUTTON_SLACK
        && at.1 < y + h + BUTTON_SLACK;
    near.then(|| (at.0.clamp(x + 1.0, x + w - 1.0), at.1.clamp(y + 1.0, y + h - 1.0)))
}

/// Held still this long on an inventory slot: half the stack picked up (a right click), or with
/// a stack carried, one item put down (and a slide then puts one in each slot, as the right
/// mouse button's drag).
pub const HOLD_TO_SPLIT: Duration = Duration::from_millis(350);

/// Where an inventory finger landed, as the game sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotTouch {
    pub slot: usize,
    /// A stack was on the cursor.
    pub carrying: bool,
    /// The slot held something.
    pub has_item: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SlotMode {
    /// Down, not yet a tap, a drag or a hold.
    Pending,
    /// Carrying the stack it picked up from its slot to another (drag and drop).
    Moving,
    /// A carried stack spread over the slots with the button down (the mouse's drag: the left
    /// button evenly, the right one an item each).
    Spreading { right: bool },
    /// Held still: half the stack picked up; a slide to another slot puts it there.
    Held,
    /// Lifting does nothing more.
    Done,
}

#[derive(Clone, Copy, Debug)]
struct SlotFinger {
    id: u64,
    touch: SlotTouch,
    start: (f32, f32),
    at: (f32, f32),
    since: Instant,
    mode: SlotMode,
}

/// A finger on an inventory's slots, made for touch (where the mouse's gestures are clumsy):
/// - tap: a click (pick up, put down, swap);
/// - double tap: the stack the first tap picked up goes back and quick-moves (shift-click) to
///   the other side;
/// - slide from a stack: drag and drop it to the slot it is let go over (back where it was if
///   that is no slot);
/// - hold: half the stack (a right click), then a slide puts it in another slot;
/// - with a stack carried, slide: spread it evenly; hold, then slide: one item in each slot;
/// - a second finger's tap: a right click where the first is.
#[derive(Clone, Debug, Default)]
pub struct InventoryTouch {
    finger: Option<SlotFinger>,
    second: Option<(u64, Instant)>,
    /// The last tap that picked a stack up: its slot and when.
    picked: Option<(usize, Instant)>,
}

fn click((x, y): (f32, f32), right: bool) -> Vec<Menu> {
    vec![Menu::Move(x, y), Menu::Press(right), Menu::Release(right)]
}

impl InventoryTouch {
    /// A finger is down on the slots (or a second one beside it).
    pub fn active(&self) -> bool {
        self.finger.is_some() || self.second.is_some()
    }

    /// Finger `id` is one of these.
    pub fn owns(&self, id: u64) -> bool {
        self.finger.is_some_and(|f| f.id == id) || self.second.is_some_and(|(s, _)| s == id)
    }

    /// The carried stack follows a finger here (drawn above it, so it can be seen).
    pub fn dragging(&self) -> bool {
        self.finger.is_some_and(|f| f.mode != SlotMode::Pending)
    }

    /// A finger lands on slot `touch.slot` (or, with one down already, a second finger).
    pub fn down(&mut self, id: u64, at: (f32, f32), now: Instant, touch: SlotTouch) -> Vec<Menu> {
        if self.finger.is_some() {
            if self.second.is_none() {
                self.second = Some((id, now));
            }
            return Vec::new();
        }
        self.finger = Some(SlotFinger {
            id,
            touch,
            start: at,
            at,
            since: now,
            mode: SlotMode::Pending,
        });
        vec![Menu::Move(at.0, at.1)]
    }

    pub fn moved(&mut self, id: u64, at: (f32, f32)) -> Vec<Menu> {
        let second = self.second.is_some();
        let Some(f) = self.finger.as_mut().filter(|f| f.id == id) else {
            return Vec::new();
        };
        f.at = at;
        let mut out = Vec::new();
        if f.mode == SlotMode::Pending {
            if second || distance(f.start, at) <= SLOP {
                return out;
            }
            f.mode = if f.touch.carrying {
                out.push(Menu::Move(f.start.0, f.start.1));
                out.push(Menu::Press(false));
                SlotMode::Spreading { right: false }
            } else if f.touch.has_item {
                out.extend(click(f.start, false));
                SlotMode::Moving
            } else {
                SlotMode::Done
            };
        }
        out.push(Menu::Move(at.0, at.1));
        out
    }

    /// A finger lifts; `under`: the slot under it now.
    pub fn up(
        &mut self,
        id: u64,
        now: Instant,
        under: Option<usize>,
        cancelled: bool,
    ) -> Vec<Menu> {
        if let Some((second, since)) = self.second
            && second == id
        {
            self.second = None;
            if let Some(f) = self.finger.as_mut()
                && !cancelled
                && f.mode == SlotMode::Pending
                && now.duration_since(since) < TAP
            {
                f.mode = SlotMode::Done;
                return click(f.at, true);
            }
            return Vec::new();
        }
        let Some(f) = self.finger.filter(|f| f.id == id) else {
            return Vec::new();
        };
        self.finger = None;
        match f.mode {
            SlotMode::Spreading { right } => vec![Menu::Release(right)],
            // Let go over no slot (or cancelled): the stack goes back.
            SlotMode::Moving if cancelled || under.is_none() => click(f.start, false),
            SlotMode::Moving => click(f.at, false),
            _ if cancelled => Vec::new(),
            SlotMode::Pending => {
                let double = self.picked.is_some_and(|(slot, at)| {
                    slot == f.touch.slot && now.duration_since(at) <= DOUBLE_TAP
                });
                if double && f.touch.carrying {
                    self.picked = None;
                    let mut out = click(f.at, false);
                    out.push(Menu::QuickMove(f.at.0, f.at.1));
                    out
                } else {
                    self.picked =
                        (!f.touch.carrying && f.touch.has_item).then_some((f.touch.slot, now));
                    click(f.at, false)
                }
            }
            SlotMode::Held => match under {
                Some(slot) if slot != f.touch.slot => click(f.at, false),
                _ => Vec::new(),
            },
            SlotMode::Done => Vec::new(),
        }
    }

    /// Once a frame: a finger held still long enough splits.
    pub fn frame(&mut self, now: Instant) -> Vec<Menu> {
        if self.second.is_some() {
            return Vec::new();
        }
        let Some(f) = self.finger.as_mut().filter(|f| {
            f.mode == SlotMode::Pending && now.duration_since(f.since) >= HOLD_TO_SPLIT
        }) else {
            return Vec::new();
        };
        if f.touch.carrying {
            f.mode = SlotMode::Spreading { right: true };
            vec![Menu::Move(f.start.0, f.start.1), Menu::Press(true)]
        } else if f.touch.has_item {
            f.mode = SlotMode::Held;
            click(f.start, true)
        } else {
            f.mode = SlotMode::Done;
            Vec::new()
        }
    }

    /// The screen closed under the fingers: whatever is held lets go.
    pub fn release_all(&mut self) -> Vec<Menu> {
        self.second = None;
        match self.finger.take().map(|f| f.mode) {
            Some(SlotMode::Spreading { right }) => vec![Menu::Release(right)],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_crosshair_comes_on_on_servers_by_default() {
        let m = CrosshairMode::default();
        assert_eq!(m.scheme(Scheme::Joystick, true), Scheme::Crosshair);
        assert_eq!(m.scheme(Scheme::Joystick, false), Scheme::Joystick);
        assert_eq!(m.scheme(Scheme::DPad, true), Scheme::Crosshair);
        assert_eq!(
            CrosshairMode::Always.scheme(Scheme::DPad, false),
            Scheme::Crosshair
        );
        assert_eq!(
            CrosshairMode::Scheme.scheme(Scheme::Joystick, true),
            Scheme::Joystick
        );
        for m in CrosshairMode::ALL {
            assert_eq!(CrosshairMode::parse(m.name()), m);
        }
    }

    use super::*;

    #[test]
    fn the_sprint_button_overlaps_nothing_and_sprints() {
        let overlap = |a: &Area, b: &Area| {
            a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
        };
        // A phone's GUI at a few scales and every button size.
        for (w, h) in [(560.0, 280.0), (694.0, 321.0), (463.0, 214.0)] {
            for scheme in Scheme::ALL {
                for size in [0.0, 0.5, 1.0] {
                    let l = Layout::new(
                        w,
                        h,
                        Config {
                            scheme,
                            size,
                            ..Config::default()
                        },
                        Context::default(),
                    );
                    let controls = l.controls(true);
                    let sprint = controls
                        .iter()
                        .find(|(c, _)| *c == Control::Sprint)
                        .map(|(_, a)| *a)
                        .expect("a sprint button");
                    assert!(
                        sprint.x >= 0.0 && sprint.y >= 0.0,
                        "{scheme:?} {size} {w}x{h}"
                    );
                    for (c, a) in &controls {
                        assert!(
                            *c == Control::Sprint || !overlap(&sprint, a),
                            "{scheme:?} {size} {w}x{h}: sprint over {c:?}"
                        );
                    }
                    for i in 0..9 {
                        assert!(!overlap(&sprint, &l.slot(i)));
                    }
                    if scheme != Scheme::DPad {
                        // Not where the fixed joystick takes the thumb.
                        assert!(l.grabs_stick(sprint.center()).is_none());
                    }
                }
            }
        }
        let l = layout(Scheme::Joystick);
        let at = l
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Sprint)
            .unwrap()
            .1
            .center();
        let mut t = TouchControls::default();
        let now = Instant::now();
        // A tap turns sprinting on and it stays on after the finger lifts (Bedrock's button)…
        assert_eq!(
            t.down(&l, 1, at, now),
            vec![Play::Action("key.sprint", true)]
        );
        assert!(t.up(1, now).is_empty());
        assert!(t.sprinting());
        // …the stick pushed and eased back keeps it…
        let (cx, cy) = l.stick_home();
        let r = l.stick_radius();
        assert!(t.down(&l, 2, (cx, cy), now).is_empty());
        assert!(t.moved(&l, 2, (cx, cy - r * 2.0)).is_empty());
        assert!(t.moved(&l, 2, (cx, cy - r * 0.5)).is_empty());
        // …and letting go of the stick (stopping) ends it.
        assert_eq!(t.up(2, now), vec![Play::Action("key.sprint", false)]);
        assert!(!t.sprinting());
        // A second tap turns it off again.
        t.down(&l, 3, at, now);
        t.up(3, now);
        assert_eq!(
            t.down(&l, 4, at, now),
            vec![Play::Action("key.sprint", false)]
        );
        assert!(!t.sprinting());
    }

    #[test]
    fn sliding_sideways_on_a_slider_drags_it_at_once() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (100.0, 52.0), now, None);
        t.menu_on_slider(1, 50.0);
        // Straight away (no hold), sideways with a little wobble: pressed where it landed,
        // then the pointer follows along the slider's row.
        assert_eq!(
            t.menu_moved(1, (110.0, 55.0), now),
            vec![
                Menu::Move(100.0, 50.0),
                Menu::Press(false),
                Menu::Move(110.0, 50.0)
            ]
        );
        assert_eq!(
            t.menu_moved(1, (140.0, 70.0), now),
            vec![Menu::Move(140.0, 50.0)]
        );
        assert_eq!(t.menu_up(1, now, false), vec![Menu::Release(false)]);
    }

    #[test]
    fn swiping_up_from_a_slider_still_scrolls() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (100.0, 52.0), now, None);
        t.menu_on_slider(1, 50.0);
        let out = t.menu_moved(1, (102.0, 80.0), now);
        assert!(out.iter().all(|m| matches!(m, Menu::Wheel(_))), "{out:?}");
        assert!(!out.is_empty());
    }

    #[test]
    fn a_finger_on_a_scroll_bar_holds_it_and_stays_on_its_column() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        assert_eq!(
            t.menu_down(1, (300.0, 50.0), now, Some(303.0)),
            vec![Menu::Move(303.0, 50.0), Menu::Press(false)]
        );
        // Moving at once drags the bar (no swipe scroll), on the bar's column.
        assert_eq!(
            t.menu_moved(1, (296.0, 90.0), ms(now, 20)),
            vec![Menu::Move(303.0, 90.0)]
        );
        assert_eq!(t.menu_up(1, ms(now, 40), false), vec![Menu::Release(false)]);
    }

    #[test]
    fn a_quick_swipe_flings_and_slows_down_and_a_finger_stops_it() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (100.0, 200.0), now, None);
        let mut y = 200.0;
        for i in 1..=5 {
            y -= 20.0;
            t.menu_moved(1, (100.0, y), ms(now, 10 * i));
        }
        assert!(t.menu_up(1, ms(now, 55), false).is_empty());
        // It keeps scrolling the same way as the swipe (up: the wheel turned towards the player).
        let mut lines = 0.0;
        for i in 1..=10 {
            for m in t.menu_frame(ms(now, 55 + 16 * i)) {
                if let Menu::Wheel(n) = m {
                    assert!(n < 0.0);
                    lines += n;
                }
            }
        }
        assert!(lines < 0.0);
        // A finger landing stops it.
        t.menu_down(2, (100.0, 100.0), ms(now, 300), None);
        assert!(
            !t.menu_frame(ms(now, 316))
                .iter()
                .any(|m| matches!(m, Menu::Wheel(_)))
        );
        // A slow drag that stopped before lifting doesn't fling.
        let mut t = TouchControls::default();
        t.menu_down(1, (100.0, 200.0), now, None);
        t.menu_moved(1, (100.0, 150.0), ms(now, 50));
        t.menu_up(1, ms(now, 400), false);
        assert!(t.menu_frame(ms(now, 416)).is_empty());
    }

    fn layout(scheme: Scheme) -> Layout {
        Layout::new(
            560.0,
            280.0,
            Config {
                scheme,
                ..Config::default()
            },
            Context::default(),
        )
    }

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }

    fn apart(a: &Area, b: &Area) -> bool {
        a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
    }

    fn at(l: &Layout, c: Control, diagonals: bool) -> (f32, f32) {
        l.controls(diagonals)
            .into_iter()
            .find(|x| x.0 == c)
            .unwrap_or_else(|| panic!("{c:?} not shown"))
            .1
            .center()
    }

    #[test]
    fn buttons_stay_on_screen_and_apart_in_every_layout() {
        let contexts = [
            Context::default(),
            Context {
                flying: true,
                ..Context::default()
            },
            Context {
                riding: true,
                ..Context::default()
            },
        ];
        for (w, h) in [
            (560.0, 280.0),
            (320.0, 240.0),
            (854.0, 480.0),
            (427.0, 240.0),
        ] {
            for scheme in Scheme::ALL {
                for size in [0.0, 0.5, 1.0] {
                    for swap in [false, true] {
                        for context in contexts {
                            let config = Config {
                                scheme,
                                size,
                                swap_jump_sneak: swap,
                                floating_stick: false,
                                layouts: Layouts::default(),
                            };
                            let l = Layout::new(w, h, config, context);
                            let all = l.controls(true);
                            let label = format!("{w}x{h} {config:?} {context:?}");
                            for (i, (c, a)) in all.iter().enumerate() {
                                assert!(a.x >= 0.0 && a.y >= 0.0, "{label}: {c:?} {a:?}");
                                assert!(
                                    a.x + a.w <= w && a.y + a.h <= h,
                                    "{label}: {c:?} {a:?} off screen"
                                );
                                for (d, b) in &all[i + 1..] {
                                    assert!(
                                        apart(a, b),
                                        "{label}: {c:?} {a:?} overlaps {d:?} {b:?}"
                                    );
                                }
                                for s in 0..9 {
                                    assert!(apart(a, &l.slot(s)), "{label}: {c:?} covers slot {s}");
                                }
                            }
                            if scheme != Scheme::DPad {
                                let (cx, cy) = l.stick_home();
                                let r = l.stick_radius();
                                let stick = Area {
                                    x: cx - r,
                                    y: cy - r,
                                    w: 2.0 * r,
                                    h: 2.0 * r,
                                };
                                for (c, a) in &all {
                                    assert!(apart(a, &stick), "{label}: {c:?} under the joystick");
                                }
                                for s in 0..9 {
                                    assert!(
                                        apart(&stick, &l.slot(s)),
                                        "{label}: joystick on slot {s}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_context_changes_the_thumb_buttons_like_bedrock() {
        let shown =
            |l: &Layout| -> Vec<Control> { l.controls(false).into_iter().map(|c| c.0).collect() };
        let mut l = layout(Scheme::Joystick);
        assert!(shown(&l).contains(&Control::Jump) && shown(&l).contains(&Control::Sneak));
        l.context.flying = true;
        let s = shown(&l);
        assert!(s.contains(&Control::Up) && s.contains(&Control::Down));
        assert!(!s.contains(&Control::Jump) && !s.contains(&Control::Sneak));
        assert!(at(&l, Control::Up, false).1 < at(&l, Control::Down, false).1);
        l.context.flying = false;
        l.context.riding = true;
        assert!(shown(&l).contains(&Control::Dismount));
        // Swapping puts Sneak in the corner.
        let mut l = layout(Scheme::Joystick);
        assert!(at(&l, Control::Jump, false).0 > at(&l, Control::Sneak, false).0);
        l.config.swap_jump_sneak = true;
        assert!(at(&l, Control::Jump, false).0 < at(&l, Control::Sneak, false).0);
        // The crosshair scheme adds Attack and Use; the others don't.
        assert!(shown(&layout(Scheme::Crosshair)).contains(&Control::Attack));
        assert!(!shown(&layout(Scheme::Joystick)).contains(&Control::Use));
    }

    #[test]
    fn the_fixed_joystick_stays_put_and_the_floating_one_follows_the_thumb() {
        let l = layout(Scheme::Joystick);
        let home = l.stick_home();
        let mut t = TouchControls::default();
        let now = Instant::now();
        // A thumb a little off the centre takes the stick there: the knob leans that way.
        t.down(&l, 1, (home.0 + 10.0, home.1), now);
        let [x, y] = t.move_vector(&l).unwrap();
        assert!(x > 0.3 && y.abs() < 1e-6);
        t.up(1, now);
        // Far away: not the stick, it looks.
        t.down(&l, 2, (home.0 + 150.0, home.1), now);
        assert_eq!(t.move_vector(&l), None);
        t.up(2, now);

        let mut f = l;
        f.config.floating_stick = true;
        t.down(&f, 3, (150.0, 200.0), now);
        assert_eq!(t.move_vector(&f), Some([0.0, 0.0]));
        assert_eq!(t.stick(&f).unwrap().0, (150.0, 200.0));
    }

    #[test]
    fn pushing_past_the_ring_sprints() {
        let l = layout(Scheme::Joystick);
        let (cx, cy) = l.stick_home();
        let r = l.stick_radius();
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.down(&l, 1, (cx, cy), now);
        t.moved(&l, 1, (cx, cy - r / 2.0));
        let [x, y] = t.move_vector(&l).unwrap();
        assert!(x.abs() < 1e-6 && (y - 0.5).abs() < 1e-6);
        assert_eq!(
            t.moved(&l, 1, (cx, cy - r * 2.0)),
            vec![Play::Action("key.sprint", true)]
        );
        assert!(t.sprinting());
        assert!((t.move_vector(&l).unwrap()[1] - 1.0).abs() < 1e-6);
        assert_eq!(
            t.moved(&l, 1, (cx, cy - r * 0.5)),
            vec![Play::Action("key.sprint", false)]
        );
        assert!(
            t.moved(&l, 1, (cx + r * 2.0, cy)).is_empty(),
            "sideways doesn't sprint"
        );
        assert!(t.up(1, ms(now, 900)).is_empty());
        assert_eq!(t.move_vector(&l), None);
    }

    #[test]
    fn tap_interact_aims_with_the_finger_and_taps_where_it_lands() {
        let l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.down(&l, 7, (400.0, 100.0), now);
        assert_eq!(t.aim_point(&l), Some((400.0, 100.0)));
        assert!(t.frame(&l, ms(now, 100)).is_empty());
        assert_eq!(t.up(7, ms(now, 120)), vec![Play::Tap((400.0, 100.0))]);
        assert_eq!(t.aim_point(&l), None);
        // The crosshair scheme aims at the middle instead.
        let c = layout(Scheme::Crosshair);
        t.down(&c, 8, (400.0, 100.0), now);
        assert_eq!(t.aim_point(&c), None);
    }

    #[test]
    fn holding_breaks_or_uses_a_held_bow() {
        let mut l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.down(&l, 8, (400.0, 100.0), now);
        assert_eq!(
            t.frame(&l, ms(now, 310)),
            vec![Play::Action("key.attack", true)]
        );
        assert!(t.frame(&l, ms(now, 400)).is_empty());
        // Looking around while breaking keeps breaking; the aim follows the finger.
        t.moved(&l, 8, (440.0, 90.0));
        assert_eq!(t.take_look(), (40.0, -10.0));
        assert_eq!(t.aim_point(&l), Some((440.0, 90.0)));
        assert_eq!(
            t.up(8, ms(now, 900)),
            vec![Play::Action("key.attack", false)]
        );

        l.context.hold_uses = true;
        t.down(&l, 9, (400.0, 100.0), now);
        assert_eq!(
            t.frame(&l, ms(now, 310)),
            vec![Play::Action("key.use", true)]
        );
        assert_eq!(t.up(9, ms(now, 2000)), vec![Play::Action("key.use", false)]);
    }

    #[test]
    fn a_swipe_only_looks() {
        let l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.down(&l, 3, (400.0, 100.0), now);
        t.moved(&l, 3, (420.0, 100.0));
        t.moved(&l, 3, (430.0, 110.0));
        assert!(t.frame(&l, ms(now, 500)).is_empty());
        assert_eq!(t.take_look(), (30.0, 10.0));
        assert_eq!(t.take_look(), (0.0, 0.0));
        assert!(t.up(3, ms(now, 140)).is_empty());
    }

    #[test]
    fn buttons_hold_press_once_or_descend() {
        let mut l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        assert_eq!(
            t.down(&l, 1, at(&l, Control::Jump, false), now),
            vec![Play::Action("key.jump", true)]
        );
        assert!(t.held(Control::Jump));
        assert_eq!(t.up(1, now), vec![Play::Action("key.jump", false)]);
        assert_eq!(
            t.down(&l, 2, at(&l, Control::Inventory, false), now),
            vec![
                Play::Action("key.inventory", true),
                Play::Action("key.inventory", false)
            ]
        );
        assert!(t.up(2, now).is_empty());
        assert_eq!(
            t.down(&l, 3, at(&l, Control::Pause, false), now),
            vec![Play::Back]
        );
        assert!(t.up(3, now).is_empty());
        l.context.flying = true;
        assert_eq!(
            t.down(&l, 4, at(&l, Control::Down, false), now),
            vec![Play::Descend(true)]
        );
        assert_eq!(t.up(4, now), vec![Play::Descend(false)]);
    }

    #[test]
    fn the_dpad_moves_slides_shows_diagonals_and_double_tap_sprints() {
        let l = layout(Scheme::DPad);
        let mut t = TouchControls::default();
        let now = Instant::now();
        assert!(
            !l.controls(false)
                .iter()
                .any(|c| c.0 == Control::ForwardLeft)
        );
        t.down(&l, 1, at(&l, Control::Forward, false), now);
        assert_eq!(t.move_vector(&l), Some([0.0, 1.0]));
        assert!(t.diagonals());
        // Slide onto the diagonal that showed.
        t.moved(&l, 1, at(&l, Control::ForwardRight, true));
        let [x, y] = t.move_vector(&l).unwrap();
        assert!(x > 0.6 && y > 0.6);
        // Slide to the left arrow: the diagonals go.
        t.moved(&l, 1, at(&l, Control::Left, true));
        assert_eq!(t.move_vector(&l), Some([-1.0, 0.0]));
        assert!(!t.diagonals());
        t.up(1, now);
        assert_eq!(t.move_vector(&l), None);
        // Double tap forward: sprint until let go.
        t.down(&l, 2, at(&l, Control::Forward, false), ms(now, 1000));
        t.up(2, ms(now, 1080));
        assert_eq!(
            t.down(&l, 3, at(&l, Control::Forward, false), ms(now, 1200)),
            vec![Play::Action("key.sprint", true)]
        );
        assert!(t.sprinting());
        assert_eq!(
            t.up(3, ms(now, 2000)),
            vec![Play::Action("key.sprint", false)]
        );
        // Sneak sits in the middle of the D-pad; there's no joystick.
        assert_eq!(
            t.down(&l, 4, at(&l, Control::Sneak, false), now),
            vec![Play::Action("key.sneak", true)]
        );
        t.down(&l, 5, l.stick_home(), now);
        assert_eq!(t.stick(&l), None);
    }

    #[test]
    fn hotbar_slots_select_and_a_hold_drops() {
        let l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        let slot = l.slot(4).center();
        assert_eq!(t.down(&l, 1, slot, now), vec![Play::Hotbar(4)]);
        assert!(t.frame(&l, ms(now, 300)).is_empty());
        assert_eq!(
            t.frame(&l, ms(now, 520)),
            vec![
                Play::Action("key.drop", true),
                Play::Action("key.drop", false)
            ]
        );
        assert!(t.frame(&l, ms(now, 900)).is_empty());
        assert!(t.up(1, ms(now, 950)).is_empty());
    }

    #[test]
    fn menu_buttons_click_where_the_finger_lifts_as_on_ios() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        let rect = [0.0, 0.0, 100.0, 20.0];
        let clicks = |out: &[Menu]| out.contains(&Menu::Press(false)) && out.contains(&Menu::Release(false));
        // A hold peeks (tooltip), and lifting still clicks.
        t.menu_down(1, (10.0, 10.0), now, None);
        t.menu_on_button(1, rect, true);
        assert_eq!(t.menu_frame(ms(now, 200)), vec![Menu::Move(10.0, 10.0)]);
        assert!(clicks(&t.menu_up(1, ms(now, 900), false)));
        // A tap clicks.
        t.menu_down(2, (10.0, 10.0), ms(now, 1000), None);
        t.menu_on_button(2, rect, true);
        assert!(clicks(&t.menu_up(2, ms(now, 1080), false)));
        // Sliding sideways off the button and lifting there: nothing.
        t.menu_down(3, (10.0, 10.0), ms(now, 2000), None);
        t.menu_on_button(3, rect, false);
        t.menu_moved(3, (40.0, 12.0), ms(now, 2050));
        let away = t.menu_moved(3, (140.0, 12.0), ms(now, 2100));
        assert_eq!(away, vec![Menu::Move(140.0, 12.0)]);
        assert!(!clicks(&t.menu_up(3, ms(now, 2200), false)));
        // ...and back on it before lifting: it clicks, inside the button.
        t.menu_down(4, (10.0, 10.0), ms(now, 3000), None);
        t.menu_on_button(4, rect, false);
        t.menu_moved(4, (140.0, 40.0), ms(now, 3050));
        t.menu_moved(4, (105.0, 25.0), ms(now, 3100));
        let up = t.menu_up(4, ms(now, 3200), false);
        assert!(clicks(&up) && up[0] == Menu::Move(99.0, 19.0), "{up:?}");
        // On a list an up-or-down swipe scrolls instead and never clicks.
        t.menu_down(5, (10.0, 10.0), ms(now, 4000), None);
        t.menu_on_button(5, rect, true);
        let out = t.menu_moved(5, (11.0, 30.0), ms(now, 4050));
        assert!(out.iter().any(|m| matches!(m, Menu::Wheel(_))), "{out:?}");
        assert!(!clicks(&t.menu_up(5, ms(now, 4300), false)));
        // Off a button a hold still presses (and drags).
        t.menu_down(6, (10.0, 10.0), ms(now, 5000), None);
        assert!(t.menu_frame(ms(now, 5200)).contains(&Menu::Press(false)));
    }

    fn slot(slot: usize, carrying: bool, has_item: bool) -> SlotTouch {
        SlotTouch {
            slot,
            carrying,
            has_item,
        }
    }

    #[test]
    fn inventory_tap_clicks_and_a_double_tap_quick_moves() {
        let mut t = InventoryTouch::default();
        let now = Instant::now();
        let a = (10.0, 10.0);
        assert_eq!(
            t.down(1, a, now, slot(3, false, true)),
            vec![Menu::Move(10.0, 10.0)]
        );
        assert_eq!(t.up(1, ms(now, 80), Some(3), false), click(a, false));
        // The first tap picked the stack up: the second puts it back and shift-clicks it.
        t.down(2, a, ms(now, 150), slot(3, true, false));
        let mut want = click(a, false);
        want.push(Menu::QuickMove(10.0, 10.0));
        assert_eq!(t.up(2, ms(now, 200), Some(3), false), want);
        // Too late for a double tap: a plain click.
        t.down(3, a, ms(now, 1000), slot(3, false, true));
        t.up(3, ms(now, 1050), Some(3), false);
        t.down(4, a, ms(now, 1600), slot(3, true, false));
        assert_eq!(t.up(4, ms(now, 1650), Some(3), false), click(a, false));
    }

    #[test]
    fn inventory_drag_and_drop_moves_a_stack_and_puts_it_back_off_the_slots() {
        let mut t = InventoryTouch::default();
        let now = Instant::now();
        t.down(1, (10.0, 10.0), now, slot(3, false, true));
        let mut want = click((10.0, 10.0), false);
        want.push(Menu::Move(30.0, 10.0));
        assert_eq!(t.moved(1, (30.0, 10.0)), want);
        assert!(t.dragging());
        assert_eq!(
            t.up(1, ms(now, 300), Some(4), false),
            click((30.0, 10.0), false)
        );
        // Let go over no slot: back where it came from.
        t.down(1, (10.0, 10.0), now, slot(3, false, true));
        t.moved(1, (90.0, 90.0));
        assert_eq!(
            t.up(1, ms(now, 300), None, false),
            click((10.0, 10.0), false)
        );
        // An empty slot has nothing to drag.
        t.down(1, (10.0, 10.0), now, slot(3, false, false));
        assert_eq!(t.moved(1, (30.0, 10.0)), vec![Menu::Move(30.0, 10.0)]);
        assert!(t.up(1, ms(now, 300), Some(4), false).is_empty());
    }

    #[test]
    fn inventory_hold_splits_and_carried_stacks_spread() {
        let mut t = InventoryTouch::default();
        let now = Instant::now();
        let a = (10.0, 10.0);
        t.down(1, a, now, slot(3, false, true));
        assert!(t.frame(ms(now, 200)).is_empty());
        assert_eq!(t.frame(ms(now, 400)), click(a, true));
        t.moved(1, (30.0, 10.0));
        assert_eq!(
            t.up(1, ms(now, 600), Some(4), false),
            click((30.0, 10.0), false)
        );
        // Carrying: a slide spreads with the left button, a hold first with the right one.
        t.down(1, a, now, slot(3, true, false));
        assert_eq!(
            t.moved(1, (30.0, 10.0)),
            vec![
                Menu::Move(10.0, 10.0),
                Menu::Press(false),
                Menu::Move(30.0, 10.0)
            ]
        );
        assert_eq!(
            t.up(1, ms(now, 300), Some(4), false),
            vec![Menu::Release(false)]
        );
        t.down(1, a, now, slot(3, true, false));
        assert_eq!(
            t.frame(ms(now, 400)),
            vec![Menu::Move(10.0, 10.0), Menu::Press(true)]
        );
        assert_eq!(
            t.up(1, ms(now, 500), Some(3), false),
            vec![Menu::Release(true)]
        );
        // A second finger's tap: a right click where the first is.
        t.down(1, a, now, slot(3, false, true));
        t.down(2, (50.0, 50.0), ms(now, 20), slot(9, false, false));
        assert_eq!(t.up(2, ms(now, 100), Some(9), false), click(a, true));
        assert!(t.up(1, ms(now, 150), Some(3), false).is_empty());
        assert!(!t.active());
    }

    #[test]
    fn a_swipe_along_the_hotbar_selects_each_slot_and_never_drops() {
        let l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        assert_eq!(
            t.down(&l, 1, l.slot(2).center(), now),
            vec![Play::Hotbar(2)]
        );
        assert!(t.moved(&l, 1, l.slot(2).center()).is_empty());
        assert_eq!(t.moved(&l, 1, l.slot(3).center()), vec![Play::Hotbar(3)]);
        assert_eq!(t.moved(&l, 1, l.slot(5).center()), vec![Play::Hotbar(5)]);
        // Off the bar's end the last slot stays.
        let (x, y) = l.slot(8).center();
        assert!(t.moved(&l, 1, (x + 200.0, y)).is_empty());
        assert!(t.frame(&l, ms(now, 900)).is_empty());
        assert!(t.up(1, ms(now, 950)).is_empty());
    }

    #[test]
    fn two_fingers_move_and_look_at_once() {
        let l = layout(Scheme::Joystick);
        let home = l.stick_home();
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.down(&l, 1, home, now);
        t.down(&l, 2, (400.0, 120.0), now);
        // A second finger on the stick looks instead of taking it.
        t.down(&l, 3, (home.0 + 3.0, home.1), now);
        t.moved(&l, 1, (home.0, home.1 - 20.0));
        t.moved(&l, 2, (410.0, 120.0));
        t.moved(&l, 3, (home.0 + 8.0, home.1));
        assert!(t.move_vector(&l).unwrap()[1] > 0.7);
        assert_eq!(t.take_look(), (15.0, 0.0));
    }

    #[test]
    fn releasing_everything_lets_go_and_ignores_the_fingers() {
        let l = layout(Scheme::Joystick);
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.down(&l, 1, at(&l, Control::Jump, false), now);
        t.down(&l, 2, (400.0, 100.0), now);
        t.frame(&l, ms(now, 400));
        let mut out = t.release_all();
        out.sort_by_key(|p| format!("{p:?}"));
        assert_eq!(
            out,
            vec![
                Play::Action("key.attack", false),
                Play::Action("key.jump", false)
            ]
        );
        assert!(t.is_ignored(1) && t.is_ignored(2));
        // In the menu that opened, the leftover finger does nothing until it lifts.
        assert!(t.menu_down(2, (10.0, 10.0), now, None).is_empty());
        assert!(t.menu_up(2, now, false).is_empty());
        assert!(!t.is_ignored(2));
    }

    #[test]
    fn menu_taps_click_holds_drag_and_swipes_scroll() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        assert_eq!(
            t.menu_down(1, (50.0, 60.0), now, None),
            vec![Menu::Move(50.0, 60.0)]
        );
        assert!(t.menu_frame(ms(now, 80)).is_empty());
        assert_eq!(
            t.menu_up(1, ms(now, 100), false),
            vec![
                Menu::Move(50.0, 60.0),
                Menu::Press(false),
                Menu::Release(false)
            ]
        );
        t.menu_down(2, (50.0, 60.0), now, None);
        assert_eq!(
            t.menu_frame(ms(now, 160)),
            vec![Menu::Move(50.0, 60.0), Menu::Press(false)]
        );
        assert_eq!(
            t.menu_moved(2, (90.0, 60.0), ms(now, 200)),
            vec![Menu::Move(90.0, 60.0)]
        );
        assert_eq!(
            t.menu_up(2, ms(now, 300), false),
            vec![Menu::Release(false)]
        );
        t.menu_down(3, (50.0, 100.0), now, None);
        let mut lines = 0.0;
        for (i, y) in [96.0, 80.0, 60.0, 40.0].into_iter().enumerate() {
            for m in t.menu_moved(3, (50.0, y), ms(now, 20 + 10 * i as u64)) {
                match m {
                    Menu::Wheel(l) => lines += l,
                    other => panic!("a swipe sent {other:?}"),
                }
            }
        }
        assert!((lines + 5.0f32).abs() < 1e-4, "{lines}");
        assert!(t.menu_frame(ms(now, 400)).is_empty());
        assert!(t.menu_up(3, ms(now, 450), false).is_empty());
    }

    #[test]
    fn sliding_over_an_inventory_with_a_stack_drags_from_where_it_landed() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (50.0, 60.0), now, None);
        t.menu_slide_drags(1);
        // A slide at once (no hold first) presses where the finger landed, then follows it.
        assert_eq!(
            t.menu_moved(1, (70.0, 60.0), ms(now, 30)),
            vec![
                Menu::Move(50.0, 60.0),
                Menu::Press(false),
                Menu::Move(70.0, 60.0)
            ]
        );
        assert_eq!(
            t.menu_moved(1, (90.0, 62.0), ms(now, 60)),
            vec![Menu::Move(90.0, 62.0)]
        );
        assert_eq!(t.menu_up(1, ms(now, 90), false), vec![Menu::Release(false)]);
        // A tap is still a click.
        t.menu_down(2, (50.0, 60.0), now, None);
        t.menu_slide_drags(2);
        assert_eq!(
            t.menu_up(2, ms(now, 100), false),
            vec![
                Menu::Move(50.0, 60.0),
                Menu::Press(false),
                Menu::Release(false)
            ]
        );
    }

    #[test]
    fn moved_buttons_go_where_they_were_dragged_and_stay_on_screen() {
        let plain = layout(Scheme::Joystick);
        let jump = plain
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Jump)
            .unwrap()
            .1;
        let mut editor = LayoutEditor::new(Layouts::default());
        // Take Jump by its middle and drag it to the top left quarter.
        assert!(editor.down(&plain, 7, jump.center()));
        assert_eq!(editor.dragging(), Some(Piece::Jump));
        editor.moved(&plain, 7, (120.0, 90.0));
        editor.up(7);
        let moved = editor.layout(&plain);
        let jump = moved
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Jump)
            .unwrap()
            .1;
        assert_eq!(jump.center(), (120.0, 90.0));
        // Flying (no layout of its own yet), Up takes walking's Jump place.
        let flying = Layout {
            context: Context {
                flying: true,
                ..Context::default()
            },
            ..moved
        };
        let up = flying
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Up)
            .unwrap()
            .1;
        assert_eq!(up.center(), (120.0, 90.0));
        // Off the screen's edge: kept on it.
        editor.down(&moved, 8, (120.0, 90.0));
        editor.moved(&moved, 8, (-50.0, 5000.0));
        editor.up(8);
        let edge = editor.layout(&plain);
        let jump = edge
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Jump)
            .unwrap()
            .1;
        assert!(
            jump.x >= 0.0 && jump.y + jump.h <= edge.height + 0.01,
            "{jump:?}"
        );
        // The joystick moves with its ring, the Mods button on its own.
        editor.down(&plain, 9, plain.stick_home());
        editor.moved(&plain, 9, (300.0, 200.0));
        editor.up(9);
        assert_eq!(editor.layout(&plain).stick_home(), (300.0, 200.0));
        let mods = plain.mods_button();
        editor.down(&plain, 10, (mods[0] + 2.0, mods[1] + 2.0));
        editor.up(10);
        assert_eq!(editor.selected, Some(Piece::Mods));
        // Reset puts the selected one back, then (nothing selected) all of them.
        editor.reset();
        assert_eq!(
            editor.layouts.get(Situation::Walking).get(Piece::Mods),
            None
        );
        assert!(
            editor
                .layouts
                .get(Situation::Walking)
                .get(Piece::Jump)
                .is_some()
        );
        editor.selected = None;
        editor.reset();
        assert!(editor.layouts.is_empty());
    }

    #[test]
    fn each_situation_has_its_own_layout_and_sizes() {
        let plain = layout(Scheme::Joystick);
        let mut editor = LayoutEditor::new(Layouts::default());
        editor.switch_to(Situation::Swimming);
        let shown = editor.layout(&plain);
        let up = shown
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Up)
            .unwrap()
            .1;
        // Make Up bigger and move it, swimming only.
        assert!(editor.down(&plain, 1, up.center()));
        editor.up(1);
        editor.resize(0.5);
        assert_eq!(editor.size(), Some(1.5));
        editor.down(&plain, 2, up.center());
        editor.moved(&plain, 2, (200.0, 100.0));
        editor.up(2);
        let swim = editor.layout(&plain);
        let up2 = swim
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Up)
            .unwrap()
            .1;
        assert_eq!(up2.center(), (200.0, 100.0));
        assert!((up2.w - up.w * 1.5).abs() < 0.01);
        // Flying keeps the default place and size.
        let fly = Layout {
            context: Situation::Flying.context(),
            ..swim
        };
        let up3 = fly
            .controls(false)
            .into_iter()
            .find(|(c, _)| *c == Control::Up)
            .unwrap()
            .1;
        assert_eq!(up3, up);
        // Sizes stop at 50 % and 200 %.
        for _ in 0..10 {
            editor.resize(0.5);
        }
        assert_eq!(editor.size(), Some(MAX_SIZE));
        // The inventory layout: its close button and the pinned keys.
        editor.switch_to(Situation::Inventory);
        let pieces = editor.shown(&plain);
        assert_eq!(
            pieces.iter().map(|p| p.0).collect::<Vec<_>>(),
            vec![Piece::Close, Piece::Pins]
        );
        let close = pieces[0].1;
        assert_eq!(
            close,
            Area {
                x: plain.width - 24.0,
                y: 4.0,
                w: 20.0,
                h: 20.0
            }
        );
        editor.down(&plain, 3, close.center());
        editor.moved(&plain, 3, (30.0, 30.0));
        editor.up(3);
        assert_eq!(editor.layout(&plain).close_button().center(), (30.0, 30.0));
        // The walking joystick a size bigger has a bigger ring.
        editor.switch_to(Situation::Walking);
        editor.down(&plain, 4, plain.stick_home());
        editor.up(4);
        editor.resize(0.2);
        assert!((editor.layout(&plain).stick_radius() - plain.stick_radius() * 1.2).abs() < 0.01);
    }

    #[test]
    fn positions_are_kept_as_text() {
        let mut p = Positions::default();
        p.set(Piece::Jump, Some((0.9, 0.8)));
        p.set(Piece::Mods, Some((0.5, 0.05)));
        p.set_size(Piece::Mods, Some(1.3));
        p.set_size(Piece::View, Some(0.7));
        let text = p.text();
        assert_eq!(
            text,
            "jump=0.9000,0.8000;view=-,-,0.70;mods=0.5000,0.0500,1.30"
        );
        assert_eq!(Positions::parse(&text), p);
        assert_eq!(
            Positions::parse("bogus=1,2;stick=x,1;"),
            Positions::default()
        );
    }

    #[test]
    fn a_two_finger_tap_right_clicks_in_menus() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (70.0, 80.0), now, None);
        t.menu_down(2, (120.0, 80.0), ms(now, 30), None);
        assert!(t.menu_frame(ms(now, 200)).is_empty());
        assert_eq!(
            t.menu_up(2, ms(now, 150), false),
            vec![
                Menu::Move(70.0, 80.0),
                Menu::Press(true),
                Menu::Release(true)
            ]
        );
        assert!(t.menu_up(1, ms(now, 180), false).is_empty());
    }

    #[test]
    fn a_cancelled_touch_doesnt_click() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (70.0, 80.0), now, None);
        assert!(t.menu_up(1, ms(now, 50), true).is_empty());
    }

    #[test]
    fn names_round_trip_and_auto_shows_on_phones_only() {
        assert_eq!(TouchMode::Auto.shown(false), cfg!(target_os = "ios"));
        assert!(!TouchMode::Auto.shown(true));
        assert!(TouchMode::On.shown(true));
        assert!(!TouchMode::Off.shown(false));
        for m in TouchMode::ALL {
            assert_eq!(TouchMode::parse(m.name()), m);
        }
        for s in Scheme::ALL {
            assert_eq!(Scheme::parse(s.name()), s);
        }
        assert_eq!(Scheme::parse("nonsense"), Scheme::Joystick);
    }

    #[test]
    fn a_double_push_on_the_stick_sprints() {
        let layout = Layout::new(
            560.0,
            280.0,
            Config { scheme: Scheme::Joystick, floating_stick: false, ..Config::default() },
            Context::default(),
        );
        let mut c = TouchControls { double_tap_sprint: true, ..Default::default() };
        let center = layout.stick_home();
        let r = layout.stick_radius();
        let t = Instant::now();
        let fwd = (center.0, center.1 - r * 0.9);
        let sprint = |out: &[Play]| out.iter().any(|p| matches!(p, Play::Action("key.sprint", true)));
        // Push, back to the middle, push again quickly: sprint.
        let mut out = c.down(&layout, 1, center, t);
        out.extend(c.moved(&layout, 1, fwd));
        assert!(!sprint(&out));
        c.moved(&layout, 1, center);
        let out = c.moved(&layout, 1, fwd);
        assert!(sprint(&out), "{out:?}");
        assert!(c.sprinting());
        // Back to the middle: it ends.
        let out = c.moved(&layout, 1, center);
        assert!(out.iter().any(|p| matches!(p, Play::Action("key.sprint", false))));
        // Off: no sprint.
        let mut off = TouchControls::default();
        off.down(&layout, 1, center, t);
        off.moved(&layout, 1, fwd);
        off.moved(&layout, 1, center);
        assert!(!sprint(&off.moved(&layout, 1, fwd)));
    }
}
