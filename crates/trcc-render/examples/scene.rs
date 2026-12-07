//! Render a sample scene to PNG: `cargo run -p trcc-render --example scene -- out.png [degrees]`.

use trcc_device::panel::{Border, Rotation};
use trcc_render::{rotate, Renderer, Scene, TextItem};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "scene.png".into());
    let degrees = args.next().and_then(|a| a.parse().ok()).unwrap_or(0);
    let t = |x, y, size, text: &str| TextItem::new(x, y, size, 0xFFFFFF, text);
    let scene = Scene {
        width: 480,
        height: 480,
        bg: (0x0B2A3F, 0x2F7F7A),
        bg_image: None,
        bg_video: None,
        mask: None,
        mask_at: None,
        cast: None,
        bg_frame: None,
        texts: vec![
            t(50., 432., 17., "CPU"),
            t(120., 432., 17., "42°C"),
            t(240., 432., 17., "4447MHz"),
            t(400., 432., 17., "22:08"),
        ],
        brightness: 100,
    };
    let img = rotate(
        Renderer::new().render(&scene),
        Rotation {
            degrees,
            border: Border::None,
            flip_x: false,
        },
    );
    img.save(&out).expect("save");
    println!("{out}: {}x{}", img.width(), img.height());
}
