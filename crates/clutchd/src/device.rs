//! One worker thread per device slot. Owns all I/O to that device, so a slow or
//! sleeping device never stalls another one.

use crate::config::{Action, DeviceConfig};
use crate::input::parse_keys;
use crate::Shared;
use clutch_hidpp::features::{self as f, BacklightMode, Control};
use clutch_hidpp::{Device, Error, Hidraw, Msg, Result};
use evdev::KeyCode;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BATTERY_POLL: Duration = Duration::from_secs(300);

pub enum DevEvent {
    Online,
    Offline,
    Hidpp(Msg),
    /// Config changed: re-apply everything.
    Apply,
    /// Active app changed: re-apply button mappings only.
    ApplyButtons,
    SetHost(u8, SyncSender<std::result::Result<(), String>>),
    /// Undivert everything, then exit.
    Shutdown(SyncSender<()>),
}

#[derive(Serialize, Clone, Default, Debug)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub transport: String,
    /// Bluetooth address, for unpairing.
    pub address: String,
    pub online: bool,
    pub unit_id: String,
    pub firmware: String,
    pub battery: Option<Battery>,
    pub dpi: Option<u16>,
    pub dpi_list: Vec<u16>,
    pub freespin: Option<bool>,
    pub smartshift: Option<u8>,
    pub hires_scroll: Option<bool>,
    pub scroll_invert: Option<bool>,
    pub thumbwheel_invert: Option<bool>,
    pub fn_swap: Option<bool>,
    pub backlight: Option<String>,
    pub backlight_level: Option<u8>,
    pub backlight_levels: Option<u8>,
    pub host_count: Option<u8>,
    pub current_host: Option<u8>,
    pub controls: Vec<ControlInfo>,
}

#[derive(Serialize, Clone, Copy, Debug)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct ControlInfo {
    pub cid: u16,
    pub name: String,
    pub divertable: bool,
    pub gesture: bool,
}

pub fn spawn(shared: Arc<Shared>, hid: Arc<Hidraw>, idx: u8, id: String, transport: &str) -> Sender<DevEvent> {
    let (tx, rx) = mpsc::channel();
    let node = id.split(':').next().unwrap_or_default();
    let address = if transport == "Bluetooth" { crate::hid_prop(node, "HID_UNIQ") } else { String::new() };
    let info = DeviceInfo { id: id.clone(), transport: transport.into(), address, ..Default::default() };
    let mut w = Worker {
        shared,
        dev: Device::new(hid, idx),
        info,
        controls: Vec::new(),
        diverted: HashMap::new(),
        buttons: BTreeMap::new(),
        held: Vec::new(),
        held_keys: HashMap::new(),
        gesture: None,
        thumb_step: 1,
        thumb_acc: 0,
        thumb_diverted: false,
        precision: None,
        low_warned: false,
        pan: None,
        swipe: None,
    };
    std::thread::Builder::new()
        .name(id)
        .spawn(move || {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.run(rx))).is_err() {
                eprintln!("{}: worker crashed", w.info.id);
            }
            w.release_all(); // also after a crash: never leave keys or fingers down
            w.shared.devices.lock().unwrap().remove(&w.info.id);
        })
        .expect("spawn device thread");
    tx
}

struct Worker {
    shared: Arc<Shared>,
    dev: Device,
    info: DeviceInfo,
    controls: Vec<Control>,
    /// cid -> 0 native, 1 diverted, 2 diverted + raw XY. Missing = unknown.
    diverted: HashMap<u16, u8>,
    /// Effective mapping (base + active app profile).
    buttons: BTreeMap<u16, Action>,
    held: Vec<u16>,
    held_keys: HashMap<u16, Vec<KeyCode>>,
    gesture: Option<(u16, i32, i32)>,
    /// Diverted thumb wheel units per action.
    thumb_step: i32,
    thumb_acc: i32,
    thumb_diverted: bool,
    /// (cid, DPI to restore) while a precision-mode button is held.
    precision: Option<(u16, u16)>,
    low_warned: bool,
    pan: Option<Pan>,
    swipe: Option<Swipe>,
}

/// Touchpad-swipe state while a swipe button is held.
struct Swipe {
    cid: u16,
    fingers: u8,
    /// Fingers are down (we waited for some movement, so a click stays a click).
    active: bool,
    /// Movement before activation, then fractional remainders.
    x: f64,
    y: f64,
    since: Instant,
}

