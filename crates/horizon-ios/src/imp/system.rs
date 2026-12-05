//! The rest of the system: screenshots into Photos, the home screen's quick actions, the
//! volume buttons as game input, and an iPad's hardware mouse (locked pointer, GCMouse) and
//! keyboard (GCKeyboard).

use crate::{MouseState, QuickAction, VolumeStep};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Imp, NSObject, Sel};
use objc2::{ClassType, class, msg_send, sel};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::time::{Duration, Instant};

#[link(name = "MediaPlayer", kind = "framework")]
unsafe extern "C" {}

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    fn UIImageWriteToSavedPhotosAlbum(
        image: *mut AnyObject,
        target: *mut AnyObject,
        selector: *const c_void,
        context: *mut c_void,
    );
}

/// The app's key window (else its first), on the main thread.
pub(super) unsafe fn key_window() -> Option<*mut AnyObject> {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return None;
        }
        let windows: *mut AnyObject = msg_send![app, windows];
        if windows.is_null() {
            return None;
        }
        let count: usize = msg_send![windows, count];
        let mut found: *mut AnyObject = std::ptr::null_mut();
        for i in 0..count {
            let w: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            let key: Bool = msg_send![w, isKeyWindow];
            if found.is_null() || key.as_bool() {
                found = w;
            }
            if key.as_bool() {
                break;
            }
        }
        (!found.is_null()).then_some(found)
    }
}

// ---- Photos ----

pub fn save_to_photos(path: &std::path::Path) -> bool {
    // Safety: UIKit's documented class method and C function, with a valid path; a nil target
    // asks for no callback.
    unsafe {
        let file = NSString::from_str(&path.to_string_lossy());
        let image: *mut AnyObject = msg_send![class!(UIImage), imageWithContentsOfFile: &*file];
        if image.is_null() {
            return false;
        }
        UIImageWriteToSavedPhotosAlbum(
            image,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
        );
    }
    true
}

// ---- quick actions ----

/// The quick action iOS opened the app with (or sent while it ran), not yet taken.
static SHORTCUT: Mutex<Option<QuickAction>> = Mutex::new(None);

fn note_shortcut(item: *mut AnyObject) {
    if item.is_null() {
        return;
    }
    // Safety: a UIApplicationShortcutItem; `type` is an NSString.
    let kind: Option<Retained<NSString>> = unsafe { msg_send![item, type] };
    note_kind(kind.map(|k| k.to_string()));
}

/// A quick action's or Siri suggestion's (NSUserActivity's) type: `<bundle id>.continue-world`
/// or `.join-server`.
fn note_kind(kind: Option<String>) {
    let action = match kind.as_deref() {
        Some(k) if k.ends_with("continue-world") => QuickAction::ContinueWorld,
        Some(k) if k.ends_with("join-server") => QuickAction::JoinServer,
        _ => return,
    };
    log::info!("quick action: {action:?}");
    *SHORTCUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(action);
}

/// An opened URL that is an invite link (`horizonmc://join?server=…`): noted as a quick
/// action that joins it. Safety: `url` is an NSURL or null.
pub(super) unsafe fn note_url(url: *mut AnyObject) -> bool {
    if url.is_null() {
        return false;
    }
    // Safety: NSURL's absoluteString.
    let text: Option<Retained<NSString>> = unsafe { msg_send![url, absoluteString] };
    let text = text.map(|t| t.to_string()).unwrap_or_default();
    // The home screen widget: Continue (the world played last).
    if text.trim_end_matches('/') == crate::CONTINUE_LINK {
        log::info!("widget: continue");
        *SHORTCUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(QuickAction::ContinueWorld);
        return true;
    }
    let Some(address) = crate::parse_invite(&text) else {
        return false;
    };
    log::info!("invite link opened");
    *SHORTCUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(QuickAction::Join(address));
    true
}

/// `-application:performActionForShortcutItem:completionHandler:` (the app was running).
extern "C-unwind" fn perform_shortcut(
    _this: &AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    item: *mut AnyObject,
    handler: *mut block2::DynBlock<dyn Fn(Bool)>,
) {
    note_shortcut(item);
    // Safety: UIKit's completion handler, called once.
    if let Some(handler) = unsafe { handler.as_ref() } {
        handler.call((Bool::YES,));
    }
}

