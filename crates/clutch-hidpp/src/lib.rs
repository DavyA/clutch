//! Minimal HID++ 1.0 / 2.0 over Linux hidraw. No dependencies.
//!
//! One `Hidraw` per hidraw node. A reader thread matches replies to pending
//! requests and hands everything else (notifications) to a callback.

use std::collections::HashMap;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

pub mod features;

pub const SHORT: u8 = 0x10;
pub const LONG: u8 = 0x11;
/// Device index for devices connected directly (USB cable / Bluetooth).
pub const DIRECT: u8 = 0xFF;
/// Our software id; the kernel's HID++ driver uses 0x01, notifications use 0.
const SWID: u8 = 0x0A;
const TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Msg {
    pub report: u8,
    pub dev: u8,
    /// HID++ 1.0 sub id, or HID++ 2.0 feature index.
    pub sub: u8,
    /// HID++ 1.0 register address, or HID++ 2.0 `function << 4 | swid`.
    pub addr: u8,
    /// Payload, zero padded to 16 bytes so fixed indexing is always safe.
    pub data: [u8; 16],
}

impl Msg {
    pub fn parse(b: &[u8]) -> Option<Msg> {
        let len = match *b.first()? {
            SHORT => 7,
            LONG => 20,
            _ => return None, // DJ reports etc.
        };
        if b.len() < len {
            return None;
        }
        let mut data = [0; 16];
        data[..len - 4].copy_from_slice(&b[4..len]);
        Some(Msg { report: b[0], dev: b[1], sub: b[2], addr: b[3], data })
    }

    fn encode(&self) -> Vec<u8> {
        let len = if self.report == SHORT { 7 } else { 20 };
        let mut v = vec![self.report, self.dev, self.sub, self.addr];
        v.extend_from_slice(&self.data[..len - 4]);
        v
    }

    /// HID++ 2.0 function / event number.
    pub fn function(&self) -> u8 {
        self.addr >> 4
    }

    /// Is this a reply (or error) to the request `req`?
    fn answers(&self, req: &Msg) -> Option<Result<Msg>> {
        if self.dev != req.dev {
            return None;
        }
        if self.sub == req.sub && self.addr == req.addr {
            return Some(Ok(*self));
        }
        if (self.sub == 0x8F || self.sub == 0xFF) && self.addr == req.sub && self.data[0] == req.addr {
            let code = self.data[1];
            return Some(Err(if self.sub == 0x8F { Error::Hidpp10(code) } else { Error::Hidpp20(code) }));
        }
        None
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Timeout,
    /// HID++ 1.0 error code (from the receiver, often "device offline").
    Hidpp10(u8),
    /// HID++ 2.0 error code (from the device).
    Hidpp20(u8),
    /// The device lacks the feature.
    Unsupported,
}

impl Error {
    /// The device is not answering at all (asleep, gone, out of range).
    pub fn is_gone(&self) -> bool {
        matches!(self, Error::Io(_) | Error::Timeout | Error::Hidpp10(_))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Timeout => write!(f, "timeout"),
            Error::Hidpp10(c) => write!(f, "HID++ 1.0 error 0x{c:02x}"),
            Error::Hidpp20(c) => write!(f, "HID++ 2.0 error 0x{c:02x}"),
            Error::Unsupported => write!(f, "unsupported"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub enum Event {
    Notification(Msg),
    /// The node went away (unplugged / BLE disconnect). No more events follow.
    Closed,
}

/// (ticket, request, reply channel). The ticket tells identical requests from two threads apart.
type Pending = (u64, Msg, mpsc::SyncSender<Result<Msg>>);
static TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub struct Hidraw {
    writer: Mutex<File>,
    pending: Mutex<Vec<Pending>>,
    short_ok: bool,
}

impl Hidraw {
    /// Open `/dev/hidrawN`. `short_ok`: the descriptor declares short (0x10) reports.
    /// `on_event` runs on the reader thread and must not block on requests.
    pub fn open(
        path: &Path,
        short_ok: bool,
        mut on_event: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Arc<Hidraw>> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut reader = file.try_clone()?;
        let hid = Arc::new(Hidraw { writer: Mutex::new(file), pending: Mutex::new(Vec::new()), short_ok });
        let h = hid.clone();
        std::thread::Builder::new().name(format!("hid-{}", path.display())).spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                let Some(m) = Msg::parse(&buf[..n]) else { continue };
                let mut pending = h.pending.lock().unwrap();
                if let Some(i) = pending.iter().position(|(_, req, _)| m.answers(req).is_some()) {
                    let (_, req, tx) = pending.remove(i); // oldest first
                    let _ = tx.try_send(m.answers(&req).unwrap());
                } else {
                    drop(pending);
                    on_event(Event::Notification(m));
                }
            }
            for (_, _, tx) in h.pending.lock().unwrap().drain(..) {
                let _ = tx.try_send(Err(Error::Io(io::ErrorKind::NotConnected.into())));
            }
            on_event(Event::Closed);
        })?;
        Ok(hid)
    }

