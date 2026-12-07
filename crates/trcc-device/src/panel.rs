//! LCD panel model: `FormCZTVInit` rules (spec §1.2), frame encoding (§5.1-5.3), rotation (§5.4).

use crate::header::{header20, header64, CMD_PICTURE};
use crate::ids::{Family, HeaderKind};
use crate::info::DeviceInfo;
use crate::pixel;

/// How the panel wants pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Jpeg,
    Rgb565 { big_endian: bool },
}

/// Frame payload handed to [`Panel::frame`].
pub enum Payload<'a> {
    Jpeg(&'a [u8]),
    Rgb565(&'a [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Border {
    None,
    /// `RotateImgHei`: blacken the 1-px border (480x480).
    Black,
    /// `RotateImgBu`: copy neighbour pixels into the border rows/cols (480x480).
    Copy,
}

/// Pixel transform from the rendered (user-oriented) frame to panel-native order:
/// rotate clockwise by `degrees` into a canvas sized to the rotated bounds, then mirror
/// horizontally if `flip_x`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rotation {
    pub degrees: u16,
    pub border: Border,
    pub flip_x: bool,
}

const fn r(degrees: u16) -> Rotation {
    Rotation {
        degrees,
        border: Border::None,
        flip_x: false,
    }
}
const fn hei(degrees: u16) -> Rotation {
    Rotation {
        degrees,
        border: Border::Black,
        flip_x: false,
    }
}
const fn bu(degrees: u16) -> Rotation {
    Rotation {
        degrees,
        border: Border::Copy,
        flip_x: false,
    }
}
const fn rf(degrees: u16) -> Rotation {
    Rotation {
        degrees,
        border: Border::None,
        flip_x: true,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub family: Family,
    /// Native panel size (before user rotation).
    pub width: u32,
    pub height: u32,
    /// Final FormCZTV mode: 1 SPI/SCSI, 2 JPEG, 3 RGB565, 4 RGB565 + 64-byte header, 10 ALi.
    pub mode: u32,
    pub fbl: u32,
    /// Product code after rewrites (100 -> 101 enables GIF frame decimation).
    pub pm: u32,
    pub sub: u32,
    /// `mySubMode`; drives several rotation tables.
    pub sub_mode: u32,
    /// `myDeviceSPIMode == 2`: big-endian RGB565.
    pub spi_be: bool,
    /// Fan-LCD (fbl 54 sub 1): the HID status report carries fan speed.
    pub fan_lcd: bool,
}

impl Panel {
    /// `FormCZTVInit` (FormCZTV.cs:856-1079) for an identified device.
    pub fn from_info(info: &DeviceInfo) -> Panel {
        let (mut fbl, mut m, mut pm, sub) = (info.fbl, info.mode, info.pm, info.sub);
        let mut size: Option<(u32, u32)> = None;
        let mut sub_mode = 0;
        let mut spi_be = false;
        let mut fan_lcd = false;

        if pm == 5 {
            fbl = 50;
        } else if pm == 7 || pm == 14 {
            fbl = 64;
        } else if m == 2 {
            match pm {
                32 => {
                    m = 4;
                    fbl = 100;
                }
                50 => {
                    spi_be = true;
                    m = 3;
                    fbl = 50;
                }
                63 | 64 => {
                    size = Some((1600, 720));
                    fbl = 114;
                }
                1 if sub == 48 => {
                    size = Some((1600, 720));
                    fbl = 114;
                }
                65 | 66 => {
                    size = Some((1920, 462));
                    fbl = 192;
                    sub_mode = sub;
                }
                1 if sub == 49 => {
                    size = Some((1920, 462));
                    fbl = 192;
                    sub_mode = sub;
                }
                69 => {
                    size = Some((1920, 440));
                    fbl = 192;
                    sub_mode = sub;
                }
                68 => {
                    size = Some((1280, 480));
                    fbl = 192;
                    sub_mode = sub;
                }
                9 | 11 | 20 => {
                    size = Some((854, 480));
                    fbl = 224;
                    sub_mode = sub;
                }
                10 | 16 => {
                    size = Some((960, 540));
                    fbl = 224;
                    sub_mode = sub;
                }
                12 => {
                    size = Some((800, 480));
                    fbl = 224;
                }
                13 | 17 | 18 => {
                    size = Some((960, 320));
                    fbl = 224;
                    sub_mode = sub;
                }
                15 => {
                    size = Some((640, 172));
                    fbl = 224;
                }
                4 => sub_mode = sub,
                _ => {}
            }
        }

        if m == 3 && pm == 100 {
            match fbl {
                58 => pm = 101,
                54 => {
                    fan_lcd = sub == 1;
                    sub_mode = sub;
                    if sub != 4 {
                        m = 2;
                    }
                }
                128 => {
                    m = 2;
                    size = Some((1280, 480));
                    sub_mode = sub;
                }
                129 => fbl = 72,
                59 => {
                    size = Some((640, 172));
                    fbl = 224;
                    sub_mode = sub;
                }
                60 => {
                    size = Some((176, 320));
                    fbl = 224;
                }
                _ => {}
            }
        }
        if (m == 1 && fbl == 51) || (m == 3 && fbl == 49) {
            spi_be = true;
        }

        let (width, height) = size.unwrap_or(match fbl {
            72 => (480, 480),
            64 => (640, 480),
            100..=102 => (320, 320),
            36 | 37 => (240, 240),
            54 => (360, 360),
            _ => (320, 240),
        });
        // SetThemeInfo_ThemeML: 1600x720 sub 2..4 select the "u"/"l" layouts and set mySubMode.
        if (width, height) == (1600, 720) && (2..=4).contains(&sub) {
            sub_mode = sub;
        }

        Panel {
            family: info.family,
            width,
            height,
            mode: m,
            fbl,
            pm,
            sub,
            sub_mode,
            spi_be,
            fan_lcd,
        }
    }

    pub fn is(&self, w: u32, h: u32) -> bool {
        (self.width, self.height) == (w, h)
    }

    fn square(&self) -> bool {
        self.is(240, 240) || self.is(320, 320) || self.is(480, 480) || self.is(360, 360)
    }

    pub fn encoding(&self) -> Encoding {
        if self.mode == 2 {
            Encoding::Jpeg
        } else {
            Encoding::Rgb565 {
                big_endian: self.is(320, 320) || self.mode == 10 || self.spi_be,
            }
        }
    }

    /// RGB565 bytes for a frame already rotated to panel order (`rgba` is RGBA8).
    pub fn rgb565(&self, rgba: &[u8]) -> Vec<u8> {
        let be = matches!(self.encoding(), Encoding::Rgb565 { big_endian: true });
        let px = pixel::rgb565(rgba, be);
        if self.is(640, 172) {
            pixel::pad_640x172(&px)
        } else {
            px
        }
    }

    /// Full bytes for one frame: TRCC header (if the family has one) + payload.
    pub fn frame(&self, payload: Payload) -> Vec<u8> {
        let (data, jpeg) = match payload {
            Payload::Jpeg(d) => (d, true),
            Payload::Rgb565(d) => (d, false),
        };
        let len = data.len() as u32;
        let mut out = match self.family.header() {
            HeaderKind::H64 => {
                let (w, h) = if self.is(1920, 440) || (self.is(1280, 480) && self.sub_mode > 2) {
                    (1920, 462) // as coded: announces 1920x462
                } else {
                    (self.width, self.height)
                };
                header64(if jpeg { 2 } else { 3 }, w, h, CMD_PICTURE as u32, len).to_vec()
            }
            HeaderKind::H20 => {
                let (w, h) = if !jpeg {
                    (240, 320) // as coded for every RGB565 panel
                } else if self.is(480, 480) || self.is(1280, 480) || self.is(360, 360) {
                    (self.width, self.height)
                } else {
                    (240, 320)
                };
                header20(true, !jpeg, w as u16, h as u16, CMD_PICTURE, len).to_vec()
            }
            HeaderKind::None => Vec::new(),
        };
        out.extend_from_slice(data);
        out
    }

    /// Rotation from the user-facing frame to panel order for user angle `direction`
    /// (0/90/180/270; `UpDateUCComboBox1`).
    pub fn rotation(&self, direction: u16) -> Rotation {
        let d = (direction / 90 % 4) as usize;
        let pick = |t: [Rotation; 4]| t[d];
        if self.encoding() != Encoding::Jpeg {
            // ImageTo565 (FormCZTV.cs:4042)
            return pick(if self.square() {
                [r(0), r(270), r(180), r(90)]
            } else if self.is(640, 172) && self.sub_mode == 5 {
                [r(90), r(0), r(270), r(180)]
            } else if self.is(640, 172) {
                [r(270), r(180), r(90), r(0)]
            } else {
                [r(90), r(0), r(270), r(180)]
            });
        }
        // ImageToJpg (FormCZTV.cs:3514-3700)
        let (pm, s) = (self.pm, self.sub_mode);
        let std = [r(0), r(270), r(180), r(90)];
        let flipped = [r(180), r(90), r(0), r(270)];
        if self.is(320, 320) || self.is(480, 480) {
            return pick(if pm == 6 || s == 7 {
                [hei(180), hei(90), r(0), hei(270)]
            } else if pm == 4 && s == 0 {
                [rf(90), rf(0), rf(270), rf(180)]
            } else if pm == 3 {
                [r(0), bu(270), bu(180), bu(90)]
            } else {
                [r(0), hei(270), hei(180), hei(90)]
            });
        }
        if pm == 5 {
            return pick(std);
        }
        if self.is(1600, 720) {
            return pick(if s == 3 { std } else { flipped });
        }
        if self.is(1280, 480) {
            return pick(if s == 2 {
                [r(90), r(0), r(270), r(180)]
            } else {
                std
            });
        }
        if self.is(960, 320) {
            return pick(if s == 7 { flipped } else { std });
        }
        if self.is(960, 540) {
            return pick(if s == 5 || s == 7 { flipped } else { std });
        }
        if self.is(1920, 462) || self.is(1920, 440) {
            return pick(if pm == 66 && s == 2 {
                flipped
            } else if s == 2 || s == 4 {
                std
            } else {
                flipped
            });
        }
        if self.is(640, 480) || self.is(360, 360) || self.is(640, 172) {
            return pick(std);
        }
        if self.is(854, 480) || self.is(800, 480) {
            if s == 2 {
                return pick([r(180), r(270), r(0), r(90)]);
            }
            let mut rot = pick([r(0), r(90), r(180), r(270)]);
            rot.flip_x = s == 0;
            return rot;
        }
        pick([r(90), r(0), r(270), r(180)])
    }

    /// Orientation used when no saved one exists (`themeDirection == -1`), FormCZTV.cs:1258.
    pub fn default_direction(&self) -> u16 {
        let tall = [
            (176, 320),
            (1920, 440),
            (640, 480),
            (640, 172),
            (854, 480),
            (960, 320),
            (960, 540),
            (800, 480),
        ];
        let portrait = (tall.iter().any(|&(w, h)| self.is(w, h)) && self.sub >= 5)
            || (self.is(1920, 462) && self.sub > 5)
            || (self.mode == 10 && self.fbl == 53 && (self.sub == 1 || self.sub == 2));
        if portrait {
            90
        } else {
            0
        }
    }
}

/// GDI+-style JPEG with TRCC's size budget: frames >= 450,000 bytes are dropped and the quality
/// drops by 5 for the next frame (FormCZTV.cs:3480, 3701).
pub struct JpegBudget {
    pub quality: u8,
}

impl Default for JpegBudget {
    fn default() -> Self {
        Self { quality: 95 }
    }
}

impl JpegBudget {
    pub const MAX_BYTES: usize = 450_000;

    /// Encode RGBA8 `w`x`h`. `None` = over budget, frame dropped (quality already lowered).
    pub fn encode(&mut self, rgba: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
        let rgb: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, self.quality)
            .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
            .ok()?;
        if out.len() >= Self::MAX_BYTES {
            self.quality = self.quality.saturating_sub(5).max(5);
            return None;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(family: Family, fbl: u32, mode: u32, pm: u32, sub: u32) -> Panel {
        Panel::from_info(&DeviceInfo {
            family,
            fbl,
            mode,
            pm,
            sub,
            serial: String::new(),
        })
    }

    #[test]
    fn resolutions() {
        let p = panel(Family::Bulk87AD, 72, 2, 63, 0);
        assert_eq!(
            (p.width, p.height, p.fbl, p.encoding()),
            (1600, 720, 114, Encoding::Jpeg)
        );
        let p = panel(Family::Bulk87AD, 72, 2, 32, 0);
        assert_eq!((p.width, p.height, p.mode), (320, 320, 4));
        assert_eq!(p.encoding(), Encoding::Rgb565 { big_endian: true });
        let p = panel(Family::Ly1, 72, 2, 50, 0);
        assert_eq!((p.width, p.height, p.mode, p.spi_be), (320, 240, 3, true));
        let p = panel(Family::HidLcd, 54, 3, 100, 1);
        assert_eq!((p.width, p.height, p.mode, p.fan_lcd), (360, 360, 2, true));
        let p = panel(Family::HidLcd, 129, 3, 100, 0);
        assert_eq!((p.width, p.height, p.mode), (480, 480, 3));
        let p = panel(Family::Bulk87AD, 72, 2, 4, 3);
        assert_eq!((p.width, p.height, p.sub_mode), (480, 480, 3));
        let p = panel(Family::Ali, 53, 10, 1, 2);
        assert_eq!((p.width, p.height, p.default_direction()), (320, 240, 90));
        assert_eq!(panel(Family::Scsi, 36, 1, 1, 0).width, 240);
        assert_eq!(panel(Family::Bulk87AD, 72, 2, 5, 0).fbl, 50);
    }

    #[test]
    fn frame_headers() {
        let p = panel(Family::Bulk87AD, 72, 2, 69, 0); // 1920x440 announces 462
        let f = p.frame(Payload::Jpeg(&[0xFF, 0xD8]));
        assert_eq!(&f[8..16], &[0x80, 0x07, 0, 0, 0xCE, 0x01, 0, 0]);
        assert_eq!(f.len(), 66);
        let p = panel(Family::HidLcd, 58, 3, 100, 0);
        let f = p.frame(Payload::Rgb565(&[1, 2, 3, 4]));
        assert_eq!(&f[4..12], &[2, 0, 1, 0, 0xF0, 0, 0x40, 0x01]);
        assert_eq!(p.pm, 101);
        let p = panel(Family::HidLcd, 128, 3, 100, 1); // 1280x480 JPEG, sub <= 2
        let f = p.frame(Payload::Jpeg(&[0; 8]));
        assert_eq!(&f[6..12], &[0, 0, 0x00, 0x05, 0xE0, 0x01]);
        let p = panel(Family::Ali, 100, 10, 1, 0);
        assert_eq!(p.frame(Payload::Rgb565(&[9, 9])), vec![9, 9]);
    }

    #[test]
    fn rotations() {
        let p = panel(Family::Bulk87AD, 72, 2, 63, 0); // 1600x720 other
        assert_eq!(p.rotation(0), r(180));
        assert_eq!(p.rotation(90), r(90));
        let p = panel(Family::Bulk87AD, 72, 2, 63, 3);
        assert_eq!(p.rotation(0), r(0));
        let p = panel(Family::Bulk87AD, 72, 2, 9, 0); // 854x480 sub 0 flips
        assert_eq!(p.rotation(270), rf(270));
        let p = panel(Family::Bulk87AD, 72, 2, 4, 0); // 480x480 pm4 sub0
        assert_eq!(p.rotation(90), rf(0));
        let p = panel(Family::Bulk87AD, 72, 2, 3, 0); // 480x480 pm3
        assert_eq!(p.rotation(180), bu(180));
        let p = panel(Family::HidLcd, 129, 3, 100, 0); // RGB565 square
        assert_eq!(p.rotation(90), r(270));
        let p = panel(Family::Scsi, 50, 1, 1, 0); // 320x240 SPI
        assert_eq!(p.rotation(0), r(90));
    }

    #[test]
    fn jpeg_budget() {
        let mut b = JpegBudget::default();
        let img = vec![128u8; 16 * 16 * 4];
        let j = b.encode(&img, 16, 16).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
        assert_eq!(b.quality, 95);
    }
}