/// `-application:continueUserActivity:restorationHandler:`: a Siri suggestion or Spotlight
/// result was tapped.
extern "C-unwind" fn continue_activity(
    _this: &AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    activity: *mut AnyObject,
    _handler: *mut AnyObject,
) -> Bool {
    if activity.is_null() {
        return Bool::NO;
    }
    // Safety: an NSUserActivity; `activityType` is an NSString.
    let kind: Option<Retained<NSString>> = unsafe { msg_send![activity, activityType] };
    note_kind(kind.map(|k| k.to_string()));
    Bool::YES
}

/// `UIApplicationDidFinishLaunchingNotification`: a cold start from a quick action carries it
/// in the launch options.
extern "C-unwind" fn launched(_this: &AnyObject, _cmd: Sel, note: *mut AnyObject) {
    // Safety: an NSNotification; its userInfo is the launch options dictionary (or nil).
    unsafe {
        let info: *mut AnyObject = msg_send![note, userInfo];
        if info.is_null() {
            return;
        }
        // A cold start from an invite link.
        let key = NSString::from_str("UIApplicationLaunchOptionsURLKey");
        let url: *mut AnyObject = msg_send![info, objectForKey: &*key];
        note_url(url);
        let key = NSString::from_str("UIApplicationLaunchOptionsShortcutItemKey");
        let item: *mut AnyObject = msg_send![info, objectForKey: &*key];
        note_shortcut(item);
        // A cold start from a Siri suggestion.
        let key = NSString::from_str("UIApplicationLaunchOptionsUserActivityDictionaryKey");
        let activity: *mut AnyObject = msg_send![info, objectForKey: &*key];
        if !activity.is_null() {
            let key = NSString::from_str("UIApplicationLaunchOptionsUserActivityTypeKey");
            let kind: Option<Retained<NSString>> = msg_send![activity, objectForKey: &*key];
            note_kind(kind.map(|k| k.to_string()));
        }
    }
}

/// Before `UIApplicationMain`: listen for the launch, which tells of a quick action.
pub fn early_setup() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    // Safety: a new NSObject subclass with one `v@:@` method, an instance kept for the app's
    // life, registered with the default notification centre.
    unsafe {
        let class = match AnyClass::get(c"HorizonLaunchWatcher") {
            Some(c) => c,
            None => {
                let Some(mut builder) = ClassBuilder::new(c"HorizonLaunchWatcher", NSObject::class())
                else {
                    return;
                };
                builder.add_method(
                    sel!(launched:),
                    launched as extern "C-unwind" fn(_, _, _),
                );
                builder.register()
            }
        };
        let watcher: Option<Retained<AnyObject>> = msg_send![class, new];
        let Some(watcher) = watcher else {
            return;
        };
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name = NSString::from_str("UIApplicationDidFinishLaunchingNotification");
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![
            center,
            addObserver: &*watcher,
            selector: sel!(launched:),
            name: &*name,
            object: none
        ];
        std::mem::forget(watcher);
    }
}

/// Once the app delegate is there (`watch_opened_files` sets one): quick actions while the
/// app runs reach it.
pub fn watch_shortcuts() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let selector = sel!(application:performActionForShortcutItem:completionHandler:);
    // Safety: the method's signature is `void (id, SEL, UIApplication *, UIApplicationShortcutItem *,
    // void (^)(BOOL))`, "v@:@@@?"; added to the delegate's class when it lacks it.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let delegate: *mut AnyObject = msg_send![app, delegate];
        if delegate.is_null() {
            log::warn!("no app delegate: quick actions only work from a cold start");
            return;
        }
        let class = (*delegate).class() as *const AnyClass as *mut AnyClass;
        let continues = sel!(application:continueUserActivity:restorationHandler:);
        let responds: Bool = msg_send![delegate, respondsToSelector: continues];
        if !responds.as_bool() {
            let imp: Imp = std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut AnyObject, *mut AnyObject) -> Bool,
                Imp,
            >(continue_activity);
            objc2::ffi::class_addMethod(class, continues, imp, c"B@:@@@?".as_ptr());
        }
        let responds: Bool = msg_send![delegate, respondsToSelector: selector];
        if responds.as_bool() {
            return;
        }
        let imp: Imp = std::mem::transmute::<
            extern "C-unwind" fn(
                &AnyObject,
                Sel,
                *mut AnyObject,
                *mut AnyObject,
                *mut block2::DynBlock<dyn Fn(Bool)>,
            ),
            Imp,
        >(perform_shortcut);
        objc2::ffi::class_addMethod(class, selector, imp, c"v@:@@@?".as_ptr());
    }
}

pub fn take_quick_action() -> Option<QuickAction> {
    SHORTCUT.lock().unwrap_or_else(|e| e.into_inner()).take()
}

