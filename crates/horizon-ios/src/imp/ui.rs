//! iOS settings the game follows (Reduce Motion, dark mode, the preferred language), an iPad's
//! ⌘ key commands (listed when ⌘ is held), Siri suggestions (NSUserActivity), and the phone's
//! companion screen while the game shows on an external display.

use super::files::{Point, Rect, Size};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::NSString;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    fn UIAccessibilityIsReduceMotionEnabled() -> Bool;
}

pub fn reduce_motion() -> bool {
    // Safety: a plain UIKit query.
    unsafe { UIAccessibilityIsReduceMotionEnabled() }.as_bool()
}

/// Dark mode (UITraitCollection.currentTraitCollection.userInterfaceStyle == dark).
pub fn dark_mode() -> Option<bool> {
    // Safety: iOS 13+'s class property; UIUserInterfaceStyle is NSInteger (1 light, 2 dark).
    unsafe {
        let class = AnyClass::get(c"UITraitCollection")?;
        let traits: *mut AnyObject = msg_send![class, currentTraitCollection];
        if traits.is_null() {
            return None;
        }
        let style: isize = msg_send![traits, userInterfaceStyle];
        match style {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }
}

/// The first of the user's preferred languages (`de-DE`, `en-GB`, `pt-BR`…).
pub fn preferred_language() -> Option<String> {
    // Safety: NSLocale.preferredLanguages is an NSArray of NSString.
    unsafe {
        let list: *mut AnyObject = msg_send![class!(NSLocale), preferredLanguages];
        if list.is_null() {
            return None;
        }
        let first: Option<Retained<NSString>> = msg_send![list, firstObject];
        first.map(|s| s.to_string())
    }
}

// ---- ⌘ key commands ----

/// The commands offered: key, title (the game's `horizon-ctl key` name is chosen by the caller).
static COMMANDS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static PRESSED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// UIKeyModifierCommand.
const COMMAND: isize = 1 << 20;

/// `-keyCommands` on the root view controller.
extern "C-unwind" fn key_commands(_this: &AnyObject, _cmd: Sel) -> *mut AnyObject {
    let commands = COMMANDS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Safety: UIKeyCommand's class constructor and UICommand's title (iOS 13+); an autoreleased
    // NSMutableArray returned, as UIKit expects.
    unsafe {
        let array: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        let Some(class) = AnyClass::get(c"UIKeyCommand") else {
            return array;
        };
        for (input, title) in commands {
            let input = NSString::from_str(&input);
            let command: *mut AnyObject = msg_send![
                class,
                keyCommandWithInput: &*input,
                modifierFlags: COMMAND,
                action: sel!(horizonKeyCommand:)
            ];
            if command.is_null() {
                continue;
            }
            let _: () = msg_send![command, setTitle: &*NSString::from_str(&title)];
            let priority: Bool = msg_send![command, respondsToSelector: sel!(setWantsPriorityOverSystemBehavior:)];
            if priority.as_bool() {
                let _: () = msg_send![command, setWantsPriorityOverSystemBehavior: Bool::YES];
            }
            let _: () = msg_send![array, addObject: command];
        }
        array
    }
}

/// The action every key command sends.
extern "C-unwind" fn key_command(_this: &AnyObject, _cmd: Sel, command: *mut AnyObject) {
    if command.is_null() {
        return;
    }
    // Safety: a UIKeyCommand; `input` is an NSString.
    let input: Option<Retained<NSString>> = unsafe { msg_send![command, input] };
    if let Some(input) = input {
        PRESSED.lock().unwrap_or_else(|e| e.into_inner()).push(input.to_string());
    }
}

/// The root view controller (winit's), on the main thread.
unsafe fn root_controller() -> Option<*mut AnyObject> {
    unsafe {
        let window = super::system::key_window()?;
        let c: *mut AnyObject = msg_send![window, rootViewController];
        (!c.is_null()).then_some(c)
    }
}

/// Offer ⌘ + each key with its title (held ⌘ lists them on an iPad).
pub fn set_key_commands(commands: &[(&str, &str)]) {
    *COMMANDS.lock().unwrap_or_else(|e| e.into_inner()) =
        commands.iter().map(|(k, t)| ((*k).to_owned(), (*t).to_owned())).collect();
    static ADDED: AtomicBool = AtomicBool::new(false);
    if ADDED.load(Ordering::Relaxed) {
        return;
    }
    // Safety: winit's view controller class gets `keyCommands` ("@@:") and the action
    // ("v@:@"); it can become first responder so that UIKit asks it.
    unsafe {
        let Some(controller) = root_controller() else {
            return;
        };
        ADDED.store(true, Ordering::Relaxed);
        let class = (*controller).class() as *const AnyClass as *mut AnyClass;
        let list: Imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel) -> *mut AnyObject, Imp>(key_commands);
        objc2::ffi::class_addMethod(class, sel!(keyCommands), list, c"@@:".as_ptr());
        let action: Imp =
            std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject), Imp>(key_command);
        objc2::ffi::class_addMethod(class, sel!(horizonKeyCommand:), action, c"v@:@".as_ptr());
        let yes: Imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel) -> Bool, Imp>(always_yes);
        objc2::ffi::class_addMethod(class, sel!(canBecomeFirstResponder), yes, c"B@:".as_ptr());
        let first: *mut AnyObject = {
            let window = super::system::key_window().unwrap_or(std::ptr::null_mut());
            if window.is_null() { std::ptr::null_mut() } else { msg_send![window, firstResponder] }
        };
        if first.is_null() {
            let _: Bool = msg_send![controller, becomeFirstResponder];
        }
    }
}

