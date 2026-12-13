//! The movement stick (the touch joystick or D-pad, a controller's left stick) as the keys it
//! stands for, for native mods: mods were made for a keyboard, so they hear W, A, S and D going
//! down and up as the stick crosses into each direction (`native_key`), and Keystrokes-like mods
//! see those keys held (`native_mapping`).
//!
//! A mod that takes the movement keys from the player (a freecam flying the camera with them)
//! takes the stick too: each direction held is offered to `mapped_key` and `key_pressed` as a
//! probe that only the mods' hooks at their heads can answer. When one swallows it, the stick
//! stops moving the player (`pad_move` gives nothing) until it's let go.
use super::Game;
use winit::keyboard::KeyCode;

/// How far the stick must lean (0 to 1) for a direction's key, as `Keys::with_stick` reads it.
const LEAN: f32 = 0.3;

/// The directions, in `StickKeys::held`'s order, with the key each is.
pub(super) const KEYS: [(&str, KeyCode); 4] = [
    ("key.forward", KeyCode::KeyW),
    ("key.left", KeyCode::KeyA),
    ("key.back", KeyCode::KeyS),
    ("key.right", KeyCode::KeyD),
];

#[derive(Default)]
pub(super) struct StickKeys {
    /// Forward, left, back, right: held by the stick.
    pub(super) held: [bool; 4],
    /// A mod took the stick's keys from the player.
    pub(super) taken: bool,
    /// A mod takes the jump key from the player (a freecam flying the camera): the touch
    /// controls show Up and Down for it.
    pub(super) camera_flies: bool,
    /// The probe's answer: the key went past every mod's hook.
    probe: Option<bool>,
}

/// The directions a move vector (left positive, forward positive) holds.
pub(super) fn directions(stick: Option<[f32; 2]>) -> [bool; 4] {
    match stick {
        Some([left, forward]) => [forward > LEAN, left > LEAN, forward < -LEAN, left < -LEAN],
        None => [false; 4],
    }
}

impl Game<'_> {
    /// Once a loop iteration: the stick's directions go down and up as keys for the mods, and
    /// whether a mod takes them is asked again.
    pub(super) fn stick_keys_frame(&mut self) {
        let playing = self.native_playing() && self.player.is_some();
        let now = if playing {
            directions(self.pad_move_raw())
        } else {
            [false; 4]
        };
        for (i, &(_, key)) in KEYS.iter().enumerate() {
            if now[i] != self.stick_keys.held[i] {
                self.stick_keys.held[i] = now[i];
                self.native_key_event(key, now[i], false);
            }
        }
        self.stick_keys.taken = KEYS
            .iter()
            .enumerate()
            .filter(|(i, _)| now[*i])
            .any(|(_, &(_, key))| self.stick_key_swallowed(key));
        self.stick_keys.camera_flies = playing && self.stick_key_swallowed(KeyCode::Space);
    }

    /// Whether a mod's hook keeps `key` from the player: the press is offered to `mapped_key`
    /// (and through it `key_pressed`) as a probe their own bodies don't act on.
    fn stick_key_swallowed(&mut self, key: KeyCode) -> bool {
        self.stick_keys.probe = Some(false);
        let _ = self.mapped_key(key, true, false, key, horizon_client::held::Source::Keyboard);
        let passed = self.stick_keys.probe.take() == Some(true);
        !passed
    }

    /// In `mapped_key`'s and `key_pressed`'s own bodies (after the mods' hooks): a probe stops
    /// here. True when this call is one.
    pub(super) fn stick_probe_reached(&mut self, at_end: bool) -> bool {
        match self.stick_keys.probe {
            Some(_) if at_end => {
                self.stick_keys.probe = Some(true);
                true
            }
            Some(_) => true,
            None => false,
        }
    }

    /// Whether the stick holds the key of `mapping` (`key.forward`…), for Keystrokes.
    pub(super) fn stick_holds(&self, mapping: &str) -> bool {
        KEYS.iter()
            .position(|(m, _)| *m == mapping)
            .is_some_and(|i| self.stick_keys.held[i])
    }
}

#[cfg(test)]
mod tests {
    use super::directions;

    #[test]
    fn the_stick_leans_into_keys() {
        assert_eq!(directions(None), [false; 4]);
        assert_eq!(directions(Some([0.0, 1.0])), [true, false, false, false]);
        // Left positive: a lean left is A, right is D.
        assert_eq!(directions(Some([0.8, 0.0])), [false, true, false, false]);
        assert_eq!(directions(Some([-0.8, -0.8])), [false, false, true, true]);
        assert_eq!(directions(Some([0.2, -0.2])), [false; 4]);
    }
}
