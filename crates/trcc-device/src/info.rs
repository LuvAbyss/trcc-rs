//! Handshake reply -> device identity (spec §1.2, §2.1, §6.1, §7).
//!
//! The original went reply -> helper "info record" in shared memory -> TRCC pattern match ->
//! `FormCZTVInit(fbl, mode, pm, sub)`. Here the record step is folded away: each parser yields the
//! same `(fbl, mode, pm, sub)` TRCC would have passed to `FormCZTVInit`.

use crate::header::MAGIC20;
use crate::hex_upper;
use crate::ids::Family;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub family: Family,
    /// Resolution code ("fbl"). For LED controllers this is unused (0).
    pub fbl: u32,
    /// Initial FormCZTV mode: 1 SPI, 2 JPEG, 3 RGB565, 10 ALi. LED: 0.
    pub mode: u32,
    /// Product code ("PingMu"). For LED controllers this is the style selector `NO`.
    pub pm: u32,
    pub sub: u32,
    /// Uppercase hex serial; empty when the device reports none (callers fall back to a path id).
    pub serial: String,
}

/// TRCC's acceptance test for `0x48` info records (Form1.cs:983), applied to bytes 0 and 7.
fn accept_48(b0: u32, b7: u8) -> bool {
    (b0 == 0 && b7 != 0x55) || b0 == 1 || (4..=100).contains(&b0)
}

fn get(r: &[u8], i: usize) -> u32 {
    r.get(i).copied().unwrap_or(0) as u32
}

/// Parse a bulk handshake reply. `r` is exactly what the IN endpoint returned.
pub fn parse_bulk(family: Family, r: &[u8]) -> Option<DeviceInfo> {
    let info = |fbl, mode, pm, sub, serial: String| {
        Some(DeviceInfo {
            family,
            fbl,
            mode,
            pm,
            sub,
            serial,
        })
    };
    match family {
        Family::Bulk87AD => {
            if r.len() < 57 || r[24] == 0 || !accept_48(get(r, 32), r[20]) {
                return None;
            }
            let serial = if r[56] == 0x81 {
                hex_upper(&r[48..52])
            } else {
                String::new()
            };
            info(72, 2, get(r, 24), get(r, 36), serial)
        }
        Family::BulkH => {
            if r.len() < 36 || r[0..4] != MAGIC20 || r[12] != 1 || r[16] != 0x10 {
                return None;
            }
            info(get(r, 5), 3, 100, get(r, 4), hex_upper(&r[20..36]))
        }
        Family::Ali => {
            if r.len() < 14 || !matches!(r[0], 0x36 | 0x65 | 0x66) {
                return None;
            }
            info(get(r, 0) - 1, 10, 1, get(r, 1), hex_upper(&r[10..14]))
        }
        Family::Ly | Family::Ly1 => {
            if r.len() < 37 || r[0] != 0x03 || r[1] != 0xFF || r[8] != 0x01 {
                return None;
            }
            let serial = hex_upper(&r[16..20]);
            if family == Family::Ly {
                // r[20] forced to 1 when <= 3, as coded
                let r20 = if r[20] <= 3 { 1 } else { get(r, 20) };
                info(72, 2, 64 + r20, 1 + get(r, 22), serial)
            } else {
                if !accept_48(50 + get(r, 36), 0x70) {
                    return None;
                }
                info(72, 2, 49 + get(r, 20), get(r, 22), serial)
            }
        }
        _ => None,
    }
}

/// Parse a HID input report as returned by hidapi (report-ID byte already stripped, so spec
/// offset `k` is index `k - 1` here). `path` is used for the fallback serial.
pub fn parse_hid(family: Family, r: &[u8], path: &str) -> Option<DeviceInfo> {
    if r.len() < 13 {
        return None;
    }
    let serial = if r.len() >= 36 && r[16] == 0x10 {
        // as coded: every byte from spec offset 21 to the end of the report
        hex_upper(&r[20..])
    } else {
        path.chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect::<String>()
            .to_uppercase()
    };
    match family {
        Family::HidLed => Some(DeviceInfo {
            family,
            fbl: 0,
            mode: 0,
            pm: get(r, 5),
            sub: get(r, 4),
            serial,
        }),
        Family::HidLcd => {
            if r[0..4] != MAGIC20 || r[12] != 1 {
                return None;
            }
            Some(DeviceInfo {
                family,
                fbl: get(r, 5),
                mode: 3,
                pm: 100,
                sub: get(r, 4),
                serial,
            })
        }
        _ => None,
    }
}

