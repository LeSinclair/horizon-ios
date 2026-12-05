//! Nearby play (MultipeerConnectivity): iPhones and iPads next to each other play together
//! without a shared Wi-Fi (peer-to-peer Wi-Fi or Bluetooth).
//!
//! The game's own LAN server and client stay as they are; this only carries their TCP bytes:
//! - the host advertises while its world is open to LAN, accepts every invitation, and for each
//!   peer that connects opens a socket to its own LAN port, relaying both ways;
//! - a joiner browses, lists the hosts in the multiplayer screen's LAN list
//!   (`nearby:<id>`), and on Join invites the host and gives the game a local address
//!   (`127.0.0.1:<port>`) whose one connection is relayed to the host once the session is up.
//!
//! The delegate callbacks come on MultipeerConnectivity's own queues: only plain state and
//! sockets are touched there, no UIKit.

use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, msg_send, sel};
use objc2_foundation::NSString;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[link(name = "MultipeerConnectivity", kind = "framework")]
unsafe extern "C" {}

/// Bonjour type `_horizon-play._tcp` (Info.plist's NSBonjourServices lists it).
const SERVICE: &str = "horizon-play";
/// MCSessionState.
const CONNECTED: isize = 2;
const NOT_CONNECTED: isize = 0;
/// How long a joiner's local connection waits for the session.
const JOIN_WAIT: Duration = Duration::from_secs(25);

/// A retained Objective-C object kept in the statics below (released on drop).
struct Obj(*mut AnyObject);
// Safety: MCPeerID, MCSession, the advertiser and browser are thread-safe to message for
// what is done here (sending data, stopping), and only retained/released otherwise.
unsafe impl Send for Obj {}
impl Obj {
    fn new(o: Retained<AnyObject>) -> Self {
        Self(Retained::into_raw(o))
    }
    /// Retains `o` (an object handed to a callback).
    fn retain(o: *mut AnyObject) -> Option<Self> {
        // Safety: a live object from a callback.
        unsafe { Retained::retain(o) }.map(Self::new)
    }
}
impl Drop for Obj {
    fn drop(&mut self) {
        // Safety: `new` took one retain.
        unsafe { drop(Retained::from_raw(self.0)) };
    }
}

/// One side's session.
struct Side {
    session: Obj,
    /// The advertiser (host) or browser (joiner).
    service: Obj,
    /// Kept alive: sessions and services hold their delegates weakly.
    _delegate: Obj,
    /// Each connected peer's socket (by the peer's hash).
    links: HashMap<usize, TcpStream>,
}

struct Host {
    side: Side,
    port: u16,
}

struct Join {
    side: Side,
    /// Hosts found: id, name, peer.
    found: Vec<(u32, String, Obj)>,
    next_id: u32,
    /// The host joined (its hash) and whether the session is up.
    target: Option<(usize, bool)>,
    browsing: bool,
}

static HOST: Mutex<Option<Host>> = Mutex::new(None);
static JOIN: Mutex<Option<Join>> = Mutex::new(None);

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn hash(peer: *mut AnyObject) -> usize {
    // Safety: an MCPeerID.
    unsafe { msg_send![peer, hash] }
}

fn display_name(peer: *mut AnyObject) -> String {
    // Safety: an MCPeerID; displayName is an NSString.
    let name: Option<Retained<NSString>> = unsafe { msg_send![peer, displayName] };
    name.map(|n| n.to_string()).unwrap_or_default()
}

/// Send `bytes` reliably to `peer` over `session`.
fn send(session: *mut AnyObject, peer: *mut AnyObject, bytes: &[u8]) -> bool {
    autoreleasepool(|_| {
        // Safety: NSData copies the bytes; an NSArray of one peer; MCSessionSendDataReliable = 0.
        unsafe {
            let data: *mut AnyObject = msg_send![
                objc2::class!(NSData),
                dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(),
                length: bytes.len()
            ];
            let peers: *mut AnyObject = msg_send![objc2::class!(NSArray), arrayWithObject: peer];
            let none: *mut *mut AnyObject = std::ptr::null_mut();
            let ok: Bool = msg_send![session, sendData: data, toPeers: peers, withMode: 0isize, error: none];
            ok.as_bool()
        }
    })
}

/// Reads `socket` and sends what comes to `peer` until either side closes.
fn pump(socket: TcpStream, session: *mut AnyObject, peer: Obj, wait_for_session: bool) {
    let session = session as usize;
    let _ = std::thread::Builder::new().name("nearby-relay".into()).spawn(move || {
        let mut socket = socket;
        let peer = peer;
        if wait_for_session {
            let start = Instant::now();
            while !lock(&JOIN).as_ref().is_some_and(|j| j.target.is_some_and(|t| t.1)) {
                if start.elapsed() > JOIN_WAIT {
                    log::warn!("nearby: the host didn't answer");
                    let _ = socket.shutdown(Shutdown::Both);
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match socket.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if !send(session as *mut AnyObject, peer.0, &buf[..n]) {
                        log::warn!("nearby: sending failed");
                        break;
                    }
                }
            }
        }
        let _ = socket.shutdown(Shutdown::Both);
    });
}

