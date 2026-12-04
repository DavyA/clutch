//! Print the control id of each reprogrammable key/button as it is pressed.
//! cargo run -p clutch-hidpp --example identify -- /dev/hidraw2 <device index> [seconds]
//! Keys are diverted while this runs (their normal function is paused).
use clutch_hidpp::{features as f, Device, Event, Hidraw};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let idx: u8 = a[2].parse().expect("index");
    let secs: u64 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(120);
    let (tx, rx) = std::sync::mpsc::channel();
    let hid = Hidraw::open(a[1].as_ref(), true, move |ev| {
        if let Event::Notification(m) = ev {
            let _ = tx.send(m);
        }
    })
    .expect("open");
    let mut d = Device::new(hid, idx);
    let controls: Vec<_> = f::controls(&mut d).expect("controls").into_iter().filter(|c| c.divertable).collect();
    let reprog = d.index_of(f::REPROG_V4).unwrap().unwrap();
    let divert_all = |d: &mut Device, on: bool| {
        for c in &controls {
            let _ = f::divert(d, c, on, false);
        }
    };
    divert_all(&mut d, true);
    println!("{} — press keys now ({secs}s)", f::name(&mut d).unwrap_or_default());
    let end = Instant::now() + Duration::from_secs(secs);
    let mut held: Vec<u16> = Vec::new();
    let mut redivert = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if Instant::now() > redivert {
            divert_all(&mut d, true); // in case the device slept and reset
            redivert = Instant::now() + Duration::from_secs(20);
        }
        let Ok(m) = rx.recv_timeout(Duration::from_millis(500)) else { continue };
        if m.dev != idx || m.sub != reprog || m.function() != 0 || m.addr & 0x0F != 0 {
            continue;
        }
        let now = f::parse_buttons(&m.data);
        for c in now.iter().filter(|c| !held.contains(c)) {
            println!("pressed 0x{c:04X}  {}", f::control_name(*c));
        }
        held = now;
    }
    divert_all(&mut d, false);
    println!("done, keys restored");
}
