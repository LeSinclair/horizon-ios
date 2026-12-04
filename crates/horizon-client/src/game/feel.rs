//! How the phone feels in the hand: haptic taps (touch presses, swings, broken blocks, hotbar
//! picks, damage) and gyro aiming, both from the Touch Controls page. iPhone and iPad only;
//! elsewhere `horizon_ios` does nothing.
use super::Game;
use horizon_client::phone::ios::{self, Haptic};

/// Gyro aiming and the last health, kept between frames.
#[derive(Default)]
pub(super) struct Feel {
    /// Core Motion's updates are running.
    gyro_on: bool,
    /// Which landscape side is down (`Motion::side`), kept while the phone lies flat.
    side: f32,
    /// The player's health last frame, to feel a hit.
    health: Option<f32>,
}

impl Game<'_> {
    /// A haptic tap, when Haptics is on and the touch controls are in use.
    pub(super) fn haptic(&self, kind: Haptic) {
        if self.settings.controller.touch_haptics
            && self.lan_acting.is_none()
            && self.touch_shown()
        {
            ios::haptic(kind);
        }
    }

    /// Once a frame: damage taken taps hard, and the gyro turns the view.
    pub(super) fn feel_frame(&mut self, dt: f32) {
        let health = self.player.as_ref().map(|p| p.health.health());
        if let (Some(now), Some(before)) = (health, self.feel.health)
            && now < before
        {
            self.haptic(Haptic::Heavy);
        }
        self.feel.health = health;
        self.gyro_look(dt);
    }

    /// Using an aimed item: a bow or crossbow drawn, a trident readied, a spyglass up.
    fn aiming(&self) -> bool {
        const AIMED: [&str; 4] =
            ["minecraft:bow", "minecraft:crossbow", "minecraft:trident", "minecraft:spyglass"];
        self.using
            .and_then(|(slot, _)| self.stack_in(slot))
            .is_some_and(|s| AIMED.contains(&&*s.item))
    }

    /// Gyro Aim: the phone's turn adds to the swipes while playing (not in menus, paused or
    /// in the background), at the slider's strength; slower through a spyglass.
    fn gyro_look(&mut self, dt: f32) {
        let strength = self.settings.controller.touch_gyro * 2.0;
        let want = strength > 0.0
            && self.touch_shown()
            && !self.pad_in_menu()
            && !self.pause
            && self.player.is_some()
            && (!self.settings.controller.touch_gyro_aim || self.aiming())
            && !super::WINDOW_HIDDEN.load(std::sync::atomic::Ordering::Relaxed);
        if want != self.feel.gyro_on {
            self.feel.gyro_on = want && ios::set_gyro(true);
            if !want {
                ios::set_gyro(false);
            }
        }
        if !self.feel.gyro_on {
            return;
        }
        let Some(motion) = ios::motion() else {
            return;
        };
        if let Some(side) = motion.side() {
            self.feel.side = side;
        }
        if self.feel.side == 0.0 {
            self.feel.side = 1.0;
        }
        let [right, down] = motion.look(self.feel.side);
        let mut degrees = dt.min(0.1) * strength * 180.0 / std::f32::consts::PI;
        if self.scoping() {
            degrees *= 0.125;
        }
        let down = if self.settings.controller.touch_invert_y { -down } else { down };
        // `turn_player` counts in 0.15° steps, as the mouse's.
        self.turn_player(f64::from(right * degrees / 0.15), f64::from(down * degrees / 0.15));
    }
}