/// Panning state: fractional and sub-notch remainders carried between events.
#[derive(Default)]
struct Pan {
    cid: u16,
    v: f64,
    h: f64,
    notch_v: i32,
    notch_h: i32,
}

impl Pan {
    /// Mouse movement -> (hi-res v, hi-res h, notches v, notches h).
    /// Natural direction: the page follows the mouse, like dragging it.
    fn step(&mut self, dx: i16, dy: i16, speed: f64) -> (i32, i32, i32, i32) {
        self.v += dy as f64 * speed;
        self.h -= dx as f64 * speed;
        let (vi, hi) = (self.v.trunc() as i32, self.h.trunc() as i32);
        self.v -= vi as f64;
        self.h -= hi as f64;
        self.notch_v += vi;
        self.notch_h += hi;
        let (nv, nh) = (self.notch_v / 120, self.notch_h / 120);
        self.notch_v -= nv * 120;
        self.notch_h -= nh * 120;
        (vi, hi, nv, nh)
    }
}

/// Swallow "this device can't do that"; propagate "device is gone".
fn opt<T>(what: &str, r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_gone() => Err(e),
        Err(Error::Unsupported) => Ok(None),
        Err(e) => {
            eprintln!("{what}: {e}");
            Ok(None)
        }
    }
}

fn direction(dx: i32, dy: i32, threshold: i32) -> &'static str {
    if dx.abs().max(dy.abs()) < threshold {
        "click"
    } else if dx.abs() > dy.abs() {
        if dx > 0 {
            "right"
        } else {
            "left"
        }
    } else if dy > 0 {
        "down"
    } else {
        "up"
    }
}

