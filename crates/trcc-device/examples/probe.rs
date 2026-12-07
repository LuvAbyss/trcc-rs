//! List supported devices and try the handshake on each (`cargo run -p trcc-device --example probe`).
//! Pass `--frame` to also send one black frame to each LCD that answers.

use trcc_device::{discover, hid, panel::Encoding, Family, Found, LcdDevice, Payload};

fn main() {
    let send = std::env::args().any(|a| a == "--frame");
    let ctx = rusb::Context::new().expect("libusb");
    let mut api = hidapi::HidApi::new().expect("hidapi");
    for d in api.device_list() {
        if Family::hid(d.vendor_id(), d.product_id()).is_some() {
            println!(
                "hid {:04x}:{:04x} if={} usage={:04x}/{:04x} {}",
                d.vendor_id(),
                d.product_id(),
                d.interface_number(),
                d.usage_page(),
                d.usage(),
                d.path().to_string_lossy()
            );
        }
    }
    for f in discover(&ctx, &mut api, false) {
        print!("{:?} {} -> ", f.family(), f.key());
        match f.family() {
            Family::HidLed | Family::HidSecondary => {
                let Found::Hid(p, fam) = &f else { continue };
                match hid::Hid::open(&api, p, *fam) {
                    Ok(h) => println!("ok {:?}", h.info),
                    Err(e) => println!("open failed: {e}"),
                }
            }
            _ => match LcdDevice::open(&f, &api) {
                Ok(mut dev) => {
                    println!("ok {:?}\n    panel {:?}", dev.info, dev.panel);
                    if send {
                        let (w, h) = (dev.panel.width, dev.panel.height);
                        let rgba = vec![0u8; (w * h * 4) as usize];
                        let r = match dev.panel.encoding() {
                            Encoding::Jpeg => {
                                let j = trcc_device::panel::JpegBudget::default()
                                    .encode(&rgba, w, h)
                                    .unwrap();
                                dev.send(Payload::Jpeg(&j))
                            }
                            Encoding::Rgb565 { .. } => {
                                let px = dev.panel.rgb565(&rgba);
                                dev.send(Payload::Rgb565(&px))
                            }
                        };
                        println!("    frame: {r:?}");
                    }
                }
                Err(e) => println!("open failed: {e}"),
            },
        }
    }
}
