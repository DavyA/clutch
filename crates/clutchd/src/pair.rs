//! Adding devices: Unifying (open the pairing lock), Bolt (discover, pair, passkey)
//! and Bluetooth (bluetoothctl, which brings its own pairing agent). Also device
//! permissions: a udev rule installed through pkexec.

use crate::Shared;
use clutch_hidpp::Msg;
use serde::Serialize;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const RULES: &str = include_str!("../../../dist/70-clutch.rules");
const RULES_PATH: &str = "/etc/udev/rules.d/70-clutch.rules";
/// Receivers keep their pairing lock / discovery open this long (seconds).
const WINDOW: u8 = 30;

#[derive(Serialize, Clone, Default)]
pub struct Found {
    pub id: String,
    pub name: String,
    /// Likely a compatible device (name, or the HID++ vendor's Bluetooth company id).
    pub likely: bool,
    #[serde(skip)]
    seen: bool,
}

#[derive(Serialize, Default)]
pub struct Pairing {
    /// "" when idle, else "Unifying", "Bolt" or "Bluetooth".
    pub via: String,
    pub node: String,
    /// idle | searching | pairing | passkey | done | failed
    pub state: &'static str,
    pub message: String,
    /// Bluetooth devices in range (pick one).
    pub found: Vec<Found>,
    pub passkey: String,
    /// Passkey is typed on a keyboard (else entered as left/right clicks).
    pub keyboard: bool,
    /// The newly added device.
    pub device: String,
    #[serde(skip)]
    before: BTreeSet<String>,
    #[serde(skip)]
    deadline: Option<Instant>,
    #[serde(skip)]
    bolt: Option<([u8; 6], u8, u8)>, // address, authentication, kind
    #[serde(skip)]
    bt: Option<(Child, ChildStdin)>,
}

fn known_ids(shared: &Shared) -> BTreeSet<String> {
    let mut ids: BTreeSet<String> = shared.workers.lock().unwrap().keys().cloned().collect();
    ids.extend(shared.devices.lock().unwrap().keys().cloned());
    ids
}

fn fail(p: &mut Pairing, msg: impl Into<String>) {
    p.state = "failed";
    p.message = msg.into();
    p.deadline = None;
    p.passkey.clear();
    stop_bluetooth(p);
}

