//! Newline-delimited JSON over a Unix socket.
//! Request:  {"id": 1, "method": "devices", "params": {...}}
//! Response: {"id": 1, "result": ...} or {"id": 1, "error": "..."}

use crate::config::{self, DeviceConfig};
use crate::device::{DevEvent, DeviceInfo};
use crate::Shared;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub fn sock_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/clutch-{}", unsafe { libc::getuid() })));
    dir.join("clutch.sock")
}

pub fn start(shared: Arc<Shared>) -> std::io::Result<()> {
    let p = sock_path();
    if UnixStream::connect(&p).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "clutchd is already running"));
    }
    let _ = std::fs::remove_file(&p);
    std::fs::create_dir_all(p.parent().unwrap())?;
    let l = UnixListener::bind(&p)?;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new().name("ipc".into()).spawn(move || {
        for s in l.incoming().flatten() {
            let sh = shared.clone();
            let _ = std::thread::Builder::new().name("ipc-conn".into()).spawn(move || serve(sh, s));
        }
    })?;
    Ok(())
}

fn serve(shared: Arc<Shared>, s: UnixStream) {
    let Ok(r) = s.try_clone() else { return };
    let mut w = s;
    for line in BufReader::new(r).lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(req) => match handle(&shared, &req) {
                Ok(v) => json!({"id": req["id"], "result": v}),
                Err(e) => json!({"id": req["id"], "error": e}),
            },
            Err(e) => json!({"id": null, "error": format!("bad request: {e}")}),
        };
        if writeln!(w, "{resp}").is_err() {
            return;
        }
    }
}

fn param<T: serde::de::DeserializeOwned>(p: &Value, k: &str) -> Result<T, String> {
    serde_json::from_value(p[k].clone()).map_err(|e| format!("param {k}: {e}"))
}

pub fn broadcast(shared: &Shared, ev: impl Fn() -> DevEvent) {
    for tx in shared.workers.lock().unwrap().values() {
        let _ = tx.send(ev());
    }
}

/// One entry per physical device. A device paired on several paths (Bolt and
/// Bluetooth, say) shows once, as its active connection, with every path in `paths`.
/// Same name = same device (settings are keyed by name too), unless both paths are
/// online at once or report different serial numbers.
fn devices(shared: &Shared) -> Value {
    let all: Vec<DeviceInfo> =
        shared.devices.lock().unwrap().values().filter(|d| !d.name.is_empty()).cloned().collect();
    let out: Vec<Value> = merge(all)
        .into_iter()
        .map(|(d, paths)| {
            let mut v = json!(d);
            v["paths"] = json!(paths);
            v
        })
        .collect();
    json!(out)
}

fn merge(mut all: Vec<DeviceInfo>) -> Vec<(DeviceInfo, Vec<Value>)> {
    all.sort_by_key(|d| !d.online);
    let mut out: Vec<(DeviceInfo, Vec<Value>)> = Vec::new();
    for d in all {
        let path = json!({"id": d.id, "transport": d.transport, "online": d.online, "address": d.address});
        let same = |p: &DeviceInfo| {
            p.name == d.name
                && !(p.online && d.online)
                && (p.unit_id.is_empty() || d.unit_id.is_empty() || p.unit_id == d.unit_id)
        };
        match out.iter_mut().find(|(p, _)| same(p)) {
            Some((_, paths)) => paths.push(path),
            None => out.push((d, vec![path])),
        }
    }
    out.sort_by(|(a, _), (b, _)| (!a.online, a.kind != "mouse", &a.name).cmp(&(!b.online, b.kind != "mouse", &b.name)));
    out
}