// ---- volume buttons ----

struct Volume {
    /// The hidden MPVolumeView (its being on screen hides iOS's volume pop-up) and its slider.
    view: *mut AnyObject,
    slider: *mut AnyObject,
    /// The volume the buttons are put back to after each press.
    base: f32,
    /// Readings right after putting it back are the reset arriving, not presses.
    quiet_until: Instant,
}
// Safety: only touched on the main thread.
unsafe impl Send for Volume {}

static VOLUME: Mutex<Option<Volume>> = Mutex::new(None);

unsafe fn output_volume() -> Option<f32> {
    unsafe {
        let class = AnyClass::get(c"AVAudioSession")?;
        let session: *mut AnyObject = msg_send![class, sharedInstance];
        if session.is_null() {
            return None;
        }
        let v: f32 = msg_send![session, outputVolume];
        Some(v)
    }
}

unsafe fn set_slider(slider: *mut AnyObject, value: f32) {
    unsafe {
        let _: () = msg_send![slider, setValue: value, animated: Bool::NO];
        // UIControlEventValueChanged: the view sets the system volume.
        let _: () = msg_send![slider, sendActionsForControlEvents: 1usize << 12];
    }
}

pub fn set_volume_buttons(on: bool) {
    let mut guard = VOLUME.lock().unwrap_or_else(|e| e.into_inner());
    // Safety: UIKit and MediaPlayer on the main thread; the view is retained while kept.
    unsafe {
        if !on {
            if let Some(v) = guard.take() {
                let _: () = msg_send![v.view, removeFromSuperview];
                let _ = Retained::from_raw(v.view);
            }
            return;
        }
        if guard.is_some() {
            return;
        }
        let Some(window) = key_window() else {
            return;
        };
        let Some(class) = AnyClass::get(c"MPVolumeView") else {
            return;
        };
        let view: Option<Retained<AnyObject>> = msg_send![class, new];
        let Some(view) = view else {
            return;
        };
        let _: () = msg_send![&*view, setAlpha: 0.0001f64];
        let _: () = msg_send![&*view, setUserInteractionEnabled: Bool::NO];
        let _: () = msg_send![window, addSubview: &*view];
        let view = Retained::into_raw(view);
        // The slider among its subviews.
        let mut slider: *mut AnyObject = std::ptr::null_mut();
        let subviews: *mut AnyObject = msg_send![view, subviews];
        let slider_class = class!(UISlider);
        if !subviews.is_null() {
            let count: usize = msg_send![subviews, count];
            for i in 0..count {
                let s: *mut AnyObject = msg_send![subviews, objectAtIndex: i];
                let is: Bool = msg_send![s, isKindOfClass: slider_class];
                if is.as_bool() {
                    slider = s;
                    break;
                }
            }
        }
        if slider.is_null() {
            log::warn!("volume buttons: MPVolumeView has no slider");
            let _: () = msg_send![view, removeFromSuperview];
            let _ = Retained::from_raw(view);
            return;
        }
        // Room for a press either way.
        let now = output_volume().unwrap_or(0.5);
        let base = now.clamp(0.125, 0.875);
        if (base - now).abs() > 0.001 {
            set_slider(slider, base);
        }
        *guard = Some(Volume {
            view,
            slider,
            base,
            quiet_until: Instant::now() + Duration::from_millis(300),
        });
    }
}

pub fn take_volume_step() -> Option<VolumeStep> {
    let mut guard = VOLUME.lock().unwrap_or_else(|e| e.into_inner());
    let v = guard.as_mut()?;
    // Safety: on the main thread, with the kept slider.
    unsafe {
        let now = output_volume()?;
        if Instant::now() < v.quiet_until {
            return None;
        }
        let step = if now > v.base + 0.01 {
            VolumeStep::Up
        } else if now < v.base - 0.01 {
            VolumeStep::Down
        } else {
            return None;
        };
        set_slider(v.slider, v.base);
        v.quiet_until = Instant::now() + Duration::from_millis(150);
        Some(step)
    }
}

// ---- iPad mouse and keyboard ----

/// The pointer is locked to the game (a world in play): `prefersPointerLocked` says so.
static POINTER_LOCKED: AtomicBool = AtomicBool::new(false);

extern "C-unwind" fn prefers_pointer_locked(_this: &AnyObject, _cmd: Sel) -> Bool {
    Bool::new(POINTER_LOCKED.load(Ordering::Relaxed))
}

