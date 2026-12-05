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
    /// Gyro Recenter: how far the phone is turned from straight, radians [right, down].
    recenter: Recenter,
    /// The swipes' turn since the last gyro frame, radians [right, down] (Gyro Recenter
    /// stops pulling while the player swipes against it).
    swipe: [f32; 2],
}

impl Feel {
    /// A swipe turned the view (radians).
    pub(super) fn note_swipe(&mut self, right: f32, down: f32) {
        self.swipe[0] += right;
        self.swipe[1] += down;
    }
}

/// Gyro Recenter's state. "Straight" is where the phone pointed when gyro aiming started; it
/// follows the phone very slowly, so a new way of sitting (or turning on a chair) becomes
/// straight after a while instead of turning the view for ever.
#[derive(Default)]
pub(super) struct Recenter {
    /// The phone's turn from straight, radians: [right, down].
    offset: [f32; 2],
    /// The extra turn applied last frame, radians a second, eased so that it never jerks.
    speed: [f32; 2],
}

impl Recenter {
    /// Below this the phone counts as straight (about 3°); the pull grows in over the next 9°.
    const DEAD: f32 = 0.05;
    const RAMP: f32 = 0.16;
    /// "Straight" catches up with the phone over this many seconds.
    const FOLLOW: f32 = 12.0;
    /// At full strength the view turns 80% of the offset (past the dead zone) a second.
    const PULL: f32 = 0.8;

    fn reset(&mut self) {
        *self = Self::default();
    }

    /// One frame: the phone turned `look` and the swipes `swipe` (radians a second) for `dt`
    /// seconds. Returns the extra turn (radians a second, [right, down]) that pulls the player
    /// back to straight. `strength` 0..1 is the setting.
    ///
    /// Moving against the pull (the phone turned back towards straight, or a swipe the other
    /// way) is the player correcting: the pull lets go on that axis at once, so it never
    /// fights the hand.
    fn step(&mut self, look: [f32; 2], swipe: [f32; 2], dt: f32, strength: f32) -> [f32; 2] {
        let moving = (look[0] * look[0] + look[1] * look[1]).sqrt();
        // A quick flick is the player aiming: wait until the phone is held steady.
        let steady = 1.0 - smoothstep(0.4, 2.0, moving);
        let mut out = [0.0; 2];
        for axis in 0..2 {
            self.offset[axis] += look[axis] * dt;
            self.offset[axis] -= self.offset[axis] * (dt / Self::FOLLOW).min(1.0);
            // Looking up and down matters less (and a phone is tilted more while held), so
            // the vertical pull is gentler.
            let weight = if axis == 0 { 1.0 } else { 0.6 };
            let off = self.offset[axis];
            let beyond = (off.abs() - Self::DEAD).max(0.0);
            let ease = smoothstep(0.0, Self::RAMP, beyond);
            let against = -off.signum() * (look[axis] + swipe[axis]);
            let free = 1.0 - smoothstep(0.03, 0.3, against);
            let target = off.signum() * beyond * ease * strength * Self::PULL * weight * steady * free;
            // Ease the speed in and out (about half a second); letting go is quicker.
            let rate = if free < 0.5 { 15.0 } else { 2.5 };
            self.speed[axis] += (target - self.speed[axis]) * (dt * rate).min(1.0);
            out[axis] = self.speed[axis];
        }
        out
    }
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Game<'_> {
    /// A haptic tap, when Haptics is on and the touch controls are in use.
    pub(super) fn haptic(&self, kind: Haptic) {
        if self.settings.controller.touch_haptics && self.lan_acting.is_none() && self.touch_shown()
        {
            ios::haptic(kind);
        }
    }

    /// Once a frame: the gyro turns the view.
    pub(super) fn feel_frame(&mut self, dt: f32) {
        self.gyro_look(dt);
        self.aim_assist(dt);
    }

