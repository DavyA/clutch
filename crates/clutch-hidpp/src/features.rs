//! Typed helpers for the HID++ 2.0 features Clutch uses.

use crate::{Device, Error, Result};

pub const FW_INFO: u16 = 0x0003;
pub const NAME: u16 = 0x0005;
pub const BATTERY: u16 = 0x1000;
pub const UNIFIED_BATTERY: u16 = 0x1004;
pub const CHANGE_HOST: u16 = 0x1814;
pub const BACKLIGHT2: u16 = 0x1982;
pub const REPROG_V4: u16 = 0x1B04;
pub const SMARTSHIFT: u16 = 0x2110;
pub const SMARTSHIFT_ENH: u16 = 0x2111;
pub const HIRES_WHEEL: u16 = 0x2121;
pub const THUMBWHEEL: u16 = 0x2150;
pub const DPI: u16 = 0x2201;
pub const FN_INVERSION: u16 = 0x40A0;
pub const FN_INVERSION_NEW: u16 = 0x40A2;
pub const FN_INVERSION_K375: u16 = 0x40A3;

fn be(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

pub fn name(d: &mut Device) -> Result<String> {
    let len = d.call(NAME, 0, &[])?[0] as usize;
    let mut s = Vec::new();
    while s.len() < len {
        let r = d.call(NAME, 1, &[s.len() as u8])?;
        let take = (len - s.len()).min(16);
        s.extend_from_slice(&r[..take]);
    }
    Ok(String::from_utf8_lossy(&s).trim_end_matches('\0').trim().to_string())
}

pub fn kind(d: &mut Device) -> Result<&'static str> {
    Ok(match d.call(NAME, 2, &[])?[0] {
        0 => "keyboard",
        1 => "remote",
        2 => "numpad",
        3 => "mouse",
        4 => "touchpad",
        5 => "trackball",
        6 => "presenter",
        7 => "receiver",
        _ => "unknown",
    })
}

/// (unit id, main firmware version)
pub fn firmware(d: &mut Device) -> Result<(String, String)> {
    let info = d.call(FW_INFO, 0, &[])?;
    let unit = info[1..5].iter().map(|b| format!("{b:02X}")).collect();
    let fw = (0..info[0].max(1))
        .filter_map(|e| d.call(FW_INFO, 1, &[e]).ok())
        .find(|r| r[0] == 0) // entity type 0 = main application
        .map(|r| {
            let prefix = String::from_utf8_lossy(&r[1..4]).trim_matches('\0').to_string();
            format!("{prefix} {:02X}.{:02X}.B{:04X}", r[4], r[5], be(&r[6..8]))
        })
        .unwrap_or_default();
    Ok((unit, fw))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// Parse a battery reply or event of `feature`.
pub fn parse_battery(feature: u16, r: &[u8; 16]) -> Option<Battery> {
    match feature {
        UNIFIED_BATTERY => {
            // [soc%, level flags, charging status, external power]
            let percent = if r[0] != 0 {
                r[0]
            } else {
                match r[1] {
                    f if f & 8 != 0 => 100,
                    f if f & 4 != 0 => 50,
                    f if f & 2 != 0 => 20,
                    _ => 5,
                }
            };
            Some(Battery { percent, charging: (1..=3).contains(&r[2]) })
        }
        BATTERY => Some(Battery { percent: r[0], charging: (1..=4).contains(&r[2]) }),
        _ => None,
    }
}

pub fn battery(d: &mut Device) -> Result<Battery> {
    let (f, func) = if d.has(UNIFIED_BATTERY)? { (UNIFIED_BATTERY, 1) } else { (BATTERY, 0) };
    let r = d.call(f, func, &[])?;
    parse_battery(f, &r).ok_or(Error::Unsupported)
}

/// Expand a getSensorDpiList reply (values, or `0xE000|step` between two values).
pub fn parse_dpi_list(r: &[u8]) -> Vec<u16> {
    let vals: Vec<u16> = r.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).take_while(|&v| v != 0).collect();
    let mut out: Vec<u16> = Vec::new();
    let mut i = 0;
    while i < vals.len() {
        let v = vals[i];
        if v >> 13 == 0b111 {
            let step = (v & 0x1FFF).max(1);
            let (Some(&last), Some(&end)) = (out.last(), vals.get(i + 1)) else { break };
            let Some(first) = last.checked_add(step) else { break };
            out.extend((first..=end).step_by(step as usize));
            i += 2;
        } else {
            out.push(v);
            i += 1;
        }
    }
    out
}

pub fn dpi_list(d: &mut Device) -> Result<Vec<u16>> {
    let r = d.call(DPI, 1, &[0])?;
    Ok(parse_dpi_list(&r[1..]))
}