// ---- Delegate (MCSessionDelegate, advertiser and browser delegates) ----

fn is_host_session(session: *mut AnyObject) -> bool {
    lock(&HOST).as_ref().is_some_and(|h| h.side.session.0 == session)
}

extern "C-unwind" fn changed_state(
    _this: &AnyObject,
    _cmd: Sel,
    session: *mut AnyObject,
    peer: *mut AnyObject,
    state: isize,
) {
    let h = hash(peer);
    log::info!("nearby: {} is now {state}", display_name(peer));
    if is_host_session(session) {
        match state {
            CONNECTED => {
                let port = lock(&HOST).as_ref().map_or(0, |h| h.port);
                let Ok(socket) = TcpStream::connect(("127.0.0.1", port)) else {
                    log::warn!("nearby: the world's LAN port {port} refused");
                    return;
                };
                let _ = socket.set_nodelay(true);
                let Ok(reader) = socket.try_clone() else {
                    return;
                };
                if let Some(host) = lock(&HOST).as_mut() {
                    host.side.links.insert(h, socket);
                }
                if let Some(peer) = Obj::retain(peer) {
                    pump(reader, session, peer, false);
                }
            }
            NOT_CONNECTED => {
                if let Some(s) = lock(&HOST).as_mut().and_then(|host| host.side.links.remove(&h)) {
                    let _ = s.shutdown(Shutdown::Both);
                }
            }
            _ => {}
        }
        return;
    }
    let mut join = lock(&JOIN);
    let Some(join) = join.as_mut() else {
        return;
    };
    if join.target.is_some_and(|t| t.0 == h) {
        match state {
            CONNECTED => join.target = Some((h, true)),
            NOT_CONNECTED => {
                join.target = None;
                for (_, s) in join.side.links.drain() {
                    let _ = s.shutdown(Shutdown::Both);
                }
            }
            _ => {}
        }
    }
}