extern "C-unwind" fn always_yes(_this: &AnyObject, _cmd: Sel) -> Bool {
    Bool::YES
}

pub fn take_key_commands() -> Vec<String> {
    std::mem::take(&mut *PRESSED.lock().unwrap_or_else(|e| e.into_inner()))
}

// ---- Siri suggestions ----

/// The activity made current last (kept so that it stays current).
static ACTIVITY: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());

/// Tell iOS what the player does now (`continue-world` or `join-server`), titled for Siri
/// suggestions and Spotlight; a tap on the suggestion opens the app as the quick action does.
pub fn donate_activity(kind: &str, title: &str) {
    // Safety: NSUserActivity's documented initialiser and properties, on the main thread; the
    // type is the bundle id plus `kind`, listed in Info.plist's NSUserActivityTypes.
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let id: Option<Retained<NSString>> = msg_send![bundle, bundleIdentifier];
        let Some(id) = id else {
            return;
        };
        let kind = NSString::from_str(&format!("{id}.{kind}"));
        let Some(class) = AnyClass::get(c"NSUserActivity") else {
            return;
        };
        let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
        let activity: Option<Retained<AnyObject>> = msg_send![alloc, initWithActivityType: &*kind];
        let Some(activity) = activity else {
            return;
        };
        let _: () = msg_send![&*activity, setTitle: &*NSString::from_str(title)];
        let _: () = msg_send![&*activity, setEligibleForSearch: Bool::YES];
        let prediction: Bool = msg_send![&*activity, respondsToSelector: sel!(setEligibleForPrediction:)];
        if prediction.as_bool() {
            let _: () = msg_send![&*activity, setEligibleForPrediction: Bool::YES];
            let _: () = msg_send![&*activity, setSuggestedInvocationPhrase: &*NSString::from_str(title)];
        }
        let _: () = msg_send![&*activity, becomeCurrent];
        let raw = Retained::into_raw(activity);
        let old = ACTIVITY.swap(raw, Ordering::AcqRel);
        if !old.is_null() {
            let _: () = msg_send![old, invalidate];
            drop(Retained::from_raw(old));
        }
    }
}

// ---- Companion screen ----

struct Companion {
    window: *mut AnyObject,
    label: *mut AnyObject,
}
// Safety: only touched on the main thread (the game's loop).
unsafe impl Send for Companion {}
static COMPANION: Mutex<Option<Companion>> = Mutex::new(None);