    /// Bow Aim Assist (touch only, singleplayer and the player's own worlds): while a bow,
    /// crossbow or trident is drawn, the view leans gently towards the hostile mob nearest the
    /// crosshair (within 7°, in sight, 48 blocks), aiming a little above it for the arrow's drop.
    fn aim_assist(&mut self, dt: f32) {
        const CONE: f64 = 7.0;
        const RANGE: f64 = 48.0;
        if !self.settings.controller.touch_aim_assist
            || !self.touch_shown()
            || self.pause
            || self.player.is_none()
            || self.external_server()
            || self.scoping()
            || !self.aiming()
        {
            return;
        }
        let Some((eye, dir)) = self.aim() else {
            return;
        };
        let mut best: Option<(f64, [f64; 3], f64)> = None;
        for m in &self.mobs {
            if m.removed || !m.alive() || !m.hostile() || Some(m.id) == self.riding {
                continue;
            }
            let c = m.center();
            let to = [c[0] - eye[0], c[1] - eye[1], c[2] - eye[2]];
            let d = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
            if !(1.0..=RANGE).contains(&d) {
                continue;
            }
            let cos = (to[0] * dir[0] + to[1] * dir[1] + to[2] * dir[2]) / d;
            let angle = cos.clamp(-1.0, 1.0).acos().to_degrees();
            if angle > CONE || best.is_some_and(|b| angle >= b.0) {
                continue;
            }
            let unit = to.map(|v| v / d);
            // In sight: no block before it.
            if self.clip_ray(eye, unit, d - 0.5).is_some() {
                continue;
            }
            best = Some((angle, to, d));
        }
        let Some((_, to, d)) = best else {
            return;
        };
        // The shot's drop: about 3 blocks a tick for a bow (2.5 for a trident), 0.05 gravity.
        let trident = self
            .using
            .and_then(|(slot, _)| self.stack_in(slot))
            .is_some_and(|s| &*s.item == "minecraft:trident");
        let speed = if trident { 2.5 } else { 3.0 };
        let ticks = d / speed;
        let drop = 0.5 * 0.05 * ticks * ticks;
        let yaw = (-to[0]).atan2(to[2]).to_degrees() as f32;
        let flat = (to[0] * to[0] + to[2] * to[2]).sqrt();
        let pitch = (-(to[1] + drop).atan2(flat).to_degrees()) as f32;
        let dyaw = (yaw - self.yaw + 540.0).rem_euclid(360.0) - 180.0;
        let dpitch = pitch - self.pitch;
        // A gentle lean: about two thirds of the way a second, so the thumb stays in charge.
        let k = 1.0 - (-1.0 * dt.min(0.1)).exp();
        self.turn_player(f64::from(dyaw * k / 0.15), f64::from(dpitch * k / 0.15));
    }

    /// Using an aimed item: a bow or crossbow drawn, a trident readied, a spyglass up.
    fn aiming(&self) -> bool {
        const AIMED: [&str; 4] = [
            "minecraft:bow",
            "minecraft:crossbow",
            "minecraft:trident",
            "minecraft:spyglass",
        ];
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
            self.feel.recenter.reset();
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
        let [mut right, mut down] = motion.look(self.feel.side);
        let recenter = self.settings.controller.touch_gyro_recenter;
        if recenter > 0.0 {
            let dt = dt.min(0.1).max(1e-3);
            let swipe = std::mem::take(&mut self.feel.swipe);
            let swipe = [swipe[0] / dt, swipe[1] / dt];
            let [r, d] = self.feel.recenter.step([right, down], swipe, dt, recenter);
            right += r;
            down += d;
        }
        let mut degrees = dt.min(0.1) * strength * 180.0 / std::f32::consts::PI;
        if self.scoping() {
            degrees *= 0.125;
        }
        let down = if self.settings.controller.touch_invert_y {
            -down
        } else {
            down
        };
        // `turn_player` counts in 0.15° steps, as the mouse's.
        self.turn_player(
            f64::from(right * degrees / 0.15),
            f64::from(down * degrees / 0.15),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recenter_pulls_towards_a_held_turn_and_waits_for_quick_moves() {
        let mut r = Recenter::default();
        // Turn the phone 20° right in a quarter second: too quick to pull.
        let mut pulled = 0.0;
        for _ in 0..15 {
            pulled += r.step([1.4, 0.0], [0.0; 2], 1.0 / 60.0, 1.0)[0] / 60.0;
        }
        assert!(pulled.abs() < 0.005, "{pulled}");
        // Held there: the view keeps turning right, gently and smoothly.
        let mut last = 0.0;
        for _ in 0..60 {
            let speed = r.step([0.0, 0.0], [0.0; 2], 1.0 / 60.0, 1.0)[0];
            assert!(speed >= 0.0 && speed < 0.3 && (speed - last).abs() < 0.03, "{speed} after {last}");
            last = speed;
        }
        assert!(last > 0.05);
        // Straight again: the pull eases out.
        r.step([-20.0, 0.0], [0.0; 2], 0.0175, 1.0);
        for _ in 0..90 {
            last = r.step([0.0, 0.0], [0.0; 2], 1.0 / 60.0, 1.0)[0];
        }
        assert!(last.abs() < 0.01, "{last}");
        // Held right again, then brought back slowly (or swiped left): the pull lets go at once.
        for _ in 0..30 {
            r.step([1.0, 0.0], [0.0; 2], 1.0 / 60.0, 1.0);
        }
        for _ in 0..60 {
            last = r.step([0.0, 0.0], [0.0; 2], 1.0 / 60.0, 1.0)[0];
        }
        assert!(last > 0.05);
        for _ in 0..12 {
            last = r.step([-0.3, 0.0], [0.0; 2], 1.0 / 60.0, 1.0)[0];
        }
        assert!(last.abs() < 0.03, "phone coming back: {last}");
        for _ in 0..60 {
            last = r.step([0.0, 0.0], [0.0; 2], 1.0 / 60.0, 1.0)[0];
        }
        for _ in 0..12 {
            last = r.step([0.0, 0.0], [-0.5, 0.0], 1.0 / 60.0, 1.0)[0];
        }
        assert!(last.abs() < 0.03, "swiped against: {last}");
        // Off: nothing.
        let mut off = Recenter::default();
        off.step([0.0, 0.0], [0.0; 2], 0.0, 0.0);
        off.offset = [0.5, 0.5];
        assert_eq!(off.step([0.0, 0.0], [0.0; 2], 0.1, 0.0), [0.0, 0.0]);
    }
}