pub fn dpi(d: &mut Device) -> Result<u16> {
    Ok(be(&d.call(DPI, 2, &[0])?[1..3]))
}

pub fn set_dpi(d: &mut Device, dpi: u16) -> Result<()> {
    let [hi, lo] = dpi.to_be_bytes();
    d.call(DPI, 3, &[0, hi, lo]).map(drop)
}

/// SmartShift: (freespin, auto-disengage threshold 1..=255; 255 = never).
pub fn smartshift(d: &mut Device) -> Result<(bool, u8)> {
    let r = if d.has(SMARTSHIFT_ENH)? { d.call(SMARTSHIFT_ENH, 1, &[])? } else { d.call(SMARTSHIFT, 0, &[])? };
    Ok((r[0] == 1, r[1]))
}

/// `None` leaves that field unchanged.
pub fn set_smartshift(d: &mut Device, freespin: Option<bool>, threshold: Option<u8>) -> Result<()> {
    let mode = freespin.map_or(0, |f| if f { 1 } else { 2 });
    let thr = threshold.unwrap_or(0);
    if d.has(SMARTSHIFT_ENH)? {
        d.call(SMARTSHIFT_ENH, 2, &[mode, thr, 0]).map(drop)
    } else {
        d.call(SMARTSHIFT, 1, &[mode, thr, 0]).map(drop)
    }
}

/// Hi-res wheel mode byte: bit1 = hi-res, bit2 = inverted, bit0 = diverted.
pub fn wheel_mode(d: &mut Device) -> Result<u8> {
    Ok(d.call(HIRES_WHEEL, 1, &[])?[0])
}

pub fn set_wheel_mode(d: &mut Device, mode: u8) -> Result<()> {
    d.call(HIRES_WHEEL, 2, &[mode]).map(drop)
}

/// Thumbwheel resolution: (native, diverted) units per full turn.
pub fn thumbwheel_resolution(d: &mut Device) -> Result<(u16, u16)> {
    let r = d.call(THUMBWHEEL, 0, &[])?;
    Ok((be(&r[0..2]), be(&r[2..4])))
}

/// Thumbwheel: (diverted, inverted).
pub fn thumbwheel(d: &mut Device) -> Result<(bool, bool)> {
    let r = d.call(THUMBWHEEL, 1, &[])?;
    Ok((r[0] != 0, r[1] != 0))
}

pub fn set_thumbwheel(d: &mut Device, divert: bool, invert: bool) -> Result<()> {
    d.call(THUMBWHEEL, 2, &[divert as u8, invert as u8]).map(drop)
}

/// Thumbwheel event: (rotation delta, rotation stopped).
pub fn parse_thumbwheel(r: &[u8; 16]) -> (i16, bool) {
    (i16::from_be_bytes([r[0], r[1]]), r[4] == 3)
}

/// Fn-key inversion (true = F1..F12 without Fn).
pub fn fn_swap(d: &mut Device) -> Result<bool> {
    if d.has(FN_INVERSION_K375)? {
        Ok(d.call(FN_INVERSION_K375, 0, &[0xFF])?[1] & 1 != 0)
    } else if d.has(FN_INVERSION_NEW)? {
        Ok(d.call(FN_INVERSION_NEW, 0, &[])?[0] & 1 != 0)
    } else {
        Ok(d.call(FN_INVERSION, 0, &[])?[0] & 1 != 0)
    }
}

