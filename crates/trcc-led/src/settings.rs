//! Per-device LED settings, byte-compatible with TRCC's `Data\Digital\Setting\<name>` files
//! (`FormLED.SetMyNameFile` / `FormLEDInit`, .NET `BinaryWriter`, little endian).

use crate::{DisplayCfg, Light, Mode};

const MAGIC: u8 = 220;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub light: Light,
    /// Styles 2/7 channel lights (`myLedMode1..4`, `rgb*1_1..4`, ...).
    pub channels: [Light; 4],
    pub display: DisplayCfg,
    /// `hardDiskCount`: 1-based disk index for the disk readout.
    pub disk: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            light: Light::default(),
            channels: [Light {
                mode: Mode::Static,
                ..Light::default()
            }; 4],
            display: DisplayCfg::default(),
            disk: 1,
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (h, t) = self.0.split_at_checked(N)?;
        self.0 = t;
        h.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn i32(&mut self) -> Option<i32> {
        self.take::<4>().map(i32::from_le_bytes)
    }
    fn bool(&mut self) -> Option<bool> {
        self.u8().map(|b| b != 0)
    }
    /// .NET string: 7-bit encoded length + UTF-8.
    fn string(&mut self) -> Option<String> {
        let (mut len, mut shift) = (0usize, 0);
        loop {
            let b = self.u8()?;
            len |= ((b & 0x7F) as usize) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 28 {
                return None;
            }
        }
        let (h, t) = self.0.split_at_checked(len)?;
        self.0 = t;
        Some(String::from_utf8_lossy(h).into_owned())
    }
    fn light(&mut self, mode: i32) -> Option<Light> {
        let rgb = [self.i32()? as u8, self.i32()? as u8, self.i32()? as u8];
        Some(Light {
            mode: Mode::from_index(mode),
            rgb,
            on: self.u8()? != 0,
            brightness: self.u8()?.min(100),
        })
    }
}

impl Settings {
    /// Parse a settings file. Fields missing at the end keep their defaults, like TRCC's reader
    /// (which stops at the first exception); a wrong magic byte gives all defaults.
    pub fn parse(data: &[u8], style: u8) -> Settings {
        let mut s = Settings::default();
        let _ = s.parse_into(&mut Reader(data), style);
        s
    }

    fn parse_into(&mut self, r: &mut Reader, style: u8) -> Option<()> {
        if r.u8()? != MAGIC {
            return None;
        }
        let rgb = [r.i32()? as u8, r.i32()? as u8, r.i32()? as u8];
        let (on, brightness) = (r.u8()? != 0, r.u8()?.min(100));
        let mode = Mode::from_index(r.i32()?);
        self.light = Light {
            mode,
            rgb,
            on,
            brightness,
        };
        self.display.celsius = r.i32()? == 1;
        self.display.rotate = r.bool()?;
        for b in &mut self.display.show {
            *b = r.bool()?;
        }
        let modes = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
        for (i, m) in modes.into_iter().enumerate() {
            self.channels[i] = r.light(m)?;
        }
        self.display.rotate_secs = r.string()?.trim().parse().unwrap_or(2);
        self.display.memory_ratio = r.i32()?;
        self.disk = r.i32()?;
        if style == 9 {
            self.display.hour24 = r.bool()?;
            self.display.week_sun = r.bool()?;
        }
        Some(())
    }

    pub fn to_bytes(&self, style: u8) -> Vec<u8> {
        let mut v = vec![MAGIC];
        let i32s = |v: &mut Vec<u8>, x: i32| v.extend_from_slice(&x.to_le_bytes());
        let light = |v: &mut Vec<u8>, l: &Light| {
            for c in l.rgb {
                i32s(v, c as i32);
            }
            v.push(l.on as u8);
            v.push(l.brightness);
        };
        light(&mut v, &self.light);
        // the main light's mode sits between brightness and the temperature unit
        let at = v.len();
        i32s(&mut v, self.light.mode.index());
        debug_assert_eq!(at, 15);
        i32s(&mut v, if self.display.celsius { 1 } else { 0 });
        v.push(self.display.rotate as u8);
        v.extend(self.display.show.map(|b| b as u8));
        for c in &self.channels {
            i32s(&mut v, c.mode.index());
        }
        for c in &self.channels {
            light(&mut v, c);
        }
        let secs = self.display.rotate_secs.to_string();
        v.push(secs.len() as u8);
        v.extend_from_slice(secs.as_bytes());
        i32s(&mut v, self.display.memory_ratio);
        i32s(&mut v, self.disk);
        if style == 9 {
            v.push(self.display.hour24 as u8);
            v.push(self.display.week_sun as u8);
        }
        v
    }
}
