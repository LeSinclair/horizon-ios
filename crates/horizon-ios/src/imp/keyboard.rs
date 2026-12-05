//! The on-screen keyboard's height, so the chat can sit above it: UIKit's keyboard frame
//! notifications, watched from the first ask on.

use super::files::Rect;
use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The keyboard's height over the bottom of the screen, in pixels (f32 bits); 0 while hidden.
static HEIGHT: AtomicU32 = AtomicU32::new(0);
static WATCHING: AtomicBool = AtomicBool::new(false);

/// Pixels the on-screen keyboard covers at the bottom of the screen (0: none).
pub fn keyboard_height() -> f32 {
    if !WATCHING.swap(true, Ordering::Relaxed) {
        watch();
    }
    f32::from_bits(HEIGHT.load(Ordering::Relaxed))
}

fn watch() {
    // Safety: Foundation's documented observer API on the main thread; the block is copied by
    // NSNotificationCenter, the returned observer token is kept for the app's life.
    unsafe {
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        if center.is_null() {
            return;
        }
        let changed = RcBlock::new(|note: *mut AnyObject| {
            if note.is_null() {
                return;
            }
            let info: *mut AnyObject = msg_send![note, userInfo];
            if info.is_null() {
                return;
            }
            let key = NSString::from_str("UIKeyboardFrameEndUserInfoKey");
            let value: *mut AnyObject = msg_send![info, objectForKey: &*key];
            if value.is_null() {
                return;
            }
            let frame: Rect = msg_send![value, CGRectValue];
            let screen: *mut AnyObject = msg_send![class!(UIScreen), mainScreen];
            let bounds: Rect = msg_send![screen, bounds];
            let scale: f64 = msg_send![screen, nativeScale];
            let covered = (bounds.size.height - frame.origin.y).clamp(0.0, bounds.size.height);
            HEIGHT.store(((covered * scale) as f32).to_bits(), Ordering::Relaxed);
        });
        let hidden = RcBlock::new(|_note: *mut AnyObject| {
            HEIGHT.store(0f32.to_bits(), Ordering::Relaxed);
        });
        let none: *const AnyObject = std::ptr::null();
        for (name, block) in [
            ("UIKeyboardWillChangeFrameNotification", &changed),
            ("UIKeyboardWillHideNotification", &hidden),
        ] {
            let name = NSString::from_str(name);
            let token: *mut AnyObject = msg_send![
                center,
                addObserverForName: &*name,
                object: none,
                queue: none,
                usingBlock: &**block
            ];
            if !token.is_null() {
                let _: *mut AnyObject = msg_send![token, retain];
            }
        }
    }
}