pub fn set_fn_swap(d: &mut Device, on: bool) -> Result<()> {
    if d.has(FN_INVERSION_K375)? {
        d.call(FN_INVERSION_K375, 1, &[0xFF, on as u8]).map(drop)
    } else if d.has(FN_INVERSION_NEW)? {
        d.call(FN_INVERSION_NEW, 1, &[on as u8]).map(drop)
    } else {
        d.call(FN_INVERSION, 1, &[on as u8]).map(drop)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BacklightMode {
    Off,
    Auto,
    Manual,
}

/// Backlight2: (mode, level).
pub fn backlight(d: &mut Device) -> Result<(BacklightMode, u8)> {
    let r = d.call(BACKLIGHT2, 0, &[])?;
    let mode = match (r[0], (r[1] >> 3) & 3) {
        (0, _) => BacklightMode::Off,
        (_, 3) => BacklightMode::Manual,
        _ => BacklightMode::Auto,
    };
    Ok((mode, r[5]))
}

/// Number of manual backlight levels.
pub fn backlight_levels(d: &mut Device) -> Result<u8> {
    Ok(d.call(BACKLIGHT2, 2, &[])?[0])
}

pub fn set_backlight(d: &mut Device, mode: BacklightMode, level: u8) -> Result<()> {
    // Read-modify-write so the timing fields (bytes 6..12) are preserved.
    let r = d.call(BACKLIGHT2, 0, &[])?;
    let (enabled, m) = match mode {
        BacklightMode::Off => (0, (r[1] >> 3) & 3),
        BacklightMode::Auto => (1, 1),
        BacklightMode::Manual => (1, 3),
    };
    let level = if mode == BacklightMode::Manual { level } else { 0 };
    let mut p = vec![enabled, (r[1] & 0x07) | (m << 3), 0xFF, level];
    p.extend_from_slice(&r[6..12]);
    d.call(BACKLIGHT2, 1, &p).map(drop)
}

/// Easy-Switch: (host count, current host 0-based).
pub fn hosts(d: &mut Device) -> Result<(u8, u8)> {
    let r = d.call(CHANGE_HOST, 0, &[])?;
    Ok((r[0], r[1]))
}

/// The device leaves immediately, so a missing reply is success.
pub fn set_host(d: &mut Device, host: u8) -> Result<()> {
    match d.call(CHANGE_HOST, 1, &[host]) {
        Err(Error::Timeout) | Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub cid: u16,
    pub divertable: bool,
    pub raw_xy: bool,
}

/// Physical controls only: virtual ones (flag 0x80, e.g. 0xD7 "virtual gesture
/// button" on the MX Master 3S) exist for host software and can never be pressed.
pub fn controls(d: &mut Device) -> Result<Vec<Control>> {
    let n = d.call(REPROG_V4, 0, &[])?[0];
    let mut out = Vec::new();
    for i in 0..n {
        let r = d.call(REPROG_V4, 1, &[i])?;
        if r[4] & 0x80 == 0 {
            out.push(Control { cid: be(&r[0..2]), divertable: r[4] & 0x20 != 0, raw_xy: r[8] & 0x01 != 0 });
        }
    }
    Ok(out)
}

/// Divert a control to software (optionally with raw XY movement while held).
pub fn divert(d: &mut Device, c: &Control, on: bool, raw_xy: bool) -> Result<()> {
    let mut flags = 0x02 | on as u8; // dvalid | divert
    if c.raw_xy {
        flags |= 0x20 | if on && raw_xy { 0x10 } else { 0 }; // rvalid | rawXY
    }
    let [hi, lo] = c.cid.to_be_bytes();
    d.call(REPROG_V4, 3, &[hi, lo, flags, 0, 0]).map(drop)
}

/// divertedButtonsEvent: currently held diverted controls.
pub fn parse_buttons(r: &[u8; 16]) -> Vec<u16> {
    r[..8].as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).filter(|&c| c != 0).collect()
}

/// divertedRawMouseXYEvent: (dx, dy).
pub fn parse_raw_xy(r: &[u8; 16]) -> (i16, i16) {
    (i16::from_be_bytes([r[0], r[1]]), i16::from_be_bytes([r[2], r[3]]))
}

pub fn control_name(cid: u16) -> String {
    match cid {
        0x50 => "Left click",
        0x51 => "Right click",
        0x52 => "Middle click",
        0x53 => "Back",
        0x56 => "Forward",
        0x5B => "Scroll left",
        0x5D => "Scroll right",
        0xC3 => "Gesture button",
        0xC4 => "Top button",
        0xFD => "DPI switch",
        0x01A0 => "Thumb button",
        0x0A => "Calculator",
        0xC7 => "Brightness down",
        0xC8 => "Brightness up",
        0xE2 => "Backlight down",
        0xE3 => "Backlight up",
        0xE4 => "Previous track",
        0xE5 => "Play / pause",
        0xE6 => "Next track",
        0xE7 => "Mute",
        0xE8 => "Volume down",
        0xE9 => "Volume up",
        // MX Keys S top row, identified by pressing them.
        0x0103 => "Dictation",
        0x0108 => "Emoji",
        0x011C => "Mute microphone",
        0x010A => "Screenshot",
        0xEA => "Menu",
        0x6F => "Lock",
        _ => return format!("Control 0x{cid:04X}"),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_list_with_step() {
        // 200, step 50, 400, 1000
        let r = [0x00, 0xC8, 0xE0, 0x32, 0x01, 0x90, 0x03, 0xE8, 0, 0];
        assert_eq!(parse_dpi_list(&r), vec![200, 250, 300, 350, 400, 1000]);
        assert_eq!(parse_dpi_list(&[0xE0, 0x32, 0x01]), Vec::<u16>::new());
    }

    #[test]
    fn buttons_and_battery() {
        let mut r = [0u8; 16];
        r[..4].copy_from_slice(&[0x00, 0xC3, 0x00, 0x53]);
        assert_eq!(parse_buttons(&r), vec![0xC3, 0x53]);
        let b = parse_battery(UNIFIED_BATTERY, &[0, 8, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(b, Battery { percent: 100, charging: true });
    }
}