impl Worker {
    fn run(&mut self, rx: mpsc::Receiver<DevEvent>) {
        let mut next_poll = Instant::now() + BATTERY_POLL;
        loop {
            let r = match rx.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
                Ok(DevEvent::Online) => {
                    self.connect();
                    Ok(())
                }
                Ok(DevEvent::Offline) => {
                    self.offline();
                    Ok(())
                }
                Ok(DevEvent::Hidpp(m)) => {
                    if !self.info.online {
                        self.connect();
                    }
                    self.notification(m);
                    Ok(())
                }
                Ok(DevEvent::Apply) if self.info.online => self.apply().and_then(|_| self.read_state()),
                Ok(DevEvent::ApplyButtons) if self.info.online => self.apply_buttons(&self.config()),
                Ok(DevEvent::SetHost(h, tx)) => {
                    let r = if self.info.online { f::set_host(&mut self.dev, h) } else { Err(Error::Timeout) };
                    let _ = tx.send(r.map_err(|e| e.to_string()));
                    Ok(())
                }
                Ok(DevEvent::Shutdown(tx)) => {
                    self.restore();
                    let _ = tx.send(());
                    return;
                }
                Ok(_) => Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    next_poll = Instant::now() + BATTERY_POLL;
                    if self.info.online {
                        opt("battery", f::battery(&mut self.dev)).map(|b| self.info.battery = b.map(Into::into))
                    } else {
                        Ok(())
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.release_all(); // transport gone: never leave keys stuck down
                    return;
                }
            };
            if let Err(e) = r {
                if e.is_gone() {
                    self.offline();
                } else {
                    eprintln!("{}: {e}", self.info.name);
                }
            }
            self.battery_alert();
            self.publish();
        }
    }

    /// Desktop notification once when the battery gets low.
    fn battery_alert(&mut self) {
        let Some(b) = self.info.battery else { return };
        if b.charging || b.percent > 20 {
            self.low_warned = false;
        } else if b.percent <= 10 && !self.low_warned && self.info.online {
            self.low_warned = true;
            let msg = format!("{} battery is at {}%", self.info.name, b.percent);
            eprintln!("{msg}");
            std::thread::spawn(move || {
                let _ = std::process::Command::new("notify-send")
                    .args(["-a", "Clutch", "-i", "battery-caution", "Battery low", &msg])
                    .status();
            });
        }
    }

    fn publish(&self) {
        self.shared.devices.lock().unwrap().insert(self.info.id.clone(), self.info.clone());
    }

    fn config(&self) -> DeviceConfig {
        self.shared.config.lock().unwrap().devices.get(&self.info.name).cloned().unwrap_or_default()
    }

    fn release_all(&mut self) {
        let keys: Vec<KeyCode> = self.held_keys.drain().flat_map(|(_, k)| k).collect();
        if !keys.is_empty() {
            self.with_input(|i| i.release(&keys));
        }
        self.held.clear();
        self.gesture = None;
        self.pan = None;
        if self.swipe.take().is_some_and(|s| s.active) {
            self.with_touchpad(|t| t.end()); // never leave fingers on the pad
        }
    }

    /// Fingers go down only after `start` counts of travel: pressing a thumb button
    /// nudges the mouse, and a micro-swipe would make GNOME cancel and swallow the click.
    fn swipe_move(&mut self, dx: i16, dy: i16, speed: f64, start: f64) {
        let Some(s) = self.swipe.as_mut() else { return };
        if !s.active {
            s.x += dx as f64;
            s.y += dy as f64;
            // A hand-pressed click drags the mouse up to ~3 mm (130 counts at 1000 dpi)
            // in its first 250 ms: only a clear fling (~1 cm) starts a swipe that early.
            let travel = s.x.abs().max(s.y.abs());
            let ms = s.since.elapsed().as_millis();
            let need = if ms < 250 { 8.0 * start } else { 2.0 * start };
            if travel < need {
                return;
            }
            s.active = true;
            eprintln!("{}: swipe (moved {:.0},{:.0} in {ms} ms)", self.info.name, s.x, s.y);
            let fingers = s.fingers;
            self.with_touchpad(|t| t.begin(fingers));
            let s = self.swipe.as_mut().unwrap();
            s.x *= speed;
            s.y *= speed;
        } else {
            s.x += dx as f64 * speed;
            s.y += dy as f64 * speed;
        }
        let s = self.swipe.as_mut().unwrap();
        let (mx, my) = (s.x.trunc() as i32, s.y.trunc() as i32);
        s.x -= mx as f64;
        s.y -= my as f64;
        self.with_touchpad(|t| t.moved(mx, my));
    }

    fn with_touchpad(&self, op: impl FnOnce(&mut crate::touchpad::Touchpad)) {
        if let Some(t) = self.shared.touchpad.lock().unwrap().as_mut() {
            op(t);
        }
    }

    fn offline(&mut self) {
        if self.info.online {
            eprintln!("{} ({}) offline", self.info.name, self.info.id);
        }
        self.info.online = false;
        self.release_all();
    }

    fn connect(&mut self) {
        self.dev.forget_features();
        self.release_all();
        match self.init() {
            Ok(()) => eprintln!("{} ({}) online via {}", self.info.name, self.info.id, self.info.transport),
            Err(e) => {
                self.info.online = false;
                if !e.is_gone() {
                    eprintln!("{}: init failed: {e}", self.info.id);
                }
            }
        }
    }

    fn init(&mut self) -> Result<()> {
        let (major, _) = self.dev.ping()?;
        if major < 2 {
            return Err(Error::Unsupported); // HID++ 1.0 devices: nothing to configure
        }
        let d = &mut self.dev;
        self.info.name = f::name(d)?;
        self.info.kind = opt("kind", f::kind(d))?.unwrap_or("unknown").into();
        let (unit, fw) = opt("firmware", f::firmware(d))?.unwrap_or_default();
        let same = !unit.is_empty() && unit == self.info.unit_id && fw == self.info.firmware;
        (self.info.unit_id, self.info.firmware) = (unit, fw);
        if same {
            // Reconnect of the same device: keep the control list (MX Keys has ~20),
            // but a diverted control may or may not have survived, so rewrite those.
            self.diverted.retain(|_, v| *v == 0);
        } else {
            self.diverted.clear(); // unknown state: write every control once
            self.controls = opt("controls", f::controls(d))?.unwrap_or_default();
            self.info.controls = self
                .controls
                .iter()
                .map(|c| ControlInfo {
                    cid: c.cid,
                    name: f::control_name(c.cid),
                    divertable: c.divertable,
                    gesture: c.raw_xy,
                })
                .collect();
            self.info.dpi_list = opt("dpi list", f::dpi_list(d))?.unwrap_or_default();
            // One action per native detent, e.g. 120 / 18 on an MX Master 3S.
            self.thumb_step = match opt("thumbwheel info", f::thumbwheel_resolution(d))? {
                Some((native, diverted)) if native > 0 => (diverted / native).max(1) as i32,
                _ => 1,
            };
        }
        self.thumb_diverted = false; // devices reset reporting on reconnect
        self.info.online = true;
        self.apply()?;
        if let Some((_, dpi)) = self.precision.take() {
            opt("restore dpi", f::set_dpi(&mut self.dev, dpi))?; // dropped while held
        }
        self.read_state()
    }

    fn apply(&mut self) -> Result<()> {
        let c = self.config();
        let d = &mut self.dev;
        if let Some(v) = c.dpi {
            opt("set dpi", f::set_dpi(d, v))?;
        }
        if c.freespin.is_some() || c.smartshift.is_some() {
            opt("set smartshift", f::set_smartshift(d, c.freespin, c.smartshift))?;
        }
        if c.hires_scroll.is_some() || c.scroll_invert.is_some() {
            if let Some(mut m) = opt("wheel mode", f::wheel_mode(d))? {
                let set = |m: &mut u8, bit: u8, on: Option<bool>| {
                    if let Some(on) = on {
                        *m = if on { *m | bit } else { *m & !bit };
                    }
                };
                set(&mut m, 2, c.hires_scroll);
                set(&mut m, 4, c.scroll_invert);
                opt("set wheel mode", f::set_wheel_mode(d, m))?;
            }
        }
        let divert = !c.thumbwheel.is_empty();
        if c.thumbwheel_invert.is_some() || divert || self.thumb_diverted {
            let inv = c.thumbwheel_invert.or(self.info.thumbwheel_invert).unwrap_or(false);
            if opt("set thumbwheel", f::set_thumbwheel(d, divert, inv))?.is_some() {
                self.thumb_diverted = divert;
            }
        }
        if let Some(on) = c.fn_swap {
            opt("set fn swap", f::set_fn_swap(d, on))?;
        }
        if let Some(mode) = c.backlight.as_deref() {
            let mode = match mode {
                "off" => BacklightMode::Off,
                "manual" => BacklightMode::Manual,
                _ => BacklightMode::Auto,
            };
            opt("set backlight", f::set_backlight(d, mode, c.backlight_level.unwrap_or(4)))?;
        }
        self.apply_buttons(&c)
    }

    fn apply_buttons(&mut self, c: &DeviceConfig) -> Result<()> {
        let app = self.shared.app.lock().unwrap().active.clone();
        let buttons = c.buttons_for(&app);
        // A held control whose action changes (profile switch) may be undiverted and
        // never report its release: let go of everything now rather than leave a key down.
        if self.held.iter().any(|cid| buttons.get(cid) != self.buttons.get(cid)) {
            self.release_all();
        }
        self.buttons = buttons;
        let swipes = self.buttons.values().chain(c.profiles.values().flat_map(|p| p.values()));
        if swipes.into_iter().any(|a| matches!(a, Action::Swipe { .. })) {
            // Create it ahead of use: the compositor needs a moment to pick it up.
            let mut tp = self.shared.touchpad.lock().unwrap();
            if tp.is_none() {
                match crate::touchpad::Touchpad::new() {
                    Ok(t) => *tp = Some(t),
                    Err(e) => eprintln!("virtual touchpad: {e}"),
                }
            }
        }
        for ctl in self.controls.clone().iter().filter(|c| c.divertable) {
            let want = match self.buttons.get(&ctl.cid) {
                None | Some(Action::Default) => 0,
                Some(Action::Gesture { .. } | Action::Pan | Action::Swipe { .. }) if ctl.raw_xy => 2,
                Some(_) => 1,
            };
            if self.diverted.get(&ctl.cid) != Some(&want) {
                opt("divert", f::divert(&mut self.dev, ctl, want > 0, want == 2))?;
                self.diverted.insert(ctl.cid, want);
            }
        }
        Ok(())
    }

    /// Hand every diverted control back to the device (daemon exit).
    fn restore(&mut self) {
        self.release_all();
        if !self.info.online {
            return;
        }
        for ctl in self.controls.clone().iter() {
            if self.diverted.get(&ctl.cid).is_some_and(|&v| v > 0) {
                let _ = f::divert(&mut self.dev, ctl, false, false);
            }
        }
        if let Some((_, dpi)) = self.precision.take() {
            let _ = f::set_dpi(&mut self.dev, dpi);
        }
        if self.thumb_diverted {
            let _ = f::set_thumbwheel(&mut self.dev, false, self.info.thumbwheel_invert.unwrap_or(false));
        }
    }

    fn read_state(&mut self) -> Result<()> {
        let d = &mut self.dev;
        let i = &mut self.info;
        i.battery = opt("battery", f::battery(d))?.map(Into::into);
        i.dpi = opt("dpi", f::dpi(d))?;
        let ss = opt("smartshift", f::smartshift(d))?;
        (i.freespin, i.smartshift) = (ss.map(|s| s.0), ss.map(|s| s.1));
        let wm = opt("wheel mode", f::wheel_mode(d))?;
        (i.hires_scroll, i.scroll_invert) = (wm.map(|m| m & 2 != 0), wm.map(|m| m & 4 != 0));
        i.thumbwheel_invert = opt("thumbwheel", f::thumbwheel(d))?.map(|t| t.1);
        i.fn_swap = opt("fn swap", f::fn_swap(d))?;
        let bl = opt("backlight", f::backlight(d))?;
        i.backlight = bl.map(|b| format!("{:?}", b.0).to_lowercase());
        i.backlight_level = bl.map(|b| b.1);
        if bl.is_some() {
            i.backlight_levels = opt("backlight levels", f::backlight_levels(d))?;
        }
        let h = opt("hosts", f::hosts(d))?;
        (i.host_count, i.current_host) = (h.map(|h| h.0), h.map(|h| h.1));
        Ok(())
    }

    fn notification(&mut self, m: Msg) {
        match (self.dev.feature_at(m.sub), m.function()) {
            (Some(f::REPROG_V4), 0) => self.buttons_event(f::parse_buttons(&m.data)),
            (Some(f::REPROG_V4), 1) => {
                let (dx, dy) = f::parse_raw_xy(&m.data);
                if let Some(g) = &mut self.gesture {
                    g.1 += dx as i32;
                    g.2 += dy as i32;
                }
                if self.swipe.is_some() {
                    let c = self.shared.config.lock().unwrap();
                    let (speed, start) = (c.swipe_speed, c.gesture_threshold as f64);
                    drop(c);
                    self.swipe_move(dx, dy, speed, start);
                }
                if self.pan.is_some() {
                    let speed = self.shared.config.lock().unwrap().pan_speed;
                    let s = self.pan.as_mut().map(|p| p.step(dx, dy, speed)).unwrap_or_default();
                    self.with_input(|i| i.scroll(s.0, s.1, s.2, s.3));
                }
            }
            (Some(f::THUMBWHEEL), 0) if self.thumb_diverted => {
                let (rot, stopped) = f::parse_thumbwheel(&m.data);
                // Clamped: one garbled report must not fire thousands of actions.
                self.thumb_acc = (self.thumb_acc + rot as i32).clamp(-8 * self.thumb_step, 8 * self.thumb_step);
                let actions = self.config().thumbwheel;
                while self.thumb_acc.abs() >= self.thumb_step {
                    let dir = if self.thumb_acc > 0 { "right" } else { "left" };
                    self.thumb_acc -= self.thumb_step * self.thumb_acc.signum();
                    if let Some(a) = actions.get(dir) {
                        self.run_action(a);
                    }
                }
                if stopped {
                    self.thumb_acc = 0;
                }
            }
            (Some(feat @ (f::BATTERY | f::UNIFIED_BATTERY)), 0) => {
                if let Some(b) = f::parse_battery(feat, &m.data) {
                    self.info.battery = Some(b.into());
                }
            }
            _ => {}
        }
    }

    fn buttons_event(&mut self, now: Vec<u16>) {
        let prev = std::mem::replace(&mut self.held, now.clone());
        for &c in now.iter().filter(|c| !prev.contains(c)) {
            self.press(c);
        }
        for &c in prev.iter().filter(|c| !now.contains(c)) {
            self.release(c);
        }
    }

    fn press(&mut self, cid: u16) {
        match self.buttons.get(&cid).cloned() {
            Some(Action::Keys { keys }) => {
                let k = parse_keys(&keys);
                self.with_input(|i| i.press(&k));
                self.held_keys.insert(cid, k);
            }
            Some(Action::Gesture { .. }) => self.gesture = Some((cid, 0, 0)),
            Some(Action::Pan) => self.pan = Some(Pan { cid, ..Default::default() }),
            Some(Action::Swipe { fingers, .. }) => {
                self.swipe = Some(Swipe { cid, fingers, active: false, x: 0.0, y: 0.0, since: Instant::now() })
            }
            Some(Action::Dpi { dpi }) => {
                if let Some(cur) = self.info.dpi {
                    if self.precision.is_none() && f::set_dpi(&mut self.dev, dpi).is_ok() {
                        self.precision = Some((cid, cur));
                    }
                }
            }
            Some(a) => self.run_action(&a),
            None => {}
        }
    }

    fn release(&mut self, cid: u16) {
        if let Some(k) = self.held_keys.remove(&cid) {
            self.with_input(|i| i.release(&k));
        }
        if self.pan.as_ref().is_some_and(|p| p.cid == cid) {
            self.pan = None;
        }
        if let Some(s) = self.swipe.take_if(|s| s.cid == cid) {
            if s.active {
                self.with_touchpad(|t| t.end());
            } else if let Some(Action::Swipe { click: Some(a), .. }) = self.buttons.get(&cid).cloned() {
                eprintln!("{}: swipe button click (moved {:.0},{:.0})", self.info.name, s.x, s.y);
                self.run_action(&a);
            }
        }
        if let Some((_, restore)) = self.precision.filter(|p| p.0 == cid) {
            self.precision = None;
            let _ = f::set_dpi(&mut self.dev, restore);
        }
        let Some((g, dx, dy)) = self.gesture.filter(|g| g.0 == cid) else { return };
        self.gesture = None;
        let threshold = self.shared.config.lock().unwrap().gesture_threshold;
        if let Some(Action::Gesture { gestures }) = self.buttons.get(&g) {
            let dir = direction(dx, dy, threshold);
            eprintln!("{}: gesture {dir} (moved {dx},{dy})", self.info.name);
            if let Some(a) = gestures.get(dir).cloned() {
                self.run_action(&a);
            }
        }
    }

    /// One-shot actions (gesture results, commands).
    fn run_action(&mut self, a: &Action) {
        match a {
            Action::Keys { keys } => {
                let k = parse_keys(keys);
                self.with_input(|i| i.tap(&k));
            }
            Action::Command { command } => {
                let cmd = command.clone();
                // Own thread so the child is reaped without blocking input.
                std::thread::spawn(move || {
                    if let Err(e) = std::process::Command::new("sh").arg("-c").arg(&cmd).status() {
                        eprintln!("command {cmd:?}: {e}");
                    }
                });
            }
            Action::ToggleSmartShift => {
                let d = &mut self.dev;
                if let Ok((free, _)) = f::smartshift(d) {
                    if f::set_smartshift(d, Some(!free), None).is_ok() {
                        self.info.freespin = Some(!free);
                    }
                }
            }
            Action::Default
            | Action::Disabled
            | Action::Gesture { .. }
            | Action::Dpi { .. }
            | Action::Pan
            | Action::Swipe { .. } => {}
        }
    }

    fn with_input(&self, op: impl FnOnce(&mut crate::input::Input)) {
        if let Some(i) = self.shared.input.lock().unwrap().as_mut() {
            op(i);
        }
    }
}

impl From<f::Battery> for Battery {
    fn from(b: f::Battery) -> Self {
        Battery { percent: b.percent, charging: b.charging }
    }
}

#[test]
fn pan_keeps_remainders() {
    let mut p = Pan::default();
    // 50 counts down at speed 2 = 100 hi-res units, no full notch yet.
    assert_eq!(p.step(0, 50, 2.0), (100, 0, 0, 0));
    // 10 more = 120 total: one notch. Rightward movement scrolls left (negative).
    assert_eq!(p.step(30, 10, 2.0), (20, -60, 1, 0));
    // Fractions carry over instead of being lost.
    assert_eq!(p.step(0, 1, 0.5), (0, 0, 0, 0));
    assert_eq!(p.step(0, 1, 0.5), (1, 0, 0, 0));
}

#[test]
fn gesture_directions() {
    assert_eq!(direction(3, -4, 50), "click");
    assert_eq!(direction(120, 30, 50), "right");
    assert_eq!(direction(-120, 30, 50), "left");
    assert_eq!(direction(10, -90, 50), "up");
    assert_eq!(direction(10, 90, 50), "down");
}
