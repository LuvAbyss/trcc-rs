//! LED controller (0416:8001) message framing (spec §4.3). Effects and the per-style wire-order
//! maps live in `trcc-led`; this module only turns wire-ordered colours into HID reports.

use crate::header::MAGIC20;

/// TRCC multiplies every channel by 0.4 before sending (`SendHidVal`, `num = 0.4`).
pub const WIRE_SCALE: f32 = 0.4;

/// 20-byte header + `R,G,B` per LED. `colors` are already in wire order and already scaled.
pub fn message(colors: &[[u8; 3]]) -> Vec<u8> {
    let len = colors.len() * 3;
    let mut v = Vec::with_capacity(20 + len);
    v.extend_from_slice(&MAGIC20);
    v.extend_from_slice(&[0; 8]);
    v.push(crate::header::CMD_LED);
    v.extend_from_slice(&[0; 3]);
    v.push(len as u8);
    v.push((len >> 8) as u8);
    v.extend_from_slice(&[0; 2]);
    for c in colors {
        v.extend_from_slice(c);
    }
    v
}

/// Apply TRCC's send-time scaling: `byte(channel * 0.4)`, truncating.
pub fn scale(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| (v as f32 * WIRE_SCALE) as u8)
}

/// Split a message into HID output reports: report ID 0 + 64 bytes, last chunk zero padded.
pub fn reports(message: &[u8]) -> Vec<[u8; 65]> {
    message
        .chunks(64)
        .map(|c| {
            let mut r = [0u8; 65];
            r[1..1 + c.len()].copy_from_slice(c);
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_30_leds() {
        let m = message(&[[1, 2, 3]; 30]);
        assert_eq!(m.len(), 110);
        assert_eq!(
            &m[..20],
            &[0xDA, 0xDB, 0xDC, 0xDD, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 90, 0, 0, 0]
        );
        let r = reports(&m);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0][0], 0);
        assert_eq!(r[1][1..47], m[64..110]);
        assert!(r[1][47..].iter().all(|&b| b == 0));
    }

    #[test]
    fn long_length_high_byte() {
        let m = message(&[[0; 3]; 170]);
        assert_eq!((m[16], m[17]), (510u16 as u8, 1));
    }

    #[test]
    fn scaling() {
        assert_eq!(scale([255, 100, 1]), [102, 40, 0]);
    }
}
