//! iPhone and iPad support that needs Objective-C calls, kept out of the crates that forbid unsafe
//! code: controllers through Apple's GameController framework (gilrs has no iOS backend).
//!
//! Every function here exists on every platform so callers need no `cfg`; off iOS they report
//! nothing.

/// One controller's state now, in the positional layout Horizon's pads use (`gamepad::Button`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PadReading {
    /// South (A / ×), East (B / ○), West (X / □), North (Y / △).
    pub face: [bool; 4],
    /// Left and right bumpers (LB / L1, RB / R1).
    pub bumpers: [bool; 2],
    /// Left and right triggers, 0..1.
    pub triggers: [f32; 2],
    /// View / Share / Create and Menu / Options.
    pub select: bool,
    pub start: bool,
    /// Left and right stick clicks.
    pub stick_clicks: [bool; 2],
    /// Up, down, left, right.
    pub dpad: [bool; 4],
    /// The sticks, -1..1, up positive.
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub kind: PadKind,
}

/// Which symbols the controller has on its buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadKind {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
}

impl PadKind {
    /// From the controller's `productCategory` ("DualSense", "DualShock 4", "Xbox One",
    /// "Switch Pro Controller", "MFi", ...).
    pub fn of_category(category: &str) -> Self {
        let c = category.to_ascii_lowercase();
        if c.contains("dualsense") || c.contains("dualshock") {
            PadKind::PlayStation
        } else if c.contains("switch") || c.contains("joy-con") || c.contains("nintendo") {
            PadKind::Nintendo
        } else {
            PadKind::Xbox
        }
    }
}

/// The controller the player is using: the one the system calls current, else the first
/// connected one with a full gamepad profile, with its product category. `None` without one
/// (and always off iOS).
pub fn read_pad() -> Option<(PadReading, String)> {
    imp::read_pad()
}

#[cfg(not(target_os = "ios"))]
mod imp {
    pub fn read_pad() -> Option<(super::PadReading, String)> {
        None
    }
}

#[cfg(target_os = "ios")]
mod imp {
    use super::{PadKind, PadReading};
    use objc2_game_controller::{
        GCController, GCControllerButtonInput, GCControllerDirectionPad, GCDevice,
    };

    pub fn read_pad() -> Option<(PadReading, String)> {
        // Safety: class and property reads of GameController objects, which the framework keeps
        // alive while the `Retained` handles live.
        unsafe {
            let controller = GCController::current()
                .filter(|c| c.extendedGamepad().is_some())
                .or_else(|| {
                    GCController::controllers()
                        .iter()
                        .find(|c| c.extendedGamepad().is_some())
                })?;
            let pad = controller.extendedGamepad()?;
            let pressed = |b: &GCControllerButtonInput| b.isPressed();
            let stick = |s: &GCControllerDirectionPad| [s.xAxis().value(), s.yAxis().value()];
            let dpad = pad.dpad();
            let category = controller.productCategory().to_string();
            let reading = PadReading {
                face: [
                    pressed(&pad.buttonA()),
                    pressed(&pad.buttonB()),
                    pressed(&pad.buttonX()),
                    pressed(&pad.buttonY()),
                ],
                bumpers: [pressed(&pad.leftShoulder()), pressed(&pad.rightShoulder())],
                triggers: [pad.leftTrigger().value(), pad.rightTrigger().value()],
                select: pad.buttonOptions().is_some_and(|b| pressed(&b)),
                start: pressed(&pad.buttonMenu()),
                stick_clicks: [
                    pad.leftThumbstickButton().is_some_and(|b| pressed(&b)),
                    pad.rightThumbstickButton().is_some_and(|b| pressed(&b)),
                ],
                dpad: [
                    pressed(&dpad.up()),
                    pressed(&dpad.down()),
                    pressed(&dpad.left()),
                    pressed(&dpad.right()),
                ],
                left: stick(&pad.leftThumbstick()),
                right: stick(&pad.rightThumbstick()),
                kind: PadKind::of_category(&category),
            };
            Some((reading, category))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_kinds_follow_the_product_category() {
        assert_eq!(PadKind::of_category("DualSense"), PadKind::PlayStation);
        assert_eq!(PadKind::of_category("DualShock 4"), PadKind::PlayStation);
        assert_eq!(PadKind::of_category("Xbox One"), PadKind::Xbox);
        assert_eq!(
            PadKind::of_category("Switch Pro Controller"),
            PadKind::Nintendo
        );
        assert_eq!(PadKind::of_category("MFi"), PadKind::Xbox);
    }

    #[test]
    fn nothing_is_connected_off_ios() {
        if !cfg!(target_os = "ios") {
            assert_eq!(read_pad(), None);
        }
    }
}
