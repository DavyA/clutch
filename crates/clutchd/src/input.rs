//! Virtual keyboard + mouse via uinput for remapped buttons.

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode};
use std::str::FromStr;

pub struct Input(VirtualDevice);

impl Input {
    pub fn new() -> std::io::Result<Input> {
        let mut keys = AttributeSet::<KeyCode>::new();
        // Keyboard keys and mouse buttons only: registering joystick/touch/tablet
        // codes makes libinput misclassify the device.
        for c in (1..0x100).chain(0x110..0x118).chain(0x160..0x2c0) {
            keys.insert(KeyCode::new(c));
        }
        let mut rel = AttributeSet::<RelativeAxisCode>::new();
        for a in [
            RelativeAxisCode::REL_X,
            RelativeAxisCode::REL_Y,
            RelativeAxisCode::REL_WHEEL,
            RelativeAxisCode::REL_HWHEEL,
            RelativeAxisCode::REL_WHEEL_HI_RES,
            RelativeAxisCode::REL_HWHEEL_HI_RES,
        ] {
            rel.insert(a);
        }
        let dev = VirtualDevice::builder()?
            .name("Clutch virtual input")
            .with_keys(&keys)?
            .with_relative_axes(&rel)?
            .build()?;
        Ok(Input(dev))
    }

    fn emit(&mut self, keys: &[KeyCode], value: i32) {
        let ev: Vec<_> = keys.iter().map(|k| InputEvent::new(EventType::KEY.0, k.0, value)).collect();
        if let Err(e) = self.0.emit(&ev) {
            eprintln!("uinput: {e}");
        }
    }

    pub fn press(&mut self, keys: &[KeyCode]) {
        self.emit(keys, 1);
    }

    pub fn release(&mut self, keys: &[KeyCode]) {
        let rev: Vec<_> = keys.iter().rev().copied().collect();
        self.emit(&rev, 0);
    }

    /// Smooth scroll: hi-res units (120 per notch) plus whole notches for
    /// clients that only read the legacy axes.
    pub fn scroll(&mut self, v_hi: i32, h_hi: i32, v: i32, h: i32) {
        let rel = |code: RelativeAxisCode, value| InputEvent::new(EventType::RELATIVE.0, code.0, value);
        let ev: Vec<_> = [
            (RelativeAxisCode::REL_WHEEL_HI_RES, v_hi),
            (RelativeAxisCode::REL_HWHEEL_HI_RES, h_hi),
            (RelativeAxisCode::REL_WHEEL, v),
            (RelativeAxisCode::REL_HWHEEL, h),
        ]
        .into_iter()
        .filter(|&(_, x)| x != 0)
        .map(|(c, x)| rel(c, x))
        .collect();
        if !ev.is_empty() {
            if let Err(e) = self.0.emit(&ev) {
                eprintln!("uinput: {e}");
            }
        }
    }

    pub fn tap(&mut self, keys: &[KeyCode]) {
        self.press(keys);
        self.release(keys);
    }
}

/// Unknown names are dropped (and logged).
pub fn parse_keys(names: &[String]) -> Vec<KeyCode> {
    names.iter().filter_map(|n| KeyCode::from_str(n).map_err(|_| eprintln!("unknown key {n}")).ok()).collect()
}

#[test]
fn parses_names() {
    let k = parse_keys(&["KEY_LEFTCTRL".into(), "BTN_MIDDLE".into(), "nope".into()]);
    assert_eq!(k, vec![KeyCode::KEY_LEFTCTRL, KeyCode::BTN_MIDDLE]);
}

/// Run with `cargo test -p clutchd -- --ignored super_tap` inside a GNOME session.
#[test]
#[ignore = "drives the real desktop: toggles the GNOME overview"]
fn super_tap_toggles_overview() {
    use std::{process::Command, thread::sleep, time::Duration};
    let overview = || {
        Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.gnome.Shell", "--object-path", "/org/gnome/Shell"])
            .args(["--method", "org.freedesktop.DBus.Properties.Get", "org.gnome.Shell", "OverviewActive"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("true"))
            .unwrap_or(false)
    };
    let mut i = Input::new().unwrap();
    sleep(Duration::from_millis(3000));
    let mut seen = Vec::new();
    for _ in 0..4 {
        i.tap(&[KeyCode::KEY_LEFTMETA]);
        sleep(Duration::from_millis(900));
        seen.push(overview());
    }
    eprintln!("overview after each tap: {seen:?}");
    assert_eq!(seen, [true, false, true, false]);
}
