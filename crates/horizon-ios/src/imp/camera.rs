//! Camera Sky (iPhone page, experimental): the back camera's picture behind the game, which
//! draws its sky see-through (`horizon_client::phone::camera_sky`), so the world floats in the
//! room. An `AVCaptureVideoPreviewLayer` goes under wgpu's `CAMetalLayer` in the same parent
//! layer; the Metal layer is non-opaque while the surface's alpha mode is `PostMultiplied`.
//! iOS asks once for the camera (Info.plist's `NSCameraUsageDescription`).

use super::files::Rect;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::sync::Mutex;
use wgpu::hal::api::Metal;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

struct Camera {
    session: *mut AnyObject,
    preview: *mut AnyObject,
}
// Safety: made, changed and released on the main thread (the game's loop); `startRunning`
// and `stopRunning` are documented as callable from any thread.
unsafe impl Send for Camera {}
static CAMERA: Mutex<Option<Camera>> = Mutex::new(None);

/// A raw object pointer sent to a background thread (AVCaptureSession is thread-safe).
struct Sendable(*mut AnyObject);
unsafe impl Send for Sendable {}

pub fn set_camera_background(surface: &wgpu::Surface<'_>, on: bool) -> bool {
    let mut guard = CAMERA.lock().unwrap_or_else(|e| e.into_inner());
    // Safety: AVFoundation's and QuartzCore's documented methods on the main thread; the
    // session and preview layer are retained while on (`new`/`alloc init` give +1) and
    // released when off; the Metal layer is read under wgpu's lock.
    unsafe {
        if !on {
            if let Some(c) = guard.take() {
                let session = Sendable(c.session);
                let _: () = msg_send![c.preview, removeFromSuperlayer];
                let _: () = msg_send![c.preview, release];
                let _ = std::thread::Builder::new().name("camera-stop".into()).spawn(move || {
                    let session = session;
                    let _: () = msg_send![session.0, stopRunning];
                    let _: () = msg_send![session.0, release];
                });
            }
            return true;
        }
        let Some(hal) = surface.as_hal::<Metal>() else {
            return false;
        };
        let layer = hal.render_layer().lock();
        let metal = &**layer as *const _ as *mut AnyObject;
        let parent: *mut AnyObject = msg_send![metal, superlayer];
        if parent.is_null() {
            log::warn!("camera sky: the Metal layer has no parent layer");
            return false;
        }
        if let Some(c) = guard.as_ref() {
            // Keep it filling the parent (the window turns).
            let bounds: Rect = msg_send![parent, bounds];
            let _: () = msg_send![c.preview, setFrame: bounds];
            return true;
        }
        let video = NSString::from_str("vide");
        let device: *mut AnyObject = msg_send![class!(AVCaptureDevice), defaultDeviceWithMediaType: &*video];
        if device.is_null() {
            log::warn!("camera sky: no camera");
            return false;
        }
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let input: *mut AnyObject =
            msg_send![class!(AVCaptureDeviceInput), deviceInputWithDevice: device, error: &mut error];
        if input.is_null() {
            log::warn!("camera sky: the camera didn't open (no permission?)");
            return false;
        }
        let session: *mut AnyObject = msg_send![class!(AVCaptureSession), new];
        let can: Bool = msg_send![session, canAddInput: input];
        if !can.as_bool() {
            let _: () = msg_send![session, release];
            return false;
        }
        let _: () = msg_send![session, addInput: input];
        let preview: *mut AnyObject = msg_send![class!(AVCaptureVideoPreviewLayer), layerWithSession: session];
        if preview.is_null() {
            let _: () = msg_send![session, release];
            return false;
        }
        let _: *mut AnyObject = msg_send![preview, retain];
        let gravity = NSString::from_str("AVLayerVideoGravityResizeAspectFill");
        let _: () = msg_send![preview, setVideoGravity: &*gravity];
        let bounds: Rect = msg_send![parent, bounds];
        let _: () = msg_send![preview, setFrame: bounds];
        let _: () = msg_send![parent, insertSublayer: preview, below: metal];
        let running = Sendable(session);
        let _ = std::thread::Builder::new().name("camera-start".into()).spawn(move || {
            let running = running;
            let _: () = msg_send![running.0, startRunning];
        });
        log::info!("camera sky: on");
        *guard = Some(Camera { session, preview });
        true
    }
}
