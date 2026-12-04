//! List reprogrammable controls with raw flags: cargo run -p clutch-hidpp --example controls -- /dev/hidraw2 2
use clutch_hidpp::{features as f, Device, Hidraw};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let hid = Hidraw::open(a[1].as_ref(), true, |_| {}).expect("open");
    let mut d = Device::new(hid, a[2].parse().expect("index"));
    let n = d.call(f::REPROG_V4, 0, &[]).expect("count")[0];
    for i in 0..n {
        let r = d.call(f::REPROG_V4, 1, &[i]).expect("info");
        let cid = u16::from_be_bytes([r[0], r[1]]);
        let rep = d.call(f::REPROG_V4, 2, &[r[0], r[1]]).map(|x| x[2]).unwrap_or(0xFF);
        print!("reporting 0x{rep:02X} ");
        println!(
            "0x{cid:04X} tid 0x{:02X}{:02X} flags 0x{:02X} pos {} group {} gmask 0x{:02X} flags2 0x{:02X}  {}",
            r[2],
            r[3],
            r[4],
            r[5],
            r[6],
            r[7],
            r[8],
            f::control_name(cid)
        );
    }
}