extern "C-unwind" fn received(
    _this: &AnyObject,
    _cmd: Sel,
    data: *mut AnyObject,
    peer: *mut AnyObject,
) {
    // Safety: NSData, valid during the callback.
    let bytes = unsafe {
        let len: usize = msg_send![data, length];
        let ptr: *const u8 = msg_send![data, bytes];
        if ptr.is_null() || len == 0 {
            return;
        }
        std::slice::from_raw_parts(ptr, len).to_vec()
    };
    let h = hash(peer);
    // The host's socket for this peer, else the joiner's one connection.
    let socket = lock(&HOST)
        .as_ref()
        .and_then(|host| host.side.links.get(&h)?.try_clone().ok())
        .or_else(|| lock(&JOIN).as_ref().and_then(|j| j.side.links.values().next()?.try_clone().ok()));
    if let Some(mut s) = socket {
        if s.write_all(&bytes).is_err() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

/// `session:didReceiveData:fromPeer:` (the session first).
extern "C-unwind" fn received_data(
    this: &AnyObject,
    cmd: Sel,
    _session: *mut AnyObject,
    data: *mut AnyObject,
    peer: *mut AnyObject,
) {
    received(this, cmd, data, peer);
}

extern "C-unwind" fn ignore3(_: &AnyObject, _: Sel, _: *mut AnyObject, _: *mut AnyObject, _: *mut AnyObject, _: *mut AnyObject) {}
extern "C-unwind" fn ignore4(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
    _: *mut AnyObject,
    _: *mut AnyObject,
    _: *mut AnyObject,
    _: *mut AnyObject,
) {
}

/// `advertiser:didReceiveInvitationFromPeer:withContext:invitationHandler:`: everyone nearby
/// may join (the LAN server still checks them as it would on Wi-Fi).
extern "C-unwind" fn invited(
    _this: &AnyObject,
    _cmd: Sel,
    _advertiser: *mut AnyObject,
    peer: *mut AnyObject,
    _context: *mut AnyObject,
    handler: *mut AnyObject,
) {
    log::info!("nearby: {} asks to join", display_name(peer));
    let session = lock(&HOST).as_ref().map_or(std::ptr::null_mut(), |h| h.side.session.0);
    let handler = handler.cast::<block2::DynBlock<dyn Fn(Bool, *mut AnyObject)>>();
    // Safety: MultipeerConnectivity's invitation handler, called once.
    if let Some(handler) = unsafe { handler.as_ref() } {
        handler.call((Bool::new(!session.is_null()), session));
    }
}

/// `browser:foundPeer:withDiscoveryInfo:`.
extern "C-unwind" fn found(
    _this: &AnyObject,
    _cmd: Sel,
    _browser: *mut AnyObject,
    peer: *mut AnyObject,
    _info: *mut AnyObject,
) {
    let name = display_name(peer);
    let h = hash(peer);
    let mut join = lock(&JOIN);
    let Some(join) = join.as_mut() else {
        return;
    };
    if join.found.iter().any(|(_, _, p)| hash(p.0) == h) {
        return;
    }
    if let Some(p) = Obj::retain(peer) {
        log::info!("nearby: found {name}");
        let id = join.next_id;
        join.next_id += 1;
        join.found.push((id, name, p));
    }
}

/// `browser:lostPeer:`.
extern "C-unwind" fn lost(_this: &AnyObject, _cmd: Sel, _browser: *mut AnyObject, peer: *mut AnyObject) {
    let h = hash(peer);
    if let Some(join) = lock(&JOIN).as_mut() {
        join.found.retain(|(_, _, p)| hash(p.0) != h);
    }
}

fn delegate_class() -> Option<&'static AnyClass> {
    if let Some(c) = AnyClass::get(c"HorizonNearbyDelegate") {
        return Some(c);
    }
    let mut b = ClassBuilder::new(c"HorizonNearbyDelegate", NSObject::class())?;
    // Safety: each function's signature matches its selector's (object arguments as `id`,
    // the session state as NSInteger).
    unsafe {
        b.add_method(
            sel!(session:peer:didChangeState:),
            changed_state as extern "C-unwind" fn(_, _, _, _, _),
        );
        b.add_method(
            sel!(session:didReceiveData:fromPeer:),
            received_data as extern "C-unwind" fn(_, _, _, _, _),
        );
        b.add_method(
            sel!(session:didReceiveStream:withName:fromPeer:),
            ignore3 as extern "C-unwind" fn(_, _, _, _, _, _),
        );
        b.add_method(
            sel!(session:didStartReceivingResourceWithName:fromPeer:withProgress:),
            ignore3 as extern "C-unwind" fn(_, _, _, _, _, _),
        );
        b.add_method(
            sel!(session:didFinishReceivingResourceWithName:fromPeer:atURL:withError:),
            ignore4 as extern "C-unwind" fn(_, _, _, _, _, _, _),
        );
        b.add_method(
            sel!(advertiser:didReceiveInvitationFromPeer:withContext:invitationHandler:),
            invited as extern "C-unwind" fn(_, _, _, _, _, _),
        );
        b.add_method(
            sel!(browser:foundPeer:withDiscoveryInfo:),
            found as extern "C-unwind" fn(_, _, _, _, _),
        );
        b.add_method(sel!(browser:lostPeer:), lost as extern "C-unwind" fn(_, _, _, _));
    }
    Some(b.register())
}

/// A peer named `name` with a session whose delegate is ours.
fn new_side_parts(name: &str) -> Option<(Obj, Obj, Obj)> {
    let class = delegate_class()?;
    // MCPeerID's display name is at most 63 bytes.
    let mut name: String = name.trim().to_owned();
    while name.len() > 63 {
        name.pop();
    }
    if name.is_empty() {
        name = "Horizon".to_owned();
    }
    // Safety: MultipeerConnectivity's documented initialisers.
    unsafe {
        let delegate: Option<Retained<AnyObject>> = msg_send![class, new];
        let delegate = Obj::new(delegate?);
        let alloc: Allocated<AnyObject> = msg_send![AnyClass::get(c"MCPeerID")?, alloc];
        let peer: Option<Retained<AnyObject>> =
            msg_send![alloc, initWithDisplayName: &*NSString::from_str(&name)];
        let peer = Obj::new(peer?);
        let alloc: Allocated<AnyObject> = msg_send![AnyClass::get(c"MCSession")?, alloc];
        let session: Option<Retained<AnyObject>> = msg_send![alloc, initWithPeer: peer.0];
        let session = Obj::new(session?);
        let _: () = msg_send![session.0, setDelegate: delegate.0];
        Some((peer, session, delegate))
    }
}

/// Advertise the world open to LAN on `port` as `name`.
pub fn nearby_host(name: &str, port: u16) {
    nearby_stop_hosting();
    let Some((peer, session, delegate)) = new_side_parts(name) else {
        log::warn!("nearby: MultipeerConnectivity is missing");
        return;
    };
    // Safety: the advertiser's initialiser; no discovery info.
    let advertiser = unsafe {
        let Some(class) = AnyClass::get(c"MCNearbyServiceAdvertiser") else {
            return;
        };
        let alloc: Allocated<AnyObject> = msg_send![class, alloc];
        let none: *mut AnyObject = std::ptr::null_mut();
        let a: Option<Retained<AnyObject>> = msg_send![
            alloc,
            initWithPeer: peer.0,
            discoveryInfo: none,
            serviceType: &*NSString::from_str(SERVICE)
        ];
        let Some(a) = a else {
            return;
        };
        let _: () = msg_send![&*a, setDelegate: delegate.0];
        let _: () = msg_send![&*a, startAdvertisingPeer];
        Obj::new(a)
    };
    log::info!("nearby: hosting on port {port}");
    *lock(&HOST) = Some(Host {
        side: Side { session, service: advertiser, _delegate: delegate, links: HashMap::new() },
        port,
    });
}

pub fn nearby_stop_hosting() {
    let Some(host) = lock(&HOST).take() else {
        return;
    };
    // Safety: stopping and disconnecting are allowed from any thread.
    unsafe {
        let _: () = msg_send![host.side.service.0, stopAdvertisingPeer];
        let _: () = msg_send![host.side.session.0, disconnect];
    }
    for (_, s) in host.side.links {
        let _ = s.shutdown(Shutdown::Both);
    }
}

/// Look for hosts nearby (while the multiplayer screen is open).
pub fn nearby_browse(on: bool) {
    {
        let mut guard = lock(&JOIN);
        if let Some(join) = guard.as_mut() {
            if join.browsing != on {
                join.browsing = on;
                // Safety: as in `nearby_stop_hosting`.
                unsafe {
                    if on {
                        let _: () = msg_send![join.side.service.0, startBrowsingForPeers];
                    } else {
                        let _: () = msg_send![join.side.service.0, stopBrowsingForPeers];
                    }
                }
            }
            // Nothing joined: the session goes too (a joined game keeps it until it ends).
            if !on && join.target.is_none() {
                // Safety: as above.
                unsafe {
                    let _: () = msg_send![join.side.session.0, disconnect];
                }
                *guard = None;
            }
            return;
        }
        if !on {
            return;
        }
    }
    let Some((peer, session, delegate)) = new_side_parts("Horizon player") else {
        return;
    };
    // Safety: the browser's initialiser.
    let browser = unsafe {
        let Some(class) = AnyClass::get(c"MCNearbyServiceBrowser") else {
            return;
        };
        let alloc: Allocated<AnyObject> = msg_send![class, alloc];
        let b: Option<Retained<AnyObject>> =
            msg_send![alloc, initWithPeer: peer.0, serviceType: &*NSString::from_str(SERVICE)];
        let Some(b) = b else {
            return;
        };
        let _: () = msg_send![&*b, setDelegate: delegate.0];
        let _: () = msg_send![&*b, startBrowsingForPeers];
        Obj::new(b)
    };
    drop(peer);
    *lock(&JOIN) = Some(Join {
        side: Side { session, service: browser, _delegate: delegate, links: HashMap::new() },
        found: Vec::new(),
        next_id: 1,
        target: None,
        browsing: true,
    });
}

/// The hosts found: id and name.
pub fn nearby_hosts() -> Vec<(u32, String)> {
    lock(&JOIN)
        .as_ref()
        .map(|j| j.found.iter().map(|(id, name, _)| (*id, name.clone())).collect())
        .unwrap_or_default()
}

/// Invite host `id`; the address the game connects to, whose connection reaches the host.
pub fn nearby_join(id: u32) -> Result<String, String> {
    let (session, browser, peer) = {
        let mut join = lock(&JOIN);
        let join = join.as_mut().ok_or("not looking for nearby games")?;
        let (_, _, peer) = join.found.iter().find(|(i, _, _)| *i == id).ok_or("that game is gone")?;
        let peer = Obj::retain(peer.0).ok_or("that game is gone")?;
        join.target = Some((hash(peer.0), false));
        for (_, s) in join.side.links.drain() {
            let _ = s.shutdown(Shutdown::Both);
        }
        (join.side.session.0 as usize, join.side.service.0 as usize, peer)
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    // Safety: the browser's invitation; a nil context.
    unsafe {
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![
            browser as *mut AnyObject,
            invitePeer: peer.0,
            toSession: session as *mut AnyObject,
            withContext: none,
            timeout: 20.0f64
        ];
    }
    std::thread::Builder::new()
        .name("nearby-accept".into())
        .spawn(move || {
            let Ok((socket, _)) = listener.accept() else {
                return;
            };
            let _ = socket.set_nodelay(true);
            let Ok(reader) = socket.try_clone() else {
                return;
            };
            if let Some(join) = lock(&JOIN).as_mut() {
                join.side.links.insert(hash(peer.0), socket);
            }
            pump(reader, session as *mut AnyObject, peer, true);
        })
        .map_err(|e| e.to_string())?;
    Ok(format!("127.0.0.1:{port}"))
}
