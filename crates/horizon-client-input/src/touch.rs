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

const MARGIN: f32 = 8.0;
const JUMP: f32 = 34.0;
const ARROW: f32 = 24.0;
const TOP_W: f32 = 24.0;
const TOP_H: f32 = 18.0;
const GAP: f32 = 4.0;
const HOTBAR_HALF: f32 = 91.0;
const SLOT: f32 = 20.0;
const HOTBAR_H: f32 = 22.0;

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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scheme: Scheme::Joystick,
            floating_stick: false,
            swap_jump_sneak: false,
            size: 0.5,
        }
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
        STICK_RADIUS * self.scale()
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
        let bottom = self.left_bottom(2.0 * r + 12.0);
        (MARGIN + r + 12.0, bottom - r - 12.0)
    }

    /// The D-pad's middle (its sneak button).
    fn dpad_center(&self) -> (f32, f32) {
        let a = ARROW * self.scale();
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

        if dpad {
            let a = ARROW * k;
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
    /// Scroll lines, positive up (as a wheel turned away).
    Wheel(f32),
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
    Slot {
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
}

#[derive(Clone, Copy, Debug)]
struct MenuFinger {
    id: u64,
    start: (f32, f32),
    at: (f32, f32),
    since: Instant,
    mode: MenuMode,
    /// The scroll swipe's leftover, under a line.
    carry: f32,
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
    menu: Option<MenuFinger>,
    /// A second finger in a menu: (id, when it landed); a two-finger tap right-clicks.
    second: Option<(u64, Instant)>,
    /// Fingers that belong to neither mode any more.
    ignored: Vec<u64>,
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
                press => {
                    out.extend(Self::press(press, true));
                    Role::Button(control)
                }
            }
        } else if let Some(slot) = layout.hotbar_slot_at(at) {
            out.push(Play::Hotbar(slot));
            Role::Slot {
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
        self.fingers.retain(|f| f.id != id);
        self.fingers.push(Finger { id, role });
        out
    }

    /// A finger moves while playing.
    pub fn moved(&mut self, layout: &Layout, id: u64, at: (f32, f32)) -> Vec<Play> {
        let mut out = Vec::new();
        let mut look = (0.0, 0.0);
        let diagonals = self.diagonals();
        let radius = layout.stick_radius();
        if let Some(finger) = self.fingers.iter_mut().find(|f| f.id == id) {
            match &mut finger.role {
                Role::Stick {
                    origin,
                    at: now_at,
                    sprinting,
                } => {
                    *now_at = at;
                    let sprint = Self::sprint_push(*origin, at, radius);
                    if sprint != *sprinting {
                        *sprinting = sprint;
                        out.push(Play::Action("key.sprint", sprint));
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
                Role::Slot { .. } | Role::Button(_) => {}
            }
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
        let mut out = Self::release(self.fingers.remove(i), Some(now));
        out.extend(self.end_dpad_sprint());
        out
    }

    /// The D-pad's sprint ends when forward is let go.
    fn end_dpad_sprint(&mut self) -> Option<Play> {
        (self.dpad_sprint && !self.diagonals()).then(|| {
            self.dpad_sprint = false;
            Play::Action("key.sprint", false)
        })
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
                Role::Slot { since, dropped }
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
        self.dpad_sprint
            || self
                .fingers
                .iter()
                .any(|f| matches!(f.role, Role::Stick { sprinting: true, .. }))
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
        if std::mem::take(&mut self.dpad_sprint) {
            out.push(Play::Action("key.sprint", false));
        }
        self.look = (0.0, 0.0);
        out
    }

    // ---- menus ----

    /// A finger lands in a menu.
    pub fn menu_down(&mut self, id: u64, at: (f32, f32), now: Instant) -> Vec<Menu> {
        if self.ignored.contains(&id) {
            return Vec::new();
        }
        match self.menu {
            None => {
                self.menu = Some(MenuFinger {
                    id,
                    start: at,
                    at,
                    since: now,
                    mode: MenuMode::Pending,
                    carry: 0.0,
                });
                // The pointer goes there at once, so the screen shows what is under it.
                vec![Menu::Move(at.0, at.1)]
            }
            Some(_) if self.second.is_none() => {
                self.second = Some((id, now));
                Vec::new()
            }
            Some(_) => Vec::new(),
        }
    }

    pub fn menu_moved(&mut self, id: u64, at: (f32, f32), now: Instant) -> Vec<Menu> {
        let Some(finger) = self.menu.as_mut().filter(|f| f.id == id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let dy = at.1 - finger.at.1;
        finger.at = at;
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
            MenuMode::Drag => out.push(Menu::Move(at.0, at.1)),
            MenuMode::Scroll => {
                finger.carry += dy;
                let lines = (finger.carry / SCROLL_PIXELS).trunc();
                if lines != 0.0 {
                    finger.carry -= lines * SCROLL_PIXELS;
                    out.push(Menu::Wheel(lines));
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
            _ => Vec::new(),
        }
    }

    /// Once a frame in a menu: a finger held still long enough presses.
    pub fn menu_frame(&mut self, now: Instant) -> Vec<Menu> {
        if self.second.is_some() {
            return Vec::new();
        }
        match self.menu.as_mut() {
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

#[cfg(test)]
mod tests {
    use super::*;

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
        for (w, h) in [(560.0, 280.0), (320.0, 240.0), (854.0, 480.0), (427.0, 240.0)] {
            for scheme in Scheme::ALL {
                for size in [0.0, 0.5, 1.0] {
                    for swap in [false, true] {
                        for context in contexts {
                            let config = Config {
                                scheme,
                                size,
                                swap_jump_sneak: swap,
                                floating_stick: false,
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
                                    assert!(apart(&stick, &l.slot(s)), "{label}: joystick on slot {s}");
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
        let shown = |l: &Layout| -> Vec<Control> {
            l.controls(false).into_iter().map(|c| c.0).collect()
        };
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
        assert!(t.moved(&l, 1, (cx + r * 2.0, cy)).is_empty(), "sideways doesn't sprint");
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
        assert_eq!(
            t.up(9, ms(now, 2000)),
            vec![Play::Action("key.use", false)]
        );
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
        assert!(!l.controls(false).iter().any(|c| c.0 == Control::ForwardLeft));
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
            vec![Play::Action("key.drop", true), Play::Action("key.drop", false)]
        );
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
        assert!(t.menu_down(2, (10.0, 10.0), now).is_empty());
        assert!(t.menu_up(2, now, false).is_empty());
        assert!(!t.is_ignored(2));
    }

    #[test]
    fn menu_taps_click_holds_drag_and_swipes_scroll() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        assert_eq!(
            t.menu_down(1, (50.0, 60.0), now),
            vec![Menu::Move(50.0, 60.0)]
        );
        assert!(t.menu_frame(ms(now, 80)).is_empty());
        assert_eq!(
            t.menu_up(1, ms(now, 100), false),
            vec![Menu::Move(50.0, 60.0), Menu::Press(false), Menu::Release(false)]
        );
        t.menu_down(2, (50.0, 60.0), now);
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
        t.menu_down(3, (50.0, 100.0), now);
        let mut lines = 0.0;
        for (i, y) in [96.0, 80.0, 60.0, 40.0].into_iter().enumerate() {
            for m in t.menu_moved(3, (50.0, y), ms(now, 20 + 10 * i as u64)) {
                match m {
                    Menu::Wheel(l) => lines += l,
                    other => panic!("a swipe sent {other:?}"),
                }
            }
        }
        assert_eq!(lines, -5.0);
        assert!(t.menu_frame(ms(now, 400)).is_empty());
        assert!(t.menu_up(3, ms(now, 450), false).is_empty());
    }

    #[test]
    fn a_two_finger_tap_right_clicks_in_menus() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (70.0, 80.0), now);
        t.menu_down(2, (120.0, 80.0), ms(now, 30));
        assert!(t.menu_frame(ms(now, 200)).is_empty());
        assert_eq!(
            t.menu_up(2, ms(now, 150), false),
            vec![Menu::Move(70.0, 80.0), Menu::Press(true), Menu::Release(true)]
        );
        assert!(t.menu_up(1, ms(now, 180), false).is_empty());
    }

    #[test]
    fn a_cancelled_touch_doesnt_click() {
        let mut t = TouchControls::default();
        let now = Instant::now();
        t.menu_down(1, (70.0, 80.0), now);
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
}
