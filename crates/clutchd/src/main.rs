//! clutchd: HID++ device daemon.

mod config;
mod device;
mod input;
mod ipc;
mod pair;
mod touchpad;

use clutch_hidpp::{Event, Hidraw, DIRECT};
use device::{DevEvent, DeviceInfo};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Serialize, Default)]
pub struct Apps {
    pub active: String,
    pub seen: BTreeSet<String>,
}

pub struct Shared {
    pub config: Mutex<config::Config>,
    /// Snapshots for IPC, keyed by worker id ("hidraw2:1").
    pub devices: Mutex<BTreeMap<String, DeviceInfo>>,
    pub workers: Mutex<HashMap<String, Sender<DevEvent>>>,
    /// Open hidraw nodes.
    pub nodes: Mutex<HashMap<String, OpenNode>>,
    pub input: Mutex<Option<input::Input>>,
    /// Created on first use: a touchpad appearing changes desktop settings UIs.
    pub touchpad: Mutex<Option<touchpad::Touchpad>>,
    pub app: Mutex<Apps>,
    pub pairing: Mutex<pair::Pairing>,
    /// HID++ nodes we may not open, with when that was first seen.
    pub denied: Mutex<BTreeMap<String, Instant>>,
}

pub struct OpenNode {
    pub hid: Arc<Hidraw>,
    pub receiver: bool,
    pub transport: &'static str,
}

const RECEIVERS: &[u32] = &[0xC52B, 0xC532, 0xC548, 0xC534, 0xC539, 0xC53F, 0xC547, 0xC52F, 0xC531];

struct Node {
    receiver: bool,
    transport: &'static str,
    short_ok: bool,
}

/// Is this hidraw node a HID++ interface (vendor 046D)?
fn classify(node: &str) -> Option<Node> {
    let sys = format!("/sys/class/hidraw/{node}/device");
    let uevent = std::fs::read_to_string(format!("{sys}/uevent")).ok()?;
    let id = uevent.lines().find_map(|l| l.strip_prefix("HID_ID="))?; // 0003:0000046D:0000C548
    let mut it = id.split(':').map(|h| u32::from_str_radix(h, 16).ok());
    let (bus, vendor, product) = (it.next()??, it.next()??, it.next()??);
    // The kernel's receiver driver (dj) gives each device paired to a Unifying receiver its own HID
    // node, a child of the receiver's: we reach those devices through the receiver.
    if std::fs::read_link(format!("{sys}/../subsystem")).is_ok_and(|s| s.ends_with("hid")) {
        return None;
    }
    let desc = std::fs::read(format!("{sys}/report_descriptor")).ok()?;
    let has = |pat: &[u8]| desc.windows(pat.len()).any(|w| w == pat);
    // Usage page 0xFF43 is the vendor's Bluetooth HID++ page. BlueZ sometimes reports
    // vendor 0000 for BLE devices (no PnP ID read), so trust the descriptor there.
    let vendor_ok = vendor == 0x046D || (bus == 5 && vendor == 0 && has(&[0x06, 0x43, 0xFF]));
    if !vendor_ok || !(has(&[0x85, 0x11]) && (has(&[0x06, 0x00, 0xFF]) || has(&[0x06, 0x43, 0xFF]))) {
        return None;
    }
    let receiver = bus == 3 && RECEIVERS.contains(&product);
    let transport = match (receiver, product, bus) {
        (true, 0xC548, _) => "Bolt",
        (true, 0xC52B | 0xC532, _) => "Unifying",
        (true, ..) => "Receiver",
        (false, _, 5) => "Bluetooth",
        _ => "USB",
    };
    Some(Node { receiver, transport, short_ok: has(&[0x85, 0x10]) })
}

/// Set on SIGTERM: no new workers, or they would re-divert controls as we exit.
static SHUTTING_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn route(shared: &Arc<Shared>, hid: &Arc<Hidraw>, node: &str, idx: u8, transport: &str, ev: DevEvent) {
    if SHUTTING_DOWN.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let id = format!("{node}:{idx}");
    let mut workers = shared.workers.lock().unwrap();
    let tx = workers
        .entry(id.clone())
        .or_insert_with(|| device::spawn(shared.clone(), hid.clone(), idx, id.clone(), transport));
    if let Err(std::sync::mpsc::SendError(ev)) = tx.send(ev) {
        // The worker died (panic): replace it. A notification makes it reconnect.
        eprintln!("{id}: worker restarted");
        let tx = device::spawn(shared.clone(), hid.clone(), idx, id.clone(), transport);
        let _ = tx.send(ev);
        workers.insert(id, tx);
    }
}

