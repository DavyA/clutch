//! Persistent user config: ~/.config/clutch/config.json

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Native behaviour (not diverted).
    Default,
    /// Diverted and swallowed.
    Disabled,
    /// evdev key/button names, e.g. ["KEY_LEFTCTRL", "KEY_C"] or ["BTN_MIDDLE"].
    /// Held while the button is held.
    Keys { keys: Vec<String> },
    /// Run through `sh -c` on press.
    Command { command: String },
    /// Toggle ratchet / free-spin.
    ToggleSmartShift,
    /// Hold and move the mouse to scroll in any direction.
    Pan,
    /// Hold and move: a touchpad swipe with `fingers` fingers, so workspaces and the
    /// overview follow the mouse (GNOME: 3 fingers). `click` runs on a press without movement.
    Swipe {
        #[serde(default = "three")]
        fingers: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click: Option<Box<Action>>,
    },
    /// Precision mode: use this DPI while the button is held.
    Dpi { dpi: u16 },
    /// Hold and move: keys "up", "down", "left", "right", "click".
    Gesture { gestures: BTreeMap<String, Action> },
}

fn three() -> u8 {
    3
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DeviceConfig {
    pub dpi: Option<u16>,
    pub freespin: Option<bool>,
    /// SmartShift auto-disengage threshold 1..=255 (255 = always ratchet).
    pub smartshift: Option<u8>,
    pub hires_scroll: Option<bool>,
    pub scroll_invert: Option<bool>,
    pub thumbwheel_invert: Option<bool>,
    /// Thumb wheel actions, keys "left" / "right". Empty = native horizontal scroll.
    // ponytail: base config only; add per-app thumb wheel when someone asks.
    pub thumbwheel: BTreeMap<String, Action>,
    pub fn_swap: Option<bool>,
    /// "off" | "auto" | "manual"
    pub backlight: Option<String>,
    pub backlight_level: Option<u8>,
    /// control id -> action
    pub buttons: BTreeMap<u16, Action>,
    /// app id (wm class) -> button overrides
    pub profiles: BTreeMap<String, BTreeMap<u16, Action>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Keyed by device name, e.g. "MX Master 3S".
    pub devices: BTreeMap<String, DeviceConfig>,
    /// Pointer travel (raw counts) before a gesture counts as a swipe.
    pub gesture_threshold: i32,
    /// Hi-res scroll units (120 = one wheel notch) per raw count of movement while panning.
    pub pan_speed: f64,
    /// Touchpad units (≈1/1000 inch) per raw count of movement while swiping.
    pub swipe_speed: f64,
}

impl Default for Config {
    fn default() -> Self {
        Config { devices: BTreeMap::new(), gesture_threshold: 50, pan_speed: 2.0, swipe_speed: 0.6 }
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("clutch/config.json")
}

pub fn load() -> Config {
    let p = path();
    let Ok(s) = std::fs::read_to_string(&p) else { return Config::default() };
    match serde_json::from_str::<Config>(&s) {
        Ok(mut c) => {
            // Same bounds as set_options: a hand-edited file can't make the mouse unusable.
            let sane = |v: f64, default: f64| if v.is_finite() && v > 0.0 { v.min(20.0) } else { default };
            c.swipe_speed = sane(c.swipe_speed, Config::default().swipe_speed);
            c.pan_speed = sane(c.pan_speed, Config::default().pan_speed);
            c.gesture_threshold = c.gesture_threshold.clamp(5, 1000);
            c
        }
        Err(e) => {
            eprintln!("config: {} is invalid ({e}); moved to config.json.bad", p.display());
            let _ = std::fs::rename(&p, p.with_extension("json.bad"));
            Config::default()
        }
    }
}

/// Atomic write: tmp file + rename.
pub fn save(c: &Config) -> std::io::Result<()> {
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(c)?)?;
    f.sync_all()?; // else a power cut can leave an empty file after the rename
    std::fs::rename(tmp, p)
}

impl DeviceConfig {
    /// Base buttons overlaid with the active app's profile.
    pub fn buttons_for(&self, app: &str) -> BTreeMap<u16, Action> {
        let mut b = self.buttons.clone();
        if let Some(p) = self.profiles.get(app) {
            b.extend(p.iter().map(|(k, v)| (*k, v.clone())));
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_profiles() {
        let j = r#"{"devices":{"MX Master 3S":{"dpi":1600,
            "buttons":{"195":{"type":"gesture","gestures":{"up":{"type":"keys","keys":["KEY_LEFTMETA"]}}},"83":{"type":"keys","keys":["KEY_BACK"]}},
            "profiles":{"firefox":{"83":{"type":"default"}}}}}}"#;
        let c: Config = serde_json::from_str(j).unwrap();
        assert_eq!(c.gesture_threshold, 50);
        let d = &c.devices["MX Master 3S"];
        assert_eq!(d.buttons_for("firefox")[&83], Action::Default);
        assert!(matches!(d.buttons_for("other")[&83], Action::Keys { .. }));
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