    /// Send one request and wait for its reply. Retries once on timeout.
    pub fn request(&self, dev: u8, sub: u8, addr: u8, params: &[u8]) -> Result<[u8; 16]> {
        // 0x82/0x83 are HID++ 1.0 long-register writes/reads: always long reports.
        let report = if params.len() <= 3 && self.short_ok && sub & 0xFE != 0x82 { SHORT } else { LONG };
        let mut data = [0; 16];
        let n = params.len().min(16);
        data[..n].copy_from_slice(&params[..n]);
        let req = Msg { report, dev, sub, addr, data };
        match self.once(req) {
            Err(Error::Timeout) => self.once(req),
            r => r,
        }
        .map(|m| m.data)
    }

    fn once(&self, req: Msg) -> Result<Msg> {
        let (tx, rx) = mpsc::sync_channel(1);
        let ticket = TICKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.pending.lock().unwrap().push((ticket, req, tx));
        let unpend = || self.pending.lock().unwrap().retain(|(t, _, _)| *t != ticket);
        if let Err(e) = self.writer.lock().unwrap().write_all(&req.encode()) {
            unpend();
            return Err(Error::Io(e));
        }
        match rx.recv_timeout(TIMEOUT) {
            Ok(r) => r,
            Err(_) => {
                unpend();
                Err(Error::Timeout)
            }
        }
    }

    pub fn read_register(&self, dev: u8, reg: u8, params: &[u8]) -> Result<[u8; 16]> {
        self.request(dev, 0x81, reg, params)
    }

    pub fn write_register(&self, dev: u8, reg: u8, params: &[u8]) -> Result<[u8; 16]> {
        self.request(dev, 0x80, reg, params)
    }
}

/// A HID++ 2.0 device behind a hidraw node (receiver slot or direct).
pub struct Device {
    pub hid: Arc<Hidraw>,
    pub idx: u8,
    /// feature id -> index (None = unsupported). Cleared on reconnect.
    features: HashMap<u16, Option<u8>>,
}

impl Device {
    pub fn new(hid: Arc<Hidraw>, idx: u8) -> Self {
        Device { hid, idx, features: HashMap::new() }
    }

    pub fn forget_features(&mut self) {
        self.features.clear();
    }

    /// Protocol version (major, minor). Errors if offline.
    pub fn ping(&self) -> Result<(u8, u8)> {
        match self.hid.request(self.idx, 0, 0x10 | SWID, &[0, 0, 0x5A]) {
            Ok(r) => Ok((r[0], r[1])),
            Err(Error::Hidpp10(0x01)) => Ok((1, 0)), // invalid sub id => HID++ 1.0 device
            Err(e) => Err(e),
        }
    }

    pub fn index_of(&mut self, id: u16) -> Result<Option<u8>> {
        if let Some(&i) = self.features.get(&id) {
            return Ok(i);
        }
        let [hi, lo] = id.to_be_bytes();
        let r = self.hid.request(self.idx, 0, SWID, &[hi, lo])?;
        let i = (r[0] != 0 || id == 0).then_some(r[0]);
        self.features.insert(id, i);
        Ok(i)
    }

    pub fn has(&mut self, id: u16) -> Result<bool> {
        Ok(self.index_of(id)?.is_some())
    }

    /// Feature id for a notification's feature index, if we looked it up before.
    pub fn feature_at(&self, index: u8) -> Option<u16> {
        self.features.iter().find(|(_, &i)| i == Some(index)).map(|(&id, _)| id)
    }

    pub fn call(&mut self, id: u16, func: u8, params: &[u8]) -> Result<[u8; 16]> {
        let index = self.index_of(id)?.ok_or(Error::Unsupported)?;
        self.hid.request(self.idx, index, func << 4 | SWID, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_matching() {
        let req = Msg { report: SHORT, dev: 2, sub: 5, addr: 0x1A, data: [0; 16] };
        let ok = Msg::parse(&[0x11, 2, 5, 0x1A, 7, 8, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(ok.answers(&req).unwrap().unwrap().data[0], 7);
        let err = Msg::parse(&[0x11, 2, 0xFF, 5, 0x1A, 0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert!(matches!(err.answers(&req), Some(Err(Error::Hidpp20(5)))));
        let err10 = Msg::parse(&[0x10, 2, 0x8F, 5, 0x1A, 0x09, 0]).unwrap();
        assert!(matches!(err10.answers(&req), Some(Err(Error::Hidpp10(9)))));
        let notif = Msg::parse(&[0x11, 2, 5, 0x00, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert!(notif.answers(&req).is_none());
        let other_dev = Msg { dev: 3, ..ok };
        assert!(other_dev.answers(&req).is_none());
        assert_eq!(req.encode().len(), 7);
        assert!(Msg::parse(&[0x20, 1, 2]).is_none());
    }
}