fn open(shared: &Arc<Shared>, node: &str, n: Node) -> std::io::Result<()> {
    let cell: Arc<OnceLock<Arc<Hidraw>>> = Arc::new(OnceLock::new());
    let (sh, c, nd, t) = (shared.clone(), cell.clone(), node.to_string(), n.transport);
    let receiver = n.receiver;
    let hid = Hidraw::open(format!("/dev/{node}").as_ref(), n.short_ok, move |ev| match ev {
        Event::Notification(m) => {
            let Some(hid) = c.get() else { return };
            if receiver && m.dev == 0xFF && matches!(m.sub, 0x4A | 0x4D | 0x4E | 0x4F | 0x53 | 0x54) {
                pair::notify(&sh, &nd, &m);
                return;
            }
            let ok_idx = if receiver { (1..=6).contains(&m.dev) } else { m.dev == DIRECT };
            if !ok_idx {
                return;
            }
            let ev = match m.sub {
                0x41 if receiver => {
                    if m.data[0] & 0x40 == 0 {
                        DevEvent::Online
                    } else {
                        DevEvent::Offline
                    }
                }
                0x40 if receiver => DevEvent::Offline,
                // Events carry software id 0; anything else is a reply to another
                // HID++ client (Solaar, upower, the kernel) and must be ignored.
                s if s < 0x40 && m.addr & 0x0F == 0 => DevEvent::Hidpp(m),
                _ => return,
            };
            route(&sh, hid, &nd, m.dev, t, ev);
        }
        Event::Closed => {
            eprintln!("{nd} ({t}) removed");
            let prefix = format!("{nd}:");
            sh.workers.lock().unwrap().retain(|id, _| !id.starts_with(&prefix));
            sh.nodes.lock().unwrap().remove(&nd);
        }
    })?;
    let _ = cell.set(hid.clone());
    eprintln!("{node}: {} {}", n.transport, if receiver { "receiver" } else { "device" });
    let on = OpenNode { hid, receiver, transport: n.transport };
    sync(shared, node, &on);
    shared.nodes.lock().unwrap().insert(node.to_string(), on);
    Ok(())
}

/// (Re)announce a node's devices so every worker connects and applies its config.
fn sync(shared: &Arc<Shared>, node: &str, on: &OpenNode) {
    if on.receiver {
        // Enable wireless + software-present notifications, then ask the receiver
        // to announce every paired device (0x41 per slot).
        let hid = on.hid.clone();
        let _ = std::thread::spawn(move || {
            if let Err(e) = hid.write_register(0xFF, 0x00, &[0x00, 0x09, 0x00]) {
                eprintln!("enable notifications: {e}");
            }
            if let Err(e) = hid.write_register(0xFF, 0x02, &[0x02, 0x00, 0x00]) {
                eprintln!("enumerate devices: {e}");
            }
        });
    } else {
        route(shared, &on.hid, node, DIRECT, on.transport, DevEvent::Online);
    }
}

/// Time spent suspended so far (CLOCK_BOOTTIME counts suspend, MONOTONIC doesn't).
fn suspended_ms() -> i64 {
    let ms = |clock| {
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(clock, &mut t) };
        t.tv_sec * 1000 + t.tv_nsec / 1_000_000
    };
    ms(libc::CLOCK_BOOTTIME) - ms(libc::CLOCK_MONOTONIC)
}

/// Open every HID++ hidraw node we don't have yet.
fn reconcile(shared: &Arc<Shared>, failed: &mut HashSet<String>, asked: &mut HashSet<String>) {
    let Ok(dir) = std::fs::read_dir("/sys/class/hidraw") else { return };
    let present: HashSet<String> = dir.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    failed.retain(|n| present.contains(n));
    shared.denied.lock().unwrap().retain(|n, _| present.contains(n));
    asked.retain(|n| present.contains(n));
    for node in &present {
        if shared.nodes.lock().unwrap().contains_key(node) {
            continue;
        }
        let Some(n) = classify(node) else { continue };
        match open(shared, node, n) {
            Ok(()) => {
                failed.remove(node);
                shared.denied.lock().unwrap().remove(node);
            }
            Err(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    shared.denied.lock().unwrap().entry(node.clone()).or_insert_with(Instant::now);
                }
                if failed.insert(node.clone()) {
                    eprintln!("{node}: {e} (check udev rules / permissions)");
                }
            }
        }
    }
    // Still locked out after udev had time to apply ACLs: offer to fix it, once
    // per batch of new devices.
    let denied = shared.denied.lock().unwrap();
    let stuck: Vec<String> = denied
        .iter()
        .filter(|(n, t)| t.elapsed() > Duration::from_secs(5) && !asked.contains(*n))
        .map(|(n, _)| n.clone())
        .collect();
    drop(denied);
    if !stuck.is_empty() && pair::rules_outdated() {
        let names: Vec<String> = stuck.iter().map(|n| hid_name(n)).collect();
        eprintln!("no permission for {}: asking the user", stuck.join(", "));
        pair::ask_permission(names.join(", "));
    }
    asked.extend(stuck);
}

