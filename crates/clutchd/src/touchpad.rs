//! Virtual multitouch touchpad. Mouse movement becomes a 3/4-finger swipe, so the
//! compositor (GNOME, KDE…) runs its native progressive workspace/overview swipe:
//! content follows the mouse and settles on release, like on a Mac trackpad.

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode, PropType,
    UinputAbsSetup,
};

/// 40 units/mm ≈ 1000 dpi, matching libinput's normalised gesture units.
const RES: i32 = 40;
const W: i32 = 120 * RES;
const H: i32 = 80 * RES;
/// Finger spacing (15 mm): close enough to read as one hand.
const GAP: i32 = 15 * RES;
const MAX_FINGERS: i32 = 4;

pub struct Touchpad {
    dev: VirtualDevice,
    /// Centre of the finger group while touching.
    pos: Option<(i32, i32)>,
    fingers: i32,
    tracking: i32,
}

fn ev(t: EventType, code: u16, value: i32) -> InputEvent {
    InputEvent::new(t.0, code, value)
}

fn tool(fingers: i32) -> KeyCode {
    if fingers >= 4 {
        KeyCode::BTN_TOOL_QUADTAP
    } else {
        KeyCode::BTN_TOOL_TRIPLETAP
    }
}

impl Touchpad {
    pub fn new() -> std::io::Result<Touchpad> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for k in [
            KeyCode::BTN_LEFT,
            KeyCode::BTN_TOUCH,
            KeyCode::BTN_TOOL_FINGER,
            KeyCode::BTN_TOOL_DOUBLETAP,
            KeyCode::BTN_TOOL_TRIPLETAP,
            KeyCode::BTN_TOOL_QUADTAP,
        ] {
            keys.insert(k);
        }
        let mut props = AttributeSet::<PropType>::new();
        props.insert(PropType::POINTER);
        props.insert(PropType::BUTTONPAD);
        let axis = |code, max, res| UinputAbsSetup::new(code, AbsInfo::new(0, 0, max, 0, 0, res));
        let dev = VirtualDevice::builder()?
            .name("Clutch virtual touchpad")
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x046D, 0xC1C0, 1))
            .with_keys(&keys)?
            .with_properties(&props)?
            .with_absolute_axis(&axis(Abs::ABS_X, W, RES))?
            .with_absolute_axis(&axis(Abs::ABS_Y, H, RES))?
            .with_absolute_axis(&axis(Abs::ABS_MT_SLOT, MAX_FINGERS - 1, 0))?
            .with_absolute_axis(&axis(Abs::ABS_MT_TRACKING_ID, 65535, 0))?
            .with_absolute_axis(&axis(Abs::ABS_MT_POSITION_X, W, RES))?
            .with_absolute_axis(&axis(Abs::ABS_MT_POSITION_Y, H, RES))?
            .build()?;
        Ok(Touchpad { dev, pos: None, fingers: 3, tracking: 0 })
    }

    /// Finger positions for a group centred on (x, y).
    fn frame(&self, (x, y): (i32, i32)) -> Vec<InputEvent> {
        let mut out = Vec::new();
        for i in 0..self.fingers {
            let fx = x + (2 * i - (self.fingers - 1)) * GAP / 2;
            out.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_SLOT.0, i));
            out.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_POSITION_X.0, fx));
            out.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_POSITION_Y.0, y));
        }
        out.push(ev(EventType::ABSOLUTE, Abs::ABS_X.0, x));
        out.push(ev(EventType::ABSOLUTE, Abs::ABS_Y.0, y));
        out
    }

    fn emit(&mut self, events: &[InputEvent]) {
        if let Err(e) = self.dev.emit(events) {
            eprintln!("touchpad: {e}");
        }
    }

    /// Put `fingers` (3 or 4) down in the middle of the pad.
    pub fn begin(&mut self, fingers: u8) {
        if self.pos.is_some() {
            self.end();
        }
        self.fingers = (fingers as i32).clamp(3, MAX_FINGERS);
        let centre = (W / 2, H / 2);
        let mut e = Vec::new();
        for i in 0..self.fingers {
            self.tracking = (self.tracking + 1) & 0xFFFF;
            e.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_SLOT.0, i));
            e.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_TRACKING_ID.0, self.tracking));
        }
        e.extend(self.frame(centre));
        e.push(ev(EventType::KEY, KeyCode::BTN_TOUCH.0, 1));
        e.push(ev(EventType::KEY, tool(self.fingers).0, 1));
        self.emit(&e);
        self.pos = Some(centre);
    }

    /// Slide the fingers. Clamped to the pad, like a real finger hitting the edge.
    pub fn moved(&mut self, dx: i32, dy: i32) {
        let Some((x, y)) = self.pos else { return };
        let margin = (self.fingers - 1) * GAP / 2 + RES;
        let p = ((x + dx).clamp(margin, W - margin), (y + dy).clamp(RES, H - RES));
        if p != (x, y) {
            let e = self.frame(p);
            self.emit(&e);
            self.pos = Some(p);
        }
    }

    /// Lift all fingers; the compositor finishes or cancels the swipe.
    pub fn end(&mut self) {
        if self.pos.take().is_none() {
            return;
        }
        let mut e = Vec::new();
        for i in 0..self.fingers {
            e.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_SLOT.0, i));
            e.push(ev(EventType::ABSOLUTE, Abs::ABS_MT_TRACKING_ID.0, -1));
        }
        e.push(ev(EventType::KEY, KeyCode::BTN_TOUCH.0, 0));
        e.push(ev(EventType::KEY, tool(self.fingers).0, 0));
        self.emit(&e);
    }
}

/// Run with `cargo test -p clutchd -- --ignored swipe` inside a GNOME session.
#[test]
#[ignore = "drives the real desktop: opens and closes the GNOME overview"]
fn swipe_opens_overview() {
    use std::{process::Command, thread::sleep, time::Duration};
    let overview = || {
        Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.gnome.Shell", "--object-path", "/org/gnome/Shell"])
            .args(["--method", "org.freedesktop.DBus.Properties.Get", "org.gnome.Shell", "OverviewActive"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("true"))
            .unwrap_or(false)
    };
    let steps: i32 = std::env::var("STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let dy: i32 = std::env::var("DY").ok().and_then(|v| v.parse().ok()).unwrap_or(15);
    let swipe = |t: &mut Touchpad, dy: i32| {
        t.begin(3);
        for _ in 0..steps {
            t.moved(0, dy);
            sleep(Duration::from_millis(8));
        }
        let mid = overview();
        t.end();
        sleep(Duration::from_millis(1200));
        eprintln!("swipe dy={dy}: overview during={mid} after={}", overview());
    };
    let mut t = Touchpad::new().unwrap();
    let wait = std::env::var("WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(3000);
    sleep(Duration::from_millis(wait)); // compositor picks up the new device
    assert!(!overview(), "overview already open");
    swipe(&mut t, -dy);
    let opened = overview();
    swipe(&mut t, dy);
    assert!(opened, "3-finger swipe up did not open the overview");
    assert!(!overview(), "3-finger swipe down did not close the overview");
}
