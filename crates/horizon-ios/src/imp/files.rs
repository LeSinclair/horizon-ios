//! Worlds in and out: a file shared through the share sheet (`UIActivityViewController`: AirDrop,
//! Files, Messages), and .zip files opened with Horizon (AirDrop's "Open with", Files' share
//! button), copied into the saves folder, where the world list unpacks them.

use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, ClassBuilder, Imp, NSObject, Sel};
use objc2::{ClassType, class, msg_send, sel};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where opened files go (the saves folder), once `watch_opened_files` was called.
static TARGET: Mutex<Option<PathBuf>> = Mutex::new(None);
/// A file came in since the last `take_opened`.
static OPENED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Point {
    pub(super) x: f64,
    pub(super) y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Size {
    pub(super) width: f64,
    pub(super) height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Rect {
    pub(super) origin: Point,
    pub(super) size: Size,
}
// Safety: CGPoint, CGSize and CGRect as UIKit lays them out on 64-bit (CGFloat = double).
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

/// The view controller on top: the key window's root, then whatever it presents.
///
/// Safety: on the main thread.
pub(super) unsafe fn top_controller() -> Option<*mut AnyObject> {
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
        let mut window: *mut AnyObject = std::ptr::null_mut();
        for i in 0..count {
            let w: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            let key: Bool = msg_send![w, isKeyWindow];
            if window.is_null() || key.as_bool() {
                window = w;
            }
            if key.as_bool() {
                break;
            }
        }
        if window.is_null() {
            return None;
        }
        let mut top: *mut AnyObject = msg_send![window, rootViewController];
        while !top.is_null() {
            let next: *mut AnyObject = msg_send![top, presentedViewController];
            if next.is_null() {
                break;
            }
            top = next;
        }
        (!top.is_null()).then_some(top)
    }
}

/// The share sheet for the file at `path`, over the game.
pub fn share_file(path: &Path) -> bool {
    // Safety: UIKit's documented classes and methods, on the main thread (the caller's
    // promise); the sheet is kept by the controller presenting it.
    unsafe {
        let Some(top) = top_controller() else {
            return false;
        };
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let items = NSArray::from_slice(&[&*url]);
        present_share(top, (&*items as *const NSArray<NSURL>).cast_mut().cast())
    }
}

/// The share sheet for `items` (an NSArray), over `top`. Safety: on the main thread.
pub(super) unsafe fn present_share(top: *mut AnyObject, items: *mut AnyObject) -> bool {
    unsafe {
        let none: *const AnyObject = std::ptr::null();
        let Some(class) = AnyClass::get(c"UIActivityViewController") else {
            return false;
        };
        let alloc: Allocated<AnyObject> = msg_send![class, alloc];
        let sheet: Option<Retained<AnyObject>> =
            msg_send![alloc, initWithActivityItems: items, applicationActivities: none];
        let Some(sheet) = sheet else {
            return false;
        };
        // On iPad the sheet is a popover: it needs a place to point at (the middle of the
        // screen, no arrow), or presenting it throws.
        let popover: *mut AnyObject = msg_send![&*sheet, popoverPresentationController];
        if !popover.is_null() {
            let view: *mut AnyObject = msg_send![top, view];
            if !view.is_null() {
                let bounds: Rect = msg_send![view, bounds];
                let middle = Rect {
                    origin: Point {
                        x: bounds.size.width / 2.0,
                        y: bounds.size.height / 2.0,
                    },
                    size: Size::default(),
                };
                let _: () = msg_send![popover, setSourceView: view];
                let _: () = msg_send![popover, setSourceRect: middle];
                let _: () = msg_send![popover, setPermittedArrowDirections: 0usize];
            }
        }
        let _: () =
            msg_send![top, presentViewController: &*sheet, animated: Bool::YES, completion: none];
    }
    true
}

/// A file opened with Horizon: a .zip is copied into the target folder (security-scoped URLs
/// are reached for the copy). Safety: `url` is an NSURL or null.
unsafe fn take_in(url: *mut AnyObject) -> bool {
    if url.is_null() {
        return false;
    }
    let Some(target) = TARGET.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return false;
    };
    // Safety: NSURL's documented methods.
    unsafe {
        let scoped: Bool = msg_send![url, startAccessingSecurityScopedResource];
        let path: Option<Retained<NSString>> = msg_send![url, path];
        let copied = path.is_some_and(|p| copy_in(Path::new(&p.to_string()), &target));
        if scoped.as_bool() {
            let _: () = msg_send![url, stopAccessingSecurityScopedResource];
        }
        if copied {
            OPENED.store(true, Ordering::Release);
        }
        copied
    }
}