/// End the bluetoothctl session (stops scanning) and reap it.
fn stop_bluetooth(p: &mut Pairing) {
    if let Some((mut child, mut stdin)) = p.bt.take() {
        let _ = stdin.write_all(b"scan off\nquit\n");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

pub fn start(shared: &Arc<Shared>, node: Option<String>) -> Result<(), String> {
    cancel(shared);
    let before = known_ids(shared);
    let mut p = shared.pairing.lock().unwrap();
    *p = Pairing { before, state: "searching", node: node.clone().unwrap_or_default(), ..Default::default() };
    p.deadline = Some(Instant::now() + Duration::from_secs(WINDOW as u64 + 5));
    let Some(node) = node else {
        p.via = "Bluetooth".into();
        p.message =
            "Put the device in pairing mode: hold its Easy-Switch / connect button until the light blinks fast.".into();
        p.deadline = Some(Instant::now() + Duration::from_secs(120));
        drop(p);
        return bluetooth(shared.clone());
    };
    let (hid, via) = {
        let nodes = shared.nodes.lock().unwrap();
        let on = nodes.get(&node).filter(|n| n.receiver).ok_or("no such receiver")?;
        (on.hid.clone(), on.transport)
    };
    p.via = via.into();
    p.message = if via == "Bolt" {
        "Hold the device's Easy-Switch button for 3 seconds, until its light blinks fast."
    } else {
        "Switch the device off and on again."
    }
    .into();
    drop(p);
    let r = if via == "Bolt" {
        hid.write_register(0xFF, 0xC0, &[WINDOW, 0x01]) // start discovery
    } else {
        hid.write_register(0xFF, 0xB2, &[0x01, 0x00, WINDOW]) // open the pairing lock
    };
    r.map(|_| ()).map_err(|e| {
        let mut p = shared.pairing.lock().unwrap();
        fail(&mut p, format!("The receiver refused to pair ({e})"));
        p.message.clone()
    })
}

pub fn cancel(shared: &Shared) {
    let mut p = shared.pairing.lock().unwrap();
    stop_bluetooth(&mut p);
    if matches!(p.state, "searching" | "pairing" | "passkey") && p.via != "Bluetooth" {
        if let Some(on) = shared.nodes.lock().unwrap().get(&p.node) {
            let hid = on.hid.clone();
            let bolt = p.via == "Bolt";
            std::thread::spawn(move || {
                if bolt {
                    let _ = hid.write_register(0xFF, 0xC0, &[0, 0x02]);
                    let _ = hid.request(0xFF, 0x82, 0xC1, &[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                } else {
                    let _ = hid.write_register(0xFF, 0xB2, &[0x02, 0x00, 0x00]);
                }
            });
        }
    }
    *p = Pairing { state: "idle", ..Default::default() };
}

/// Pick a Bluetooth device from `found`.
pub fn choose(shared: &Shared, id: &str) -> Result<(), String> {
    let mut p = shared.pairing.lock().unwrap();
    let name = p.found.iter().find(|f| f.id == id).map(|f| f.name.clone()).ok_or("device not found")?;
    let (_, stdin) = p.bt.as_mut().ok_or("not searching")?;
    write!(stdin, "scan off\npair {id}\n").map_err(|e| e.to_string())?;
    p.state = "pairing";
    p.device = name;
    p.node = id.into();
    p.message = "Pairing…".into();
    p.deadline = Some(Instant::now() + Duration::from_secs(60));
    Ok(())
}

/// Current state; notices the new device once its worker has identified it.
pub fn status(shared: &Shared) -> serde_json::Value {
    let mut p = shared.pairing.lock().unwrap();
    if matches!(p.state, "searching" | "pairing" | "passkey") {
        let added = shared
            .devices
            .lock()
            .unwrap()
            .values()
            .find(|d| {
                d.online
                    && !d.name.is_empty()
                    && !p.before.contains(&d.id)
                    && if p.via == "Bluetooth" {
                        p.state != "searching" && d.address.eq_ignore_ascii_case(&p.node)
                    } else {
                        d.id.starts_with(&format!("{}:", p.node))
                    }
            })
            .map(|d| d.name.clone());
        if let Some(name) = added {
            p.state = "done";
            p.device = name;
            p.message.clear();
            p.passkey.clear();
            p.deadline = None;
            stop_bluetooth(&mut p);
        } else if p.deadline.is_some_and(|d| Instant::now() > d) {
            let msg = match p.state {
                "searching" => "No device showed up. Make sure it is in pairing mode and try again.",
                _ => "The device did not finish pairing. Try again.",
            };
            fail(&mut p, msg);
        }
    }
    let mut v = serde_json::to_value(&*p).unwrap_or_default();
    // Only devices in range with a name are worth offering; likely ones first.
    let mut found: Vec<&Found> = p.found.iter().filter(|f| f.seen && !f.name.is_empty()).collect();
    found.sort_by_key(|f| (!f.likely, f.name.clone()));
    v["found"] = serde_json::json!(found);
    v
}

/// Receiver notifications about pairing (device index 0xFF).
pub fn notify(shared: &Shared, node: &str, m: &Msg) {
    let mut p = shared.pairing.lock().unwrap();
    if p.node != node || !matches!(p.state, "searching" | "pairing" | "passkey") {
        return;
    }
    let d = &m.data;
    match m.sub {
        // Unifying pairing lock.
        0x4A => {
            if m.addr & 0x01 != 0 {
                return; // opened
            }
            match d[0] {
                0 => {
                    // Closed: either a device just paired (it announces itself next) or time ran out.
                    p.state = "pairing";
                    p.message = "Connecting…".into();
                    p.deadline = Some(Instant::now() + Duration::from_secs(6));
                }
                1 => fail(&mut p, "No device showed up in time."),
                2 => fail(&mut p, "This device is not supported by the receiver."),
                3 => fail(&mut p, "The receiver already has six devices. Remove one first."),
                e => fail(&mut p, format!("Pairing failed (error {e}).")),
            }
        }
        // Bolt discovery: details (d[1] == 0) then name (d[1] == 1) per device.
        0x4F => {
            if d[1] == 0 && p.bolt.is_none() {
                let mut addr = [0; 6];
                addr.copy_from_slice(&d[6..12]);
                p.bolt = Some((addr, d[14], d[3]));
                p.keyboard = d[3] == 1;
            } else if d[1] == 1 && p.state == "searching" {
                let Some((addr, auth, kind)) = p.bolt else { return };
                let len = (d[2] as usize).min(13);
                p.device = String::from_utf8_lossy(&d[3..3 + len]).trim_end_matches('\0').to_string();
                p.state = "pairing";
                p.message = "Pairing…".into();
                p.deadline = Some(Instant::now() + Duration::from_secs(90));
                let hid = shared.nodes.lock().unwrap().get(node).map(|n| n.hid.clone());
                drop(p);
                let Some(hid) = hid else { return };
                let entropy = if kind == 1 { 20 } else { 10 };
                let mut req = vec![0x01, 0x00];
                req.extend_from_slice(&addr);
                req.extend_from_slice(&[auth, entropy]);
                // Not on this (reader) thread: it must stay free to receive the reply.
                std::thread::spawn(move || {
                    if let Err(e) = hid.request(0xFF, 0x82, 0xC1, &req) {
                        eprintln!("bolt pair: {e}");
                    }
                });
            }
        }
        // Bolt discovery finished without a device.
        0x53 if m.addr == 0x01 && p.state == "searching" => {
            fail(&mut p, "No device showed up. Make sure it is in pairing mode and try again.")
        }
        // Bolt passkey to enter on the device.
        0x4D => {
            p.passkey = String::from_utf8_lossy(&d[..6]).to_string();
            p.state = "passkey";
            p.message.clear();
        }
        // Bolt pairing finished.
        0x54 if m.addr != 0x00 => {
            if d[0] != 0 {
                fail(&mut p, format!("Pairing failed (error {}). Try again.", d[0]));
            } else {
                p.state = "pairing";
                p.passkey.clear();
                p.message = "Connecting…".into();
                p.deadline = Some(Instant::now() + Duration::from_secs(10));
            }
        }
        _ => {}
    }
}

fn bt_list(filter: &str) -> Vec<(String, String)> {
    let out = Command::new("bluetoothctl").args(["devices", filter]).output();
    let out = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    out.lines()
        .filter_map(|l| l.strip_prefix("Device "))
        .filter_map(|l| l.split_once(' '))
        .map(|(mac, name)| (mac.to_string(), name.to_string()))
        .collect()
}

fn is_mac(s: &str) -> bool {
    s.len() == 17
        && s.chars().enumerate().all(|(i, c)| if i % 3 == 2 { c == ':' || c == '-' } else { c.is_ascii_hexdigit() })
}

fn looks_compatible(name: &str) -> bool {
    ["MX ", "ERGO", "Signature", "Lift", "Pebble", "POP ", "K380", "K780", "M720", "M650"]
        .iter()
        .any(|p| name.starts_with(p) || name.contains(&format!(" {p}")))
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            for c in it.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn bluetooth(shared: Arc<Shared>) -> Result<(), String> {
    let paired: BTreeSet<String> = bt_list("Paired").into_iter().map(|(m, _)| m).collect();
    let cached = bt_list("");
    let mut child = Command::new("bluetoothctl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("bluetoothctl: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    stdin.write_all(b"power on\nscan on\n").map_err(|e| e.to_string())?;
    {
        let mut p = shared.pairing.lock().unwrap();
        p.found = cached
            .into_iter()
            .filter(|(m, n)| !paired.contains(m) && !is_mac(n))
            .map(|(id, name)| Found { likely: looks_compatible(&name), id, name, seen: false })
            .collect();
        p.bt = Some((child, stdin));
    }
    std::thread::Builder::new()
        .name("bluetoothctl".into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                for part in strip_ansi(&line).split('\r') {
                    bt_line(&shared, part.trim().trim_start_matches("[bluetoothctl]>").trim(), &paired);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// One line of bluetoothctl output.
fn bt_line(shared: &Shared, l: &str, paired: &BTreeSet<String>) {
    let mut p = shared.pairing.lock().unwrap();
    if p.via != "Bluetooth" {
        return;
    }
    // The window may be closed: time out here too, so scanning never runs on forever.
    if p.deadline.is_some_and(|d| Instant::now() > d) {
        fail(&mut p, "Timed out. Try again.");
        return;
    }
    // "[NEW] Device MAC Name", "[CHG] Device MAC Name: X", "[CHG] Device MAC RSSI: …"
    let dev = l.strip_prefix("[NEW] Device ").or_else(|| l.strip_prefix("[CHG] Device "));
    if let Some((mac, rest)) = dev.and_then(|d| d.split_once(' ')) {
        if paired.contains(mac) || !is_mac(mac) {
            return;
        }
        let name = if l.starts_with("[NEW]") {
            Some(rest)
        } else {
            rest.strip_prefix("Name: ").or(rest.strip_prefix("Alias: "))
        };
        let idx = match p.found.iter().position(|f| f.id == mac) {
            Some(i) => i,
            None => {
                if p.found.len() >= 200 {
                    return; // rotating private addresses: don't grow forever
                }
                p.found.push(Found { id: mac.into(), ..Default::default() });
                p.found.len() - 1
            }
        };
        let f = &mut p.found[idx];
        f.seen = true;
        if let Some(n) = name.filter(|n| !is_mac(n)) {
            f.name = n.to_string();
            f.likely |= looks_compatible(n);
        }
        f.likely |= rest.contains("ManufacturerData.Key: 0x01da");
        return;
    }
    // Lines starting with "[NEW]", "[DEL]"… can carry a remote device's name: only
    // the agent's lines and bluetoothctl's plain status lines are trusted.
    if !matches!(p.state, "pairing" | "passkey") || (l.starts_with('[') && !l.starts_with("[agent]")) {
        return;
    }
    if l.contains("asskey") || l.contains("PIN code") {
        // "[agent] Passkey: 123456" / "[agent] Confirm passkey 123456 (yes/no):"
        let digits: String = l.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 4 {
            p.passkey = digits;
            p.keyboard = true;
            p.state = "passkey";
            if l.contains("Confirm") {
                if let Some((_, stdin)) = p.bt.as_mut() {
                    let _ = stdin.write_all(b"yes\n");
                }
            }
        }
    } else if l.contains("Pairing successful") {
        p.state = "pairing";
        p.passkey.clear();
        p.message = "Connecting…".into();
        let mac = p.node.clone();
        if let Some((_, stdin)) = p.bt.as_mut() {
            let _ = write!(stdin, "trust {mac}\nconnect {mac}\n");
        }
    } else if l.starts_with("Failed to pair")
        || l.contains("AuthenticationFailed")
        || l.contains("AuthenticationCanceled")
    {
        fail(&mut p, format!("Pairing failed: {}", l.rsplit(' ').next().unwrap_or(l)));
    }
}

/// Is the udev rule in effect missing or older than ours? A copy in /etc (manual
/// install) overrides the packaged one in /usr/lib.
pub fn rules_outdated() -> bool {
    let active =
        [RULES_PATH, "/usr/lib/udev/rules.d/70-clutch.rules"].into_iter().find(|p| std::path::Path::new(p).exists());
    active.and_then(|p| std::fs::read_to_string(p).ok()).is_none_or(|s| s != RULES)
}

/// Install the udev rule as root (polkit asks for the password) and re-apply it.
pub fn fix_permissions() -> Result<(), String> {
    let script = format!(
        "cat > {RULES_PATH} && udevadm control --reload && udevadm trigger --action=change --subsystem-match=hidraw --subsystem-match=misc"
    );
    let mut c = Command::new("pkexec")
        .args(["/bin/sh", "-c", &script])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("pkexec: {e}"))?;
    c.stdin.take().unwrap().write_all(RULES.as_bytes()).map_err(|e| e.to_string())?;
    let st = c.wait().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err("Permission was not granted.".into())
    }
}

/// Desktop notification offering to fix permissions for a device we can't open.
pub fn ask_permission(names: String) {
    std::thread::spawn(move || {
        let out = Command::new("notify-send")
            .args(["-a", "Clutch", "-i", "clutch", "--wait", "--action=fix=Allow access"])
            .args(["New device found", &format!("Clutch needs permission to configure {names}.")])
            .output();
        if out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "fix") {
            if let Err(e) = fix_permissions() {
                eprintln!("permissions: {e}");
            }
        }
    });
}
