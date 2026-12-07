use super::*;

/// Wire LED counts from `SendHidVal` (spec Appendix A; styles 1 and 12 from the trailing loops).
#[test]
fn wire_lengths() {
    let want: [(u8, &[usize]); 12] = [
        (1, &[30]),
        (2, &[84]),
        (3, &[64]),
        (4, &[31]),
        (5, &[92, 170]),
        (6, &[141]),
        (7, &[146]),
        (8, &[66]),
        (9, &[63]),
        (10, &[38]),
        (11, &[146]),
        (12, &[62]),
    ];
    for (s, lens) in want {
        let d = StyleDef::get(s);
        assert_eq!(d.style, s);
        assert_eq!(
            d.wire.iter().map(|w| w.len()).collect::<Vec<_>>(),
            lens,
            "style {s}"
        );
        for (sub, _) in lens.iter().enumerate() {
            let mut e = Engine::new(s, sub as u8);
            let ch = [Light::default(); 4];
            assert_eq!(e.tick(&Light::default(), &ch, 40, 40).len(), lens[sub]);
        }
    }
}

#[test]
fn channels_cover_every_led_once() {
    for s in [2, 7] {
        let d = StyleDef::get(s);
        let mut leds: Vec<u16> = d
            .channels
            .iter()
            .flat_map(|c| c.iter().map(|p| p.0))
            .collect();
        leds.sort();
        assert_eq!(
            leds,
            (0..d.on.len() as u16).collect::<Vec<_>>(),
            "style {s}"
        );
    }
}

#[test]
fn digits_style1() {
    let mut e = Engine::new(1, 0);
    let ids = e.def.ids;
    gen::numeral(&ids, &mut e.on, 36);
    let seg = |e: &Engine, d: [usize; 7]| d.map(|i| e.on[i]);
    let d1 = [
        ids.LEDA1, ids.LEDB1, ids.LEDC1, ids.LEDD1, ids.LEDE1, ids.LEDF1, ids.LEDG1,
    ];
    let d2 = [
        ids.LEDA2, ids.LEDB2, ids.LEDC2, ids.LEDD2, ids.LEDE2, ids.LEDF2, ids.LEDG2,
    ];
    let d3 = [
        ids.LEDA3, ids.LEDB3, ids.LEDC3, ids.LEDD3, ids.LEDE3, ids.LEDF3, ids.LEDG3,
    ];
    assert_eq!(seg(&e, d1), [false; 7]); // leading zero blank
    assert_eq!(seg(&e, d2), [true, true, true, true, false, false, true]); // 3
    assert_eq!(seg(&e, d3), [true, false, true, true, true, true, true]); // 6
}

#[test]
fn static_colour_scaling() {
    let mut e = Engine::new(1, 0);
    let l = Light {
        mode: Mode::Static,
        rgb: [255, 100, 0],
        on: true,
        brightness: 100,
    };
    let w = e.tick(&l, &[], 0, 0);
    // isOn1[0] is true: colour * 1.0 then * 0.4 on the wire
    assert_eq!(w[0], [102, 40, 0]);
    // isOn1[4] is false by default
    assert_eq!(w[4], [0; 3]);
    let off = Light { on: false, ..l };
    assert!(e.tick(&off, &[], 0, 0).iter().all(|c| *c == [0; 3]));
}

#[test]
fn rainbow_moves() {
    let mut e = Engine::new(6, 0);
    let a = e.tick(&Light::default(), &[], 0, 0);
    let b = e.tick(&Light::default(), &[], 0, 0);
    assert_ne!(a, b);
}

#[test]
fn breathing_period() {
    let mut t = 0;
    let rgb = [255, 255, 255];
    assert_eq!(breathe(&mut t, rgb), [7; 3]);
    for _ in 0..31 {
        breathe(&mut t, rgb);
    }
    assert_eq!(breathe(&mut t, rgb), [255; 3]); // t = 33
    for _ in 0..32 {
        breathe(&mut t, rgb);
    }
    assert_eq!((breathe(&mut t, rgb), t), ([0; 3], 0)); // t hit 66 and wrapped
}

#[test]
fn colour_cycle_wraps() {
    let mut e = Engine::new(1, 0);
    let first = e.cycle();
    assert_eq!(first, [255, 0, 255]);
    for _ in 0..6 * 29 - 1 {
        e.cycle();
    }
    assert_eq!(e.cycle(), first);
}

#[test]
fn hue_wheel() {
    assert_eq!(hue(0), [255, 0, 0]);
    assert_eq!(hue(1), [255, 2, 0]);
    assert_eq!(hue(128), [255, 255, 0]);
    assert_eq!(hue(767), [255, 0, 1]);
    assert_eq!(hue(768), hue(0));
}

#[test]
fn level_colours() {
    assert_eq!(level_color(29), [0, 255, 255]);
    assert_eq!(level_color(30), [0, 255, 0]);
    assert_eq!(level_color(89), [255, 110, 0]);
    assert_eq!(level_color(90), [255, 0, 0]);
}

#[test]
fn style_mapping() {
    assert_eq!(style_for(1), (1, 0));
    assert_eq!(style_for(16), (2, 0));
    assert_eq!(style_for(129), (10, 1));
    assert_eq!(style_for(176), (5, 1));
    assert_eq!(style_for(208), (8, 0));
}

#[test]
fn display_rotates() {
    let mut e = Engine::new(8, 0);
    let mut d = Display::default();
    let cfg = DisplayCfg {
        rotate: true,
        rotate_secs: 1,
        show: [true, false, true, false],
        ..DisplayCfg::default()
    };
    let r = Readings {
        cpu_temp: 42,
        gpu_temp: 55,
        ..Readings::default()
    };
    let ids = e.def.ids;
    d.update(&mut e, &r, &cfg, Default::default());
    assert!(e.on[ids.Cpu1] && !e.on[ids.Gpu1]);
    for _ in 0..6 {
        d.update(&mut e, &r, &cfg, Default::default());
    }
    assert!(!e.on[ids.Cpu1] && e.on[ids.Gpu1]);
}

#[test]
fn settings_roundtrip() {
    let mut s = Settings {
        light: Light {
            mode: Mode::Breathing,
            rgb: [1, 2, 3],
            on: false,
            brightness: 40,
        },
        ..Settings::default()
    };
    s.channels[2].mode = Mode::LoadLinked;
    s.display.rotate = true;
    s.display.rotate_secs = 12;
    s.display.hour24 = false;
    let b = s.to_bytes(9);
    assert_eq!(b.len(), 1 + 12 + 2 + 4 + 4 + 5 + 16 + 4 * 14 + 3 + 8 + 2);
    assert_eq!(Settings::parse(&b, 9), s);
    // truncated file: the parsed prefix sticks, the rest stays default
    let p = Settings::parse(&b[..20], 9);
    assert_eq!(p.light, s.light);
    assert_eq!(p.channels, Settings::default().channels);
    assert_eq!(Settings::parse(&[0], 1), Settings::default());
}