/// Copies a .zip into `dir` under a name not taken yet; one in the app's own Inbox (where iOS
/// puts AirDropped files) moves.
fn copy_in(from: &Path, dir: &Path) -> bool {
    let zip = from
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let (Some(stem), true) = (from.file_stem().and_then(|s| s.to_str()), zip) else {
        log::warn!("opened file isn't a .zip: {}", from.display());
        return false;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let mut index = 0;
    let to = loop {
        let name = if index == 0 {
            format!("{stem}.zip")
        } else {
            format!("{stem} ({index}).zip")
        };
        let to = dir.join(name);
        if !to.exists() {
            break to;
        }
        index += 1;
    };
    match std::fs::copy(from, &to) {
        Ok(_) => {
            if from
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "Inbox")
            {
                let _ = std::fs::remove_file(from);
            }
            log::info!("opened {} -> {}", from.display(), to.display());
            true
        }
        Err(e) => {
            log::warn!("copying the opened {} failed: {e}", from.display());
            false
        }
    }
}

/// `-application:openURL:options:`.
extern "C-unwind" fn open_url(
    _this: &AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    url: *mut AnyObject,
    _options: *mut AnyObject,
) -> Bool {
    // An invite link (horizonmc://join?server=…) joins; anything else is a file.
    // Safety: UIKit passes the opened NSURL.
    if unsafe { super::system::note_url(url) } {
        return Bool::YES;
    }
    // Safety: as above.
    Bool::new(unsafe { take_in(url) })
}

/// From now on, .zip files opened with Horizon are copied into `saves`. winit sets no
/// application delegate, so one that only takes opened files becomes it (or the method is
/// added to the delegate someone else set).
pub fn watch_opened_files(saves: &Path) {
    *TARGET.lock().unwrap_or_else(|e| e.into_inner()) = Some(saves.to_path_buf());
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let selector = sel!(application:openURL:options:);
    // Safety: UIKit's documented class method and delegate property, on the main thread; the
    // delegate (a weak property) is kept for the app's life. The method's signature is
    // `BOOL (id, SEL, UIApplication *, NSURL *, NSDictionary *)`, "B@:@@@".
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let imp: Imp = std::mem::transmute::<
            extern "C-unwind" fn(
                &AnyObject,
                Sel,
                *mut AnyObject,
                *mut AnyObject,
                *mut AnyObject,
            ) -> Bool,
            Imp,
        >(open_url);
        let delegate: *mut AnyObject = msg_send![app, delegate];
        if !delegate.is_null() {
            let responds: Bool = msg_send![delegate, respondsToSelector: selector];
            if !responds.as_bool() {
                let class = (*delegate).class() as *const AnyClass as *mut AnyClass;
                objc2::ffi::class_addMethod(class, selector, imp, c"B@:@@@".as_ptr());
            }
            return;
        }
        let class = match AnyClass::get(c"HorizonAppDelegate") {
            Some(class) => class,
            None => {
                let Some(mut builder) = ClassBuilder::new(c"HorizonAppDelegate", NSObject::class())
                else {
                    return;
                };
                if let Some(protocol) = AnyProtocol::get(c"UIApplicationDelegate") {
                    builder.add_protocol(protocol);
                }
                builder.add_method(
                    selector,
                    open_url as extern "C-unwind" fn(_, _, _, _, _) -> _,
                );
                builder.register()
            }
        };
        let object: Option<Retained<AnyObject>> = msg_send![class, new];
        let Some(object) = object else {
            return;
        };
        let _: () = msg_send![app, setDelegate: &*object];
        std::mem::forget(object);
    }
}