/// A property of a hidraw node's HID device (HID_NAME, HID_UNIQ…), or "".
pub fn hid_prop(node: &str, key: &str) -> String {
    let u = std::fs::read_to_string(format!("/sys/class/hidraw/{node}/device/uevent")).unwrap_or_default();
    u.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default().to_string()
}

/// Product name of a hidraw node, for messages.
pub fn hid_name(node: &str) -> String {
    Some(hid_prop(node, "HID_NAME")).filter(|n| !n.is_empty()).unwrap_or_else(|| node.to_string())
}

/// Kernel uevent socket; any hidraw event triggers a rescan.
fn uevent_socket() -> Option<i32> {
    unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_KOBJECT_UEVENT);
        if fd < 0 {
            return None;
        }
        let mut sa: libc::sockaddr_nl = std::mem::zeroed();
        sa.nl_family = libc::AF_NETLINK as u16;
        sa.nl_groups = 1;
        if libc::bind(fd, &sa as *const _ as *const libc::sockaddr, std::mem::size_of_val(&sa) as u32) < 0 {
            libc::close(fd);
            return None;
        }
        Some(fd)
    }
}

fn hotplug(shared: Arc<Shared>) {
    let fd = uevent_socket();
    if fd.is_none() {
        eprintln!("uevent socket unavailable; polling only");
    }
    let (mut failed, mut asked) = (HashSet::new(), HashSet::new());
    let mut buf = [0u8; 8192];
    let mut slept = suspended_ms();
    loop {
        reconcile(&shared, &mut failed, &mut asked);
        // After suspend, receivers can come back with notifications off and
        // devices with settings reset: re-announce everything.
        let s = suspended_ms();
        if s - slept > 2000 {
            eprintln!("resumed from suspend: re-syncing devices");
            for (node, on) in shared.nodes.lock().unwrap().iter() {
                sync(&shared, node, on);
            }
        }
        slept = s;
        // ponytail: also rescan every 3s as a safety net (missed events, udev ACL lag).
        let Some(fd) = fd else {
            std::thread::sleep(Duration::from_secs(3));
            continue;
        };
        let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut pfd, 1, 3000) } <= 0 {
            continue;
        }
        let mut hidraw = false;
        loop {
            let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
            if n <= 0 {
                break;
            }
            hidraw |= buf[..n as usize].windows(16).any(|w| w == b"SUBSYSTEM=hidraw");
        }
        if hidraw {
            std::thread::sleep(Duration::from_millis(300)); // let udev apply permissions
        }
    }
}

fn main() {
    // Block SIGINT/SIGTERM in every thread; main waits for them with sigwait.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe {
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }

    let input = match input::Input::new() {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("uinput unavailable ({e}); button remapping disabled");
            None
        }
    };
    let shared = Arc::new(Shared {
        config: Mutex::new(config::load()),
        devices: Mutex::default(),
        workers: Mutex::default(),
        nodes: Mutex::default(),
        input: Mutex::new(input),
        touchpad: Mutex::default(),
        app: Mutex::default(),
        pairing: Mutex::default(),
        denied: Mutex::default(),
    });
    if let Err(e) = ipc::start(shared.clone()) {
        eprintln!("ipc: {e}");
        std::process::exit(1);
    }
    eprintln!("clutchd {} listening on {}", env!("CARGO_PKG_VERSION"), ipc::sock_path().display());
    let sh = shared.clone();
    std::thread::Builder::new().name("hotplug".into()).spawn(move || hotplug(sh)).expect("spawn hotplug");

    let mut sig = 0;
    unsafe { libc::sigwait(&set, &mut sig) };
    eprintln!("signal {sig}: restoring devices");
    SHUTTING_DOWN.store(true, std::sync::atomic::Ordering::SeqCst);
    let workers: Vec<_> = shared.workers.lock().unwrap().values().cloned().collect();
    let acks: Vec<_> = workers
        .iter()
        .map(|w| {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let _ = w.send(DevEvent::Shutdown(tx));
            rx
        })
        .collect();
    for rx in acks {
        let _ = rx.recv_timeout(Duration::from_secs(3));
    }
    let _ = std::fs::remove_file(ipc::sock_path());
}