/// Show `text` full screen on the phone (the game is on an external display), or hide it.
pub fn set_companion(text: Option<&str>) {
    let mut guard = COMPANION.lock().unwrap_or_else(|e| e.into_inner());
    // Safety: UIKit views made and changed on the main thread; the window and label are kept
    // retained while shown, released when hidden.
    unsafe {
        let Some(text) = text else {
            if let Some(c) = guard.take() {
                let _: () = msg_send![c.window, setHidden: Bool::YES];
                drop(Retained::from_raw(c.label));
                drop(Retained::from_raw(c.window));
            }
            return;
        };
        if guard.is_none() {
            let screen: *mut AnyObject = msg_send![class!(UIScreen), mainScreen];
            let bounds: Rect = msg_send![screen, bounds];
            let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class!(UIWindow), alloc];
            let window: Option<Retained<AnyObject>> = msg_send![alloc, initWithFrame: bounds];
            let Some(window) = window else {
                return;
            };
            let black: *mut AnyObject = msg_send![class!(UIColor), blackColor];
            let _: () = msg_send![&*window, setBackgroundColor: black];
            let _: () = msg_send![&*window, setScreen: screen];
            let inset = Rect {
                origin: Point { x: 24.0, y: 48.0 },
                size: Size { width: bounds.size.width - 48.0, height: bounds.size.height - 96.0 },
            };
            let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class!(UILabel), alloc];
            let label: Option<Retained<AnyObject>> = msg_send![alloc, initWithFrame: inset];
            let Some(label) = label else {
                return;
            };
            let ivory: *mut AnyObject =
                msg_send![class!(UIColor), colorWithRed: 0.98f64, green: 0.976f64, blue: 0.96f64, alpha: 1.0f64];
            let _: () = msg_send![&*label, setTextColor: ivory];
            let _: () = msg_send![&*label, setNumberOfLines: 0isize];
            let font: *mut AnyObject =
                msg_send![class!(UIFont), monospacedSystemFontOfSize: 15.0f64, weight: 0.0f64];
            if !font.is_null() {
                let _: () = msg_send![&*label, setFont: font];
            }
            // Flexible width and height.
            let _: () = msg_send![&*label, setAutoresizingMask: 18usize];
            let _: () = msg_send![&*window, addSubview: &*label];
            let _: () = msg_send![&*window, setHidden: Bool::NO];
            *guard = Some(Companion { window: Retained::into_raw(window), label: Retained::into_raw(label) });
        }
        if let Some(c) = guard.as_ref() {
            let _: () = msg_send![c.label, setText: &*NSString::from_str(text)];
        }
    }
}

// ---- Invites ----

#[repr(C)]
#[derive(Clone, Copy)]
struct AffineTransform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}
// Safety: CGAffineTransform's layout and encoding (six CGFloats).
unsafe impl objc2::encode::Encode for AffineTransform {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
        "CGAffineTransform",
        &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING],
    );
}

/// A CGImageRef (a Core Foundation object).
#[repr(transparent)]
#[derive(Clone, Copy)]
struct CgImage(*mut std::ffi::c_void);
// Safety: a pointer to the opaque CGImage struct.
unsafe impl objc2::encode::Encode for CgImage {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGImage", &[]));
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageRelease(image: *mut std::ffi::c_void);
}
#[link(name = "CoreImage", kind = "framework")]
unsafe extern "C" {}

/// `text` as a QR code (Core Image's generator), a sharp UIImage about 400 points wide.
unsafe fn qr_image(text: &str) -> Option<Retained<AnyObject>> {
    unsafe {
        let name = NSString::from_str("CIQRCodeGenerator");
        let filter: *mut AnyObject = msg_send![AnyClass::get(c"CIFilter")?, filterWithName: &*name];
        if filter.is_null() {
            return None;
        }
        let bytes = text.as_bytes();
        let data: *mut AnyObject =
            msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
        let _: () = msg_send![filter, setValue: data, forKey: &*NSString::from_str("inputMessage")];
        let _: () = msg_send![filter, setValue: &*NSString::from_str("M"), forKey: &*NSString::from_str("inputCorrectionLevel")];
        let small: *mut AnyObject = msg_send![filter, outputImage];
        if small.is_null() {
            return None;
        }
        let extent: Rect = msg_send![small, extent];
        let scale = (400.0 / extent.size.width.max(1.0)).floor().max(1.0);
        let big: *mut AnyObject = msg_send![
            small,
            imageByApplyingTransform: AffineTransform { a: scale, b: 0.0, c: 0.0, d: scale, tx: 0.0, ty: 0.0 }
        ];
        if big.is_null() {
            return None;
        }
        let context: *mut AnyObject = msg_send![AnyClass::get(c"CIContext")?, context];
        if context.is_null() {
            return None;
        }
        let extent: Rect = msg_send![big, extent];
        let cg: CgImage = msg_send![context, createCGImage: big, fromRect: extent];
        if cg.0.is_null() {
            return None;
        }
        let image: Option<Retained<AnyObject>> = msg_send![class!(UIImage), imageWithCGImage: cg];
        CGImageRelease(cg.0);
        image
    }
}

/// The share sheet with an invite: `message` (with the link in it) and a QR code of `link`
/// that a friend's camera opens. On the main thread.
pub fn share_invite(message: &str, link: &str) -> bool {
    // Safety: UIKit's documented classes, on the main thread; the array keeps its items.
    unsafe {
        let Some(top) = super::files::top_controller() else {
            return false;
        };
        let items: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        let _: () = msg_send![items, addObject: &*NSString::from_str(message)];
        if let Some(qr) = qr_image(link) {
            let _: () = msg_send![items, addObject: &*qr];
        }
        super::files::present_share(top, items)
    }
}
