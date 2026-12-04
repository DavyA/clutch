//! Raw protocol probe: cargo run -p clutch-hidpp --example probe -- /dev/hidraw2 <device index>
use clutch_hidpp::{features as f, Device, Hidraw};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let hid = Hidraw::open(a[1].as_ref(), true, |_| {}).expect("open");
    let mut d = Device::new(hid, a[2].parse().expect("index"));
    println!("ping {:?}", d.ping());
    println!("name {:?}", f::name(&mut d));
    for (id, func) in [(f::UNIFIED_BATTERY, 1), (f::BATTERY, 0)] {
        println!("{id:04x}: {:?}", d.call(id, func, &[]).map(|r| r[..4].to_vec()));
    }
    println!("thumbwheel res {:?} (diverted, inverted) {:?}", f::thumbwheel_resolution(&mut d), f::thumbwheel(&mut d));
    println!("hires caps: {:02x?}", d.call(f::HIRES_WHEEL, 0, &[]).map(|r| r[..4].to_vec()));
}
