//! The launcher's iPhone extras: picking a skin PNG from Photos (PHPickerViewController) or Files
//! (UIDocumentPickerViewController), the home screen icon (`setAlternateIconName:`), and the
//! App Group folder the home screen widget reads (`containerURLForSecurityApplicationGroupIdentifier:`).

use super::files::top_controller;
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, class, msg_send, sel};
use objc2_foundation::NSString;
use std::path::PathBuf;
use std::sync::Mutex;

#[link(name = "PhotosUI", kind = "framework")]
unsafe extern "C" {}

/// What a picker brought back since the last `take_picked_image`: the PNG's bytes, or why not.
static PICKED: Mutex<Option<Result<Vec<u8>, String>>> = Mutex::new(None);
/// The delegate of the picker on screen (pickers keep their delegate weakly).
static DELEGATE: Mutex<Option<Sendable>> = Mutex::new(None);

// Only held, never read: it keeps the delegate alive.
struct Sendable(#[allow(dead_code)] Retained<AnyObject>);
// Safety: only touched on the main thread (made with the picker, dropped with the next one).
unsafe impl Send for Sendable {}

fn deliver(result: Result<Vec<u8>, String>) {
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
}

pub fn take_picked_image() -> Option<Result<Vec<u8>, String>> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Bytes of an NSData. Safety: `data` is an NSData or null.
unsafe fn data_bytes(data: *mut AnyObject) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    unsafe {
        let len: usize = msg_send![data, length];
        let ptr: *const u8 = msg_send![data, bytes];
        if ptr.is_null() || len == 0 {
            return None;
        }
        Some(std::slice::from_raw_parts(ptr, len).to_vec())
    }
}

/// `documentPicker:didPickDocumentsAtURLs:`.
extern "C-unwind" fn picked_documents(
    _this: &AnyObject,
    _cmd: Sel,
    _picker: *mut AnyObject,
    urls: *mut AnyObject,
) {
    // Safety: UIKit passes an NSArray of NSURL (copies in the app's tmp folder).
    let result = unsafe {
        let count: usize = if urls.is_null() {
            0
        } else {
            msg_send![urls, count]
        };
        if count == 0 {
            return;
        }
        let url: *mut AnyObject = msg_send![urls, objectAtIndex: 0usize];
        let scoped: Bool = msg_send![url, startAccessingSecurityScopedResource];
        let path: Option<Retained<NSString>> = msg_send![url, path];
        let bytes = path.map(|p| std::fs::read(p.to_string()));
        if scoped.as_bool() {
            let _: () = msg_send![url, stopAccessingSecurityScopedResource];
        }
        match bytes {
            Some(Ok(b)) => Ok(b),
            Some(Err(e)) => Err(format!("couldn't read the file: {e}")),
            None => Err("couldn't read the file".to_owned()),
        }
    };
    deliver(result);
}

extern "C-unwind" fn picker_cancelled(_this: &AnyObject, _cmd: Sel, _picker: *mut AnyObject) {}

/// `picker:didFinishPicking:` (PHPickerViewController): it doesn't close itself.
extern "C-unwind" fn picked_photos(
    _this: &AnyObject,
    _cmd: Sel,
    picker: *mut AnyObject,
    results: *mut AnyObject,
) {
    // Safety: PhotosUI passes the picker and an NSArray of PHPickerResult; the completion
    // handler runs on a background queue and only copies bytes out.
    unsafe {
        let none: *const AnyObject = std::ptr::null();
        let _: () = msg_send![picker, dismissViewControllerAnimated: Bool::YES, completion: none];
        let count: usize = if results.is_null() {
            0
        } else {
            msg_send![results, count]
        };
        if count == 0 {
            return;
        }
        let result: *mut AnyObject = msg_send![results, objectAtIndex: 0usize];
        let provider: *mut AnyObject = msg_send![result, itemProvider];
        if provider.is_null() {
            return;
        }
        let png = NSString::from_str("public.png");
        let has: Bool = msg_send![provider, hasItemConformingToTypeIdentifier: &*png];
        if !has.as_bool() {
            deliver(Err(
                "that picture isn't a PNG: skins are PNG files".to_owned()
            ));
            return;
        }
        let done = RcBlock::new(|data: *mut AnyObject, _error: *mut AnyObject| {
            deliver(
                data_bytes(data).ok_or_else(|| "Photos didn't hand the picture over".to_owned()),
            );
        });
        let _progress: *mut AnyObject = msg_send![provider, loadDataRepresentationForTypeIdentifier: &*png, completionHandler: &*done];
    }
}

fn delegate_class() -> Option<&'static AnyClass> {
    if let Some(c) = AnyClass::get(c"HorizonPickerDelegate") {
        return Some(c);
    }
    let mut b = ClassBuilder::new(c"HorizonPickerDelegate", NSObject::class())?;
    // Safety: each function's signature matches its selector's (object arguments as `id`).
    unsafe {
        b.add_method(
            sel!(documentPicker:didPickDocumentsAtURLs:),
            picked_documents as extern "C-unwind" fn(_, _, _, _),
        );
        b.add_method(
            sel!(documentPickerWasCancelled:),
            picker_cancelled as extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(picker:didFinishPicking:),
            picked_photos as extern "C-unwind" fn(_, _, _, _),
        );
    }
    for name in [
        c"UIDocumentPickerDelegate",
        c"PHPickerViewControllerDelegate",
    ] {
        if let Some(p) = objc2::runtime::AnyProtocol::get(name) {
            b.add_protocol(p);
        }
    }
    Some(b.register())
}