/// HID LCD status report (`[12] == 8`): fan-LCD models report fan speed in `[4] * 30` (spec §4.4).
pub fn parse_hid_status(r: &[u8]) -> Option<u32> {
    (r.len() > 12 && r[0..4] == MAGIC20 && r[12] == 8).then(|| get(r, 4) * 30)
}

/// SCSI device-info model code -> identity (USBLCD.exe wrote `DC <code>` for TRCC; fbl = code).
pub fn from_scsi(code: u8, serial: String) -> DeviceInfo {
    DeviceInfo {
        family: Family::Scsi,
        fbl: code as u32,
        mode: 1,
        pm: 1,
        sub: 0,
        serial,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_87ad() {
        let mut r = vec![0u8; 1024];
        r[24] = 63; // pm -> 1600x720
        r[32] = 1;
        r[36] = 2;
        r[56] = 0x81;
        r[48..52].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        let i = parse_bulk(Family::Bulk87AD, &r).unwrap();
        assert_eq!(
            (i.fbl, i.mode, i.pm, i.sub, i.serial.as_str()),
            (72, 2, 63, 2, "DEADBEEF")
        );
        r[24] = 0;
        assert!(parse_bulk(Family::Bulk87AD, &r).is_none());
    }

    #[test]
    fn bulk_87ad_acceptance() {
        let mut r = vec![0u8; 64];
        r[24] = 4;
        r[20] = 0x55; // [0]==0 && [7]==0x55 rejected
        assert!(parse_bulk(Family::Bulk87AD, &r).is_none());
        r[32] = 2; // 2 and 3 are rejected too
        assert!(parse_bulk(Family::Bulk87AD, &r).is_none());
        r[32] = 4;
        assert!(parse_bulk(Family::Bulk87AD, &r).is_some());
    }

    #[test]
    fn bulk_h_needs_serial_flag() {
        let mut r = vec![0u8; 512];
        r[..4].copy_from_slice(&MAGIC20);
        r[12] = 1;
        r[4] = 1;
        r[5] = 54;
        assert!(parse_bulk(Family::BulkH, &r).is_none());
        r[16] = 0x10;
        let i = parse_bulk(Family::BulkH, &r).unwrap();
        assert_eq!((i.fbl, i.mode, i.pm, i.sub), (54, 3, 100, 1));
        assert_eq!(i.serial.len(), 32);
    }

    #[test]
    fn ali_and_ly() {
        let mut r = vec![0u8; 1024];
        r[0] = 0x36;
        r[1] = 2;
        let i = parse_bulk(Family::Ali, &r).unwrap();
        assert_eq!((i.fbl, i.mode, i.sub), (53, 10, 2));

        let mut r = vec![0u8; 512];
        r[0] = 3;
        r[1] = 0xFF;
        r[8] = 1;
        r[20] = 2;
        r[22] = 1;
        let ly = parse_bulk(Family::Ly, &r).unwrap();
        assert_eq!((ly.pm, ly.sub), (65, 2));
        let ly1 = parse_bulk(Family::Ly1, &r).unwrap();
        assert_eq!((ly1.pm, ly1.sub), (51, 1));
        r[36] = 51; // 50 + 51 > 100 -> rejected
        assert!(parse_bulk(Family::Ly1, &r).is_none());
    }

    #[test]
    fn hid() {
        let mut r = vec![0u8; 64];
        r[..4].copy_from_slice(&MAGIC20);
        r[12] = 1;
        r[4] = 1;
        r[5] = 54;
        r[16] = 0x10;
        r[20] = 0xAB;
        let i = parse_hid(Family::HidLcd, &r, "\\\\?\\hid#vid_0416").unwrap();
        assert_eq!((i.fbl, i.sub), (54, 1));
        assert!(i.serial.starts_with("AB"));
        assert_eq!(i.serial.len(), (64 - 20) * 2);
        r[16] = 0;
        assert_eq!(
            parse_hid(Family::HidLed, &r, "hid#vid_0416&pid_8001")
                .unwrap()
                .serial,
            "DD0416D8001"
        );
        r[12] = 8;
        r[4] = 40;
        assert_eq!(parse_hid_status(&r), Some(1200));
    }
}