/// Whether a file was opened with Horizon since the last call.
pub fn take_opened() -> bool {
    OPENED.swap(false, Ordering::AcqRel)
}

/// The world picker on screen's delegate (pickers keep their delegate weakly).
static PICKER_DELEGATE: Mutex<Option<KeptDelegate>> = Mutex::new(None);

// Only held, never read: it keeps the delegate alive.
struct KeptDelegate(#[allow(dead_code)] Retained<AnyObject>);
// Safety: only touched on the main thread (made with the picker, dropped with the next one).
unsafe impl Send for KeptDelegate {}

/// `documentPicker:didPickDocumentsAtURLs:` of Import World: each .zip goes into the saves
/// folder, as one opened with Horizon does, and the world list unpacks it.
extern "C-unwind" fn picked_worlds(_this: &AnyObject, _cmd: Sel, _picker: *mut AnyObject, urls: *mut AnyObject) {
    if urls.is_null() {
        return;
    }
    // Safety: UIKit passes an NSArray of NSURL.
    unsafe {
        let count: usize = msg_send![urls, count];
        for i in 0..count {
            let url: *mut AnyObject = msg_send![urls, objectAtIndex: i];
            take_in(url);
        }
    }
}

extern "C-unwind" fn worlds_cancelled(_this: &AnyObject, _cmd: Sel, _picker: *mut AnyObject) {}

/// Import World: the Files picker for world .zips (several at once), copied into the saves
/// folder `watch_opened_files` named. On the main thread.
pub fn pick_world_zips() -> bool {
    if TARGET.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return false;
    }
    // Safety: UIKit's documented classes on the main thread; the delegate is kept in
    // PICKER_DELEGATE while the picker is up. Each method's signature matches its selector's.
    unsafe {
        let Some(top) = top_controller() else {
            return false;
        };
        let class = match AnyClass::get(c"HorizonWorldPickerDelegate") {
            Some(class) => class,
            None => {
                let Some(mut b) = ClassBuilder::new(c"HorizonWorldPickerDelegate", NSObject::class()) else {
                    return false;
                };
                b.add_method(
                    sel!(documentPicker:didPickDocumentsAtURLs:),
                    picked_worlds as extern "C-unwind" fn(_, _, _, _),
                );
                b.add_method(
                    sel!(documentPickerWasCancelled:),
                    worlds_cancelled as extern "C-unwind" fn(_, _, _),
                );
                if let Some(p) = AnyProtocol::get(c"UIDocumentPickerDelegate") {
                    b.add_protocol(p);
                }
                b.register()
            }
        };
        let Some(picker_class) = AnyClass::get(c"UIDocumentPickerViewController") else {
            return false;
        };
        let delegate: Retained<AnyObject> = msg_send![class, new];
        let zip = NSString::from_str("public.zip-archive");
        let types = NSArray::from_slice(&[&*zip]);
        let alloc: Allocated<AnyObject> = msg_send![picker_class, alloc];
        // UIDocumentPickerModeImport (0): copies the app may read.
        let picker: Option<Retained<AnyObject>> = msg_send![alloc, initWithDocumentTypes: &*types, inMode: 0usize];
        let Some(picker) = picker else {
            return false;
        };
        let _: () = msg_send![&*picker, setAllowsMultipleSelection: Bool::YES];
        let _: () = msg_send![&*picker, setDelegate: &*delegate];
        *PICKER_DELEGATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(KeptDelegate(delegate));
        let none: *const AnyObject = std::ptr::null();
        let _: () = msg_send![top, presentViewController: &*picker, animated: Bool::YES, completion: none];
    }
    true
}
