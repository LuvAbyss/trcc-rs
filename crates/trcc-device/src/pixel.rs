//! RGB565 packing (spec §5.1).

/// Pack RGBA8 pixels (row-major, top row first, already rotated) into RGB565.
/// `big_endian` = `[hi, lo]` per pixel, otherwise `[lo, hi]`.
pub fn rgb565(rgba: &[u8], big_endian: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 2);
    for px in rgba.as_chunks::<4>().0 {
        let (r, g, b) = (px[0], px[1], px[2]);
        let hi = (r & 0xF8) | (g >> 5);
        let lo = ((g << 3) & 0xE0) | (b >> 3);
        if big_endian {
            out.extend_from_slice(&[hi, lo]);
        } else {
            out.extend_from_slice(&[lo, hi]);
        }
    }
    out
}

/// 640x172 panels: the rotated image is 172 wide x 640 tall; each 344-byte row goes to
/// `row * 352 + 4` of a 225,280-byte buffer (rows padded to 176 px, 2 px left pad).
pub fn pad_640x172(rgb565_172x640: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 640 * 352];
    for (row, src) in rgb565_172x640.as_chunks::<344>().0.iter().take(640).enumerate() {
        out[row * 352 + 4..row * 352 + 4 + 344].copy_from_slice(src);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack() {
        // pure red, pure green, pure blue, white
        let px = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        assert_eq!(
            rgb565(&px, true),
            [0xF8, 0x00, 0x07, 0xE0, 0x00, 0x1F, 0xFF, 0xFF]
        );
        assert_eq!(
            rgb565(&px, false),
            [0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x00, 0xFF, 0xFF]
        );
    }

    #[test]
    fn pad() {
        let src = vec![0xAB; 172 * 640 * 2];
        let out = pad_640x172(&src);
        assert_eq!(out.len(), 225_280);
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
        assert_eq!(out[4], 0xAB);
        assert_eq!(out[347], 0xAB);
        assert_eq!(&out[348..356], &[0; 8]); // 4 right pad of row 0 + 4 left pad of row 1
        assert_eq!(out[356], 0xAB);
    }
}
