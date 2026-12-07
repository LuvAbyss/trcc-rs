//! Frame headers and handshake payloads (spec §4.2, §5.2, §5.3, §7).

pub const MAGIC64: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
pub const MAGIC20: [u8; 4] = [0xDA, 0xDB, 0xDC, 0xDD];

pub const CMD_INFO: u8 = 1;
pub const CMD_PICTURE: u8 = 2;
/// LED data command in the 20-byte header (spec §4.3).
pub const CMD_LED: u8 = 2;

/// 64-byte header: magic, fmt (0 handshake, 2 JPEG, 3 RGB565), w, h, cmd @56, payload len @60.
pub fn header64(fmt: u32, w: u32, h: u32, cmd: u32, len: u32) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0..4].copy_from_slice(&MAGIC64);
    b[4..8].copy_from_slice(&fmt.to_le_bytes());
    b[8..12].copy_from_slice(&w.to_le_bytes());
    b[12..16].copy_from_slice(&h.to_le_bytes());
    b[56..60].copy_from_slice(&cmd.to_le_bytes());
    b[60..64].copy_from_slice(&len.to_le_bytes());
    b
}

/// 20-byte header: magic, [4] picture flag, [6] 0=JPEG 1=RGB565, w,h u16, [12] cmd, len u32 @16.
pub fn header20(picture: bool, rgb565: bool, w: u16, h: u16, cmd: u8, len: u32) -> [u8; 20] {
    let mut b = [0u8; 20];
    b[0..4].copy_from_slice(&MAGIC20);
    b[4] = if picture { 2 } else { 0 };
    b[6] = rgb565 as u8;
    b[8..10].copy_from_slice(&w.to_le_bytes());
    b[10..12].copy_from_slice(&h.to_le_bytes());
    b[12] = cmd;
    b[16..20].copy_from_slice(&len.to_le_bytes());
    b
}

/// Device-info request shared by HID (8001/5302) and bulk H: `DA DB DC DD`, [12]=1, zero padded.
pub fn handshake20(total_len: usize) -> Vec<u8> {
    let mut v = vec![0u8; total_len.max(20)];
    v[..20].copy_from_slice(&header20(false, false, 0, 0, CMD_INFO, 0));
    v
}

pub fn handshake_87ad() -> [u8; 64] {
    header64(0, 0, 0, CMD_INFO as u32, 0)
}

/// ALi command header (SCSI CDB layout without CRC): `F5 op sub idx BC FF B6 C8 0 0 0 0 len`.
pub fn ali_header(op: u8, sub: u8, len: u32) -> [u8; 16] {
    let mut b = [
        0xF5, op, sub, 0, 0xBC, 0xFF, 0xB6, 0xC8, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    b[12..16].copy_from_slice(&len.to_le_bytes());
    b
}

/// ALi handshake: op 0 sub 1, len 0x400, followed by 1024 zero bytes (1040 total).
pub fn handshake_ali() -> Vec<u8> {
    let mut v = vec![0u8; 1040];
    v[..16].copy_from_slice(&ali_header(0, 1, 0x400));
    v
}

/// LY / LY1 handshake: `02 FF 0 0 0 0 0 0 01 ...`, padded to 2048 (LY) or 512 (LY1).
pub fn handshake_ly(total_len: usize) -> Vec<u8> {
    let mut v = vec![0u8; total_len];
    v[0] = 0x02;
    v[1] = 0xFF;
    v[8] = 0x01;
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h64_jpeg_1600x720() {
        let h = header64(2, 1600, 720, 2, 0x1234);
        assert_eq!(
            &h[0..16],
            &[0x12, 0x34, 0x56, 0x78, 2, 0, 0, 0, 0x40, 0x06, 0, 0, 0xD0, 0x02, 0, 0]
        );
        assert_eq!(&h[56..64], &[2, 0, 0, 0, 0x34, 0x12, 0, 0]);
        assert!(h[16..56].iter().all(|&b| b == 0));
    }

    #[test]
    fn h20_rgb565() {
        let h = header20(true, true, 240, 320, 2, 153_600);
        assert_eq!(
            h,
            [
                0xDA, 0xDB, 0xDC, 0xDD, 2, 0, 1, 0, 0xF0, 0, 0x40, 1, 2, 0, 0, 0, 0x00, 0x58, 0x02,
                0x00
            ]
        );
    }

    #[test]
    fn handshakes() {
        let h = handshake20(512);
        assert_eq!(h.len(), 512);
        assert_eq!(
            &h[..13],
            &[0xDA, 0xDB, 0xDC, 0xDD, 0, 0, 0, 0, 0, 0, 0, 0, 1]
        );
        let a = handshake_ali();
        assert_eq!(
            &a[..16],
            &[0xF5, 0, 1, 0, 0xBC, 0xFF, 0xB6, 0xC8, 0, 0, 0, 0, 0, 4, 0, 0]
        );
        assert_eq!(a.len(), 1040);
        let l = handshake_ly(2048);
        assert_eq!(&l[..9], &[2, 0xFF, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(handshake_87ad()[56], 1);
    }
}
