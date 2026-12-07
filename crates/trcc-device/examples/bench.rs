//! Time encode and send for each LCD (`cargo run --release -p trcc-device --example bench`).
//! Sends 60 changing frames as fast as the link takes them.

use std::time::{Duration, Instant};

use trcc_device::{discover, panel::Encoding, Family, LcdDevice, Payload};

fn main() {
    let ctx = rusb::Context::new().expect("libusb");
    let mut api = hidapi::HidApi::new().expect("hidapi");
    for f in discover(&ctx, &mut api, false) {
        if matches!(f.family(), Family::HidLed | Family::HidSecondary) {
            continue;
        }
        let Ok(mut dev) = LcdDevice::open(&f, &api) else { continue };
        let (w, h) = (dev.panel.width, dev.panel.height);
        println!("{} {w}x{h} {:?}", dev.info.serial, dev.panel.encoding());
        let mut jpeg = trcc_device::panel::JpegBudget::default();
        let (mut enc, mut send, mut bytes) = (Duration::ZERO, Duration::ZERO, 0usize);
        const N: u32 = 60;
        for n in 0..N {
            let rgba: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    [(x + n * 4) as u8, (y * 2) as u8, ((x ^ y) + n * 8) as u8, 255]
                })
                .collect();
            let t = Instant::now();
            let payload = match dev.panel.encoding() {
                Encoding::Jpeg => jpeg.encode(&rgba, w, h).unwrap_or_default(),
                Encoding::Rgb565 { .. } => dev.panel.rgb565(&rgba),
            };
            enc += t.elapsed();
            bytes += payload.len();
            let t = Instant::now();
            let r = match dev.panel.encoding() {
                Encoding::Jpeg => dev.send(Payload::Jpeg(&payload)),
                Encoding::Rgb565 { .. } => dev.send(Payload::Rgb565(&payload)),
            };
            send += t.elapsed();
            if let Err(e) = r {
                println!("send failed at {n}: {e}");
                break;
            }
        }
        println!(
            "  encode {:.2} ms/frame, send {:.2} ms/frame ({:.1} fps max), {} B/frame",
            enc.as_secs_f64() * 1000. / N as f64,
            send.as_secs_f64() * 1000. / N as f64,
            N as f64 / send.as_secs_f64(),
            bytes / N as usize
        );
    }
}
