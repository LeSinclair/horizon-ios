//! Haptics (`UIImpactFeedbackGenerator`, `UISelectionFeedbackGenerator`) and Core Motion's device
//! motion for gyro aiming.

use crate::{Haptic, Motion};
use objc2::msg_send;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use std::sync::atomic::{AtomicPtr, Ordering};

#[link(name = "CoreMotion", kind = "framework")]
unsafe extern "C" {}

/// The light, medium and heavy impact generators and the selection one, made on first use and
/// kept for the app's life. Only touched on the main thread.
static GENERATORS: [AtomicPtr<AnyObject>; 4] = [const { AtomicPtr::new(std::ptr::null_mut()) }; 4];

fn generator(kind: Haptic) -> Option<*mut AnyObject> {
    let slot = &GENERATORS[kind as usize];
    let existing = slot.load(Ordering::Acquire);
    if !existing.is_null() {
        return Some(existing);
    }
    // Safety: UIKit's classes, messaged on the main thread; the generator is kept forever.
    let made: Option<Retained<AnyObject>> = unsafe {
        match kind {
            Haptic::Selection => {
                let class = AnyClass::get(c"UISelectionFeedbackGenerator")?;
                msg_send![class, new]
            }
            _ => {
                let class = AnyClass::get(c"UIImpactFeedbackGenerator")?;
                // UIImpactFeedbackStyleLight, Medium, Heavy.
                let style: isize = match kind {
                    Haptic::Light => 0,
                    Haptic::Medium => 1,
                    _ => 2,
                };
                let alloc: Allocated<AnyObject> = msg_send![class, alloc];
                msg_send![alloc, initWithStyle: style]
            }
        }
    };
    let raw = Retained::into_raw(made?);
    // Safety: a live generator.
    unsafe {
        let _: () = msg_send![raw, prepare];
    }
    slot.store(raw, Ordering::Release);
    Some(raw)
}

pub fn haptic(kind: Haptic) {
    let Some(g) = generator(kind) else {
        return;
    };
    // Safety: a live generator, on the main thread.
    unsafe {
        if kind == Haptic::Selection {
            let _: () = msg_send![g, selectionChanged];
        } else {
            let _: () = msg_send![g, impactOccurred];
        }
        // Keeps the Taptic Engine ready for the next tap.
        let _: () = msg_send![g, prepare];
    }
}

/// The motion manager (Apple asks for one per app), made on first use and kept.
static MANAGER: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());

pub fn set_gyro(on: bool) -> bool {
    let mut manager = MANAGER.load(Ordering::Acquire);
    if manager.is_null() {
        if !on {
            return false;
        }
        let Some(class) = AnyClass::get(c"CMMotionManager") else {
            return false;
        };
        // Safety: Core Motion's class; the manager is kept forever.
        let made: Option<Retained<AnyObject>> = unsafe { msg_send![class, new] };
        let Some(made) = made else {
            return false;
        };
        manager = Retained::into_raw(made);
        MANAGER.store(manager, Ordering::Release);
    }
    // Safety: a live motion manager.
    unsafe {
        let available: Bool = msg_send![manager, isDeviceMotionAvailable];
        if !available.as_bool() {
            return false;
        }
        let active: Bool = msg_send![manager, isDeviceMotionActive];
        if on && !active.as_bool() {
            let _: () = msg_send![manager, setDeviceMotionUpdateInterval: 1.0f64 / 120.0];
            let _: () = msg_send![manager, startDeviceMotionUpdates];
        } else if !on && active.as_bool() {
            let _: () = msg_send![manager, stopDeviceMotionUpdates];
        }
    }
    true
}

/// `CMRotationRate` and `CMAcceleration`: three doubles.
#[repr(C)]
#[derive(Clone, Copy)]
struct Vector {
    x: f64,
    y: f64,
    z: f64,
}
// Safety: three doubles, as Core Motion declares both (anonymous) structs.
unsafe impl objc2::Encode for Vector {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
        "?",
        &[
            <f64 as objc2::Encode>::ENCODING,
            <f64 as objc2::Encode>::ENCODING,
            <f64 as objc2::Encode>::ENCODING,
        ],
    );
}

pub fn motion() -> Option<Motion> {
    let manager = MANAGER.load(Ordering::Acquire);
    if manager.is_null() {
        return None;
    }
    // Safety: a live motion manager; `deviceMotion` is nil until the first reading.
    unsafe {
        let device: *mut AnyObject = msg_send![manager, deviceMotion];
        if device.is_null() {
            return None;
        }
        let rate: Vector = msg_send![device, rotationRate];
        let gravity: Vector = msg_send![device, gravity];
        Some(Motion {
            rate: [rate.x, rate.y, rate.z],
            gravity: [gravity.x, gravity.y, gravity.z],
        })
    }
}