/// Show a picker for one PNG: Photos (`photos`) or Files. On the main thread.
pub fn pick_image(photos: bool) -> bool {
    // Safety: UIKit's and PhotosUI's documented classes on the main thread; the delegate is
    // kept in DELEGATE while the picker is up.
    unsafe {
        let Some(top) = top_controller() else {
            return false;
        };
        let Some(class) = delegate_class() else {
            return false;
        };
        let delegate: Retained<AnyObject> = msg_send![class, new];
        let picker: Option<Retained<AnyObject>> = if photos {
            let Some(config_class) = AnyClass::get(c"PHPickerConfiguration") else {
                return false;
            };
            let Some(picker_class) = AnyClass::get(c"PHPickerViewController") else {
                return false;
            };
            let config: Retained<AnyObject> = msg_send![config_class, new];
            let _: () = msg_send![&*config, setSelectionLimit: 1isize];
            let filter: *mut AnyObject = msg_send![class!(PHPickerFilter), imagesFilter];
            let _: () = msg_send![&*config, setFilter: filter];
            let alloc: Allocated<AnyObject> = msg_send![picker_class, alloc];
            msg_send![alloc, initWithConfiguration: &*config]
        } else {
            let Some(picker_class) = AnyClass::get(c"UIDocumentPickerViewController") else {
                return false;
            };
            let png = NSString::from_str("public.png");
            let types = objc2_foundation::NSArray::from_slice(&[&*png]);
            let alloc: Allocated<AnyObject> = msg_send![picker_class, alloc];
            // UIDocumentPickerModeImport (0): a copy the app may read.
            msg_send![alloc, initWithDocumentTypes: &*types, inMode: 0usize]
        };
        let Some(picker) = picker else {
            return false;
        };
        let _: () = msg_send![&*picker, setDelegate: &*delegate];
        *DELEGATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Sendable(delegate));
        let none: *const AnyObject = std::ptr::null();
        let _: () =
            msg_send![top, presentViewController: &*picker, animated: Bool::YES, completion: none];
    }
    true
}

/// The home screen icon: `None` the main one, else an alternate's name (the asset catalog's
/// `AppIcon-<name>` sets). On the main thread.
pub fn set_app_icon(name: Option<&str>) -> bool {
    // Safety: UIApplication's documented methods (iOS 10.3+) on the main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return false;
        }
        let supports: Bool = msg_send![app, supportsAlternateIcons];
        if !supports.as_bool() {
            return false;
        }
        let none: *const AnyObject = std::ptr::null();
        match name {
            Some(n) => {
                let n = NSString::from_str(n);
                let _: () = msg_send![app, setAlternateIconName: &*n, completionHandler: none];
            }
            None => {
                let _: () = msg_send![app, setAlternateIconName: none, completionHandler: none];
            }
        }
    }
    true
}

/// The alternate icon in use (`None`: the main one).
pub fn app_icon() -> Option<String> {
    // Safety: as above.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return None;
        }
        let name: Option<Retained<NSString>> = msg_send![app, alternateIconName];
        name.map(|n| n.to_string())
    }
}

/// The App Group folder shared with the widget. Sideloading stores give the group a name of
/// their own, so this tries `group.<bundle id>` (AltStore and SideStore rename both alike), then
/// Info.plist's `HorizonAppGroup`.
pub fn app_group_dir() -> Option<PathBuf> {
    // Safety: NSBundle's and NSFileManager's documented methods.
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        if bundle.is_null() {
            return None;
        }
        let mut names = Vec::new();
        let id: Option<Retained<NSString>> = msg_send![bundle, bundleIdentifier];
        if let Some(id) = id {
            names.push(format!("group.{id}"));
        }
        let key = NSString::from_str("HorizonAppGroup");
        let listed: *mut AnyObject = msg_send![bundle, objectForInfoDictionaryKey: &*key];
        if !listed.is_null() {
            let is_string: Bool = msg_send![listed, isKindOfClass: class!(NSString)];
            if is_string.as_bool() {
                let s = &*(listed as *const NSString);
                names.push(s.to_string());
            }
        }
        let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
        for name in names {
            let n = NSString::from_str(&name);
            let url: *mut AnyObject =
                msg_send![manager, containerURLForSecurityApplicationGroupIdentifier: &*n];
            if url.is_null() {
                continue;
            }
            let path: Option<Retained<NSString>> = msg_send![url, path];
            if let Some(p) = path {
                return Some(PathBuf::from(p.to_string()));
            }
        }
        None
    }
}

/// Back to the home screen (`-[UIApplication suspend]`, what the home gesture runs; not public
/// API, fine for a sideloaded app), then the process ends once the animation has had its time.
pub fn go_home() -> ! {
    // Safety: UIApplication on the main thread; `suspend` only when it answers to it.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        let suspend = sel!(suspend);
        if !app.is_null() {
            let answers: Bool = msg_send![app, respondsToSelector: suspend];
            if answers.as_bool() {
                let _: () = msg_send![app, suspend];
                // The animation is SpringBoard's: the app only waits for it to get going, then
                // ends while iOS still lets a backgrounded app run.
                std::thread::sleep(std::time::Duration::from_millis(600));
            }
        }
    }
    std::process::exit(0)
}