pub fn set_pointer_locked(on: bool) {
    if POINTER_LOCKED.swap(on, Ordering::Relaxed) == on {
        return;
    }
    static ADDED: AtomicBool = AtomicBool::new(false);
    // Safety: winit's view controller class gets `prefersPointerLocked` ("B@:"), overriding
    // UIViewController's; then UIKit is asked to read it again (iOS 14+), on the main thread.
    unsafe {
        let Some(window) = key_window() else {
            return;
        };
        let controller: *mut AnyObject = msg_send![window, rootViewController];
        if controller.is_null() {
            return;
        }
        if !ADDED.swap(true, Ordering::Relaxed) {
            let class = (*controller).class() as *const AnyClass as *mut AnyClass;
            let imp: Imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel) -> Bool, Imp>(
                prefers_pointer_locked,
            );
            objc2::ffi::class_addMethod(class, sel!(prefersPointerLocked), imp, c"B@:".as_ptr());
        }
        let responds: Bool =
            msg_send![controller, respondsToSelector: sel!(setNeedsUpdateOfPrefersPointerLocked)];
        if responds.as_bool() {
            let _: () = msg_send![controller, setNeedsUpdateOfPrefersPointerLocked];
        }
    }
}

/// Mouse movement and scrolling since the last poll (the handlers add, `poll_mouse` takes).
static MOTION: Mutex<[f64; 3]> = Mutex::new([0.0; 3]);
/// The mouse the handlers are on.
static MOUSE: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());

pub fn poll_mouse() -> Option<MouseState> {
    // Safety: GameController's documented class method and properties on the main thread;
    // the handler blocks are copied by the framework.
    unsafe {
        let mouse: *mut AnyObject = msg_send![class!(GCMouse), current];
        if mouse.is_null() {
            MOUSE.store(std::ptr::null_mut(), Ordering::Relaxed);
            return None;
        }
        let input: *mut AnyObject = msg_send![mouse, mouseInput];
        if input.is_null() {
            return None;
        }
        if MOUSE.swap(mouse, Ordering::Relaxed) != mouse {
            let moved = RcBlock::new(|_input: *mut AnyObject, dx: f32, dy: f32| {
                let mut m = MOTION.lock().unwrap_or_else(|e| e.into_inner());
                m[0] += f64::from(dx);
                // GameController's y goes up; the screen's down.
                m[1] -= f64::from(dy);
            });
            let _: () = msg_send![input, setMouseMovedHandler: &*moved];
            let scroll: *mut AnyObject = msg_send![input, scroll];
            if !scroll.is_null() {
                let scrolled = RcBlock::new(|_pad: *mut AnyObject, _x: f32, y: f32| {
                    MOTION.lock().unwrap_or_else(|e| e.into_inner())[2] += f64::from(y);
                });
                let _: () = msg_send![scroll, setValueChangedHandler: &*scrolled];
            }
        }
        let pressed = |button: *mut AnyObject| -> bool {
            if button.is_null() {
                return false;
            }
            let on: Bool = msg_send![button, isPressed];
            on.as_bool()
        };
        let left: *mut AnyObject = msg_send![input, leftButton];
        let right: *mut AnyObject = msg_send![input, rightButton];
        let middle: *mut AnyObject = msg_send![input, middleButton];
        let mut motion = MOTION.lock().unwrap_or_else(|e| e.into_inner());
        let state = MouseState {
            delta: (motion[0], motion[1]),
            scroll: motion[2],
            buttons: [pressed(left), pressed(right), pressed(middle)],
        };
        *motion = [0.0; 3];
        Some(state)
    }
}

/// The HID usage codes of the keys held on a hardware keyboard (`None` without one).
pub fn keys_down(codes: &[u16]) -> Option<Vec<u16>> {
    // Safety: GameController's documented class method and methods on the main thread.
    unsafe {
        let keyboard: *mut AnyObject = msg_send![class!(GCKeyboard), coalescedKeyboard];
        if keyboard.is_null() {
            return None;
        }
        let input: *mut AnyObject = msg_send![keyboard, keyboardInput];
        if input.is_null() {
            return None;
        }
        let any: Bool = msg_send![input, isAnyKeyPressed];
        if !any.as_bool() {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        for &code in codes {
            let button: *mut AnyObject = msg_send![input, buttonForKeyCode: code as isize];
            if button.is_null() {
                continue;
            }
            let on: Bool = msg_send![button, isPressed];
            if on.as_bool() {
                out.push(code);
            }
        }
        Some(out)
    }
}