#[test]
fn merge_paths() {
    let d = |id: &str, name: &str, t: &str, online: bool, unit: &str| DeviceInfo {
        id: id.into(),
        name: name.into(),
        transport: t.into(),
        online,
        unit_id: unit.into(),
        ..Default::default()
    };
    let m = merge(vec![
        d("hidraw2:2", "MX", "Bolt", false, "A1"),
        d("hidraw14:255", "MX", "Bluetooth", true, "A1"),
        d("hidraw10:1", "MX", "Unifying", true, "B2"), // a second, different MX
        d("hidraw2:1", "Keys", "Bolt", true, ""),
    ]);
    let ids = |i: usize| m[i].1.iter().map(|p| p["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(m.len(), 3);
    let mx = m.iter().position(|(p, _)| p.id == "hidraw14:255").unwrap();
    assert_eq!(ids(mx), ["hidraw14:255", "hidraw2:2"]); // active path first
    assert!(m.iter().any(|(p, paths)| p.id == "hidraw10:1" && paths.len() == 1));
}

/// Unpair one connection path: from its receiver slot, or from BlueZ.
fn remove_device(shared: &Shared, id: &str) -> Result<(), String> {
    let info = shared.devices.lock().unwrap().get(id).cloned().ok_or("no such device")?;
    let (node, idx) = id.rsplit_once(':').ok_or("bad id")?;
    let idx: u8 = idx.parse().map_err(|_| "bad id")?;
    let recv = shared.nodes.lock().unwrap().get(node).filter(|n| n.receiver).map(|n| (n.hid.clone(), n.transport));
    let mut gone = vec![id.to_string()];
    if let Some((hid, kind)) = recv {
        let r = if kind == "Bolt" {
            hid.request(0xFF, 0x82, 0xC1, &[0x03, idx])
        } else {
            hid.write_register(0xFF, 0xB2, &[0x03, idx])
        };
        r.map_err(|e| format!("The receiver refused ({e})"))?;
    } else if info.transport == "Bluetooth" && !info.address.is_empty() {
        let out = std::process::Command::new("bluetoothctl")
            .args(["remove", &info.address])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        if !text.contains("removed") && !text.contains("not available") {
            return Err(format!("bluetoothctl: {}", text.trim()));
        }
        // Earlier connections of the same device used other hidraw nodes.
        gone.extend(
            shared.devices.lock().unwrap().values().filter(|d| d.address == info.address).map(|d| d.id.clone()),
        );
    } else {
        return Err("A device on a USB cable is removed by unplugging it.".into());
    }
    eprintln!("{} ({id}): removed", info.name);
    for g in &gone {
        shared.workers.lock().unwrap().remove(g);
        shared.devices.lock().unwrap().remove(g);
    }
    Ok(())
}

fn handle(shared: &Arc<Shared>, req: &Value) -> Result<Value, String> {
    let p = &req["params"];
    match req["method"].as_str().unwrap_or_default() {
        "ping" => Ok(json!("pong")),
        "devices" => Ok(devices(shared)),
        "remove_device" => remove_device(shared, &param::<String>(p, "id")?).map(|_| Value::Null),
        "config" => Ok(json!(*shared.config.lock().unwrap())),
        "set_device_config" => {
            let name: String = param(p, "name")?;
            let dc: DeviceConfig = param(p, "config")?;
            let mut c = shared.config.lock().unwrap();
            c.devices.insert(name, dc);
            config::save(&c).map_err(|e| format!("save config: {e}"))?;
            drop(c);
            broadcast(shared, || DevEvent::Apply);
            Ok(Value::Null)
        }
        "set_options" => {
            // Global tuning knobs; absent fields stay as they are.
            let mut c = shared.config.lock().unwrap();
            let num = |k: &str| p[k].as_f64().filter(|v| v.is_finite() && *v > 0.0);
            if let Some(v) = num("swipe_speed") {
                c.swipe_speed = v.min(10.0);
            }
            if let Some(v) = num("pan_speed") {
                c.pan_speed = v.min(20.0);
            }
            if let Some(v) = num("gesture_threshold") {
                c.gesture_threshold = (v as i32).clamp(5, 1000);
            }
            config::save(&c).map_err(|e| format!("save config: {e}"))?;
            Ok(Value::Null)
        }
        "reload" => {
            *shared.config.lock().unwrap() = config::load();
            broadcast(shared, || DevEvent::Apply);
            Ok(Value::Null)
        }
        "set_host" => {
            let id: String = param(p, "id")?;
            let host: u8 = param(p, "host")?;
            let (tx, rx) = mpsc::sync_channel(1);
            let w = shared.workers.lock().unwrap().get(&id).cloned().ok_or("no such device")?;
            w.send(DevEvent::SetHost(host, tx)).map_err(|_| "device gone")?;
            rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "timeout")??;
            Ok(Value::Null)
        }
        "set_active_app" => {
            let app: String = param(p, "app")?;
            let mut a = shared.app.lock().unwrap();
            if a.active != app {
                if !app.is_empty() {
                    a.seen.insert(app.clone());
                }
                a.active = app;
                drop(a);
                broadcast(shared, || DevEvent::ApplyButtons);
            }
            Ok(Value::Null)
        }
        "apps" => Ok(json!(*shared.app.lock().unwrap())),
        "receivers" => {
            let nodes = shared.nodes.lock().unwrap();
            let mut r: Vec<_> = nodes
                .iter()
                .filter(|(_, n)| n.receiver)
                .map(|(node, n)| json!({"node": node, "kind": n.transport, "name": crate::hid_name(node)}))
                .collect();
            r.sort_by_key(|v| v["node"].to_string());
            Ok(json!(r))
        }
        "pair_start" => crate::pair::start(shared, p["node"].as_str().map(str::to_string)).map(|_| Value::Null),
        "pair_choose" => crate::pair::choose(shared, &param::<String>(p, "id")?).map(|_| Value::Null),
        "pair_cancel" => {
            crate::pair::cancel(shared);
            Ok(Value::Null)
        }
        "pair_status" => Ok(crate::pair::status(shared)),
        "permissions" => {
            let denied: Vec<String> = shared.denied.lock().unwrap().keys().map(|n| crate::hid_name(n)).collect();
            Ok(json!({"denied": denied, "rules_outdated": crate::pair::rules_outdated()}))
        }
        "fix_permissions" => {
            // pkexec waits for the user: answer now, the UI polls "permissions".
            std::thread::spawn(|| {
                if let Err(e) = crate::pair::fix_permissions() {
                    eprintln!("permissions: {e}");
                }
            });
            Ok(Value::Null)
        }
        m => Err(format!("unknown method {m:?}")),
    }
}
