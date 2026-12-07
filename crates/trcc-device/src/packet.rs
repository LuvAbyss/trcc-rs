//! LY / LY1 512-byte packetisation (spec §7.4, §7.5).

pub const PACKET: usize = 512;
pub const PAYLOAD: usize = 496;

/// Split `payload` into 512-byte packets. `count = len/496 + 1` (an empty trailing packet is sent
/// when `len % 496 == 0`, as coded). LY (`ly1 == false`) pads the packet count up to a multiple of 4
/// with all-zero packets; LY1 does not.
pub fn packetize(payload: &[u8], ly1: bool) -> Vec<u8> {
    let len = payload.len();
    let count = len / PAYLOAD + 1;
    let total = if ly1 { count } else { count.div_ceil(4) * 4 };
    let mut out = vec![0u8; total * PACKET];
    for i in 0..count {
        let start = i * PAYLOAD;
        let n = PAYLOAD.min(len - start);
        let p = &mut out[i * PACKET..(i + 1) * PACKET];
        p[0] = 0x01;
        p[1] = 0xFF;
        p[2..6].copy_from_slice(&(len as u32).to_le_bytes());
        p[6..8].copy_from_slice(&(n as u16).to_le_bytes());
        p[8] = if ly1 { 2 } else { 1 };
        p[9..11].copy_from_slice(&(count as u16).to_le_bytes());
        p[11..13].copy_from_slice(&(i as u16).to_le_bytes());
        p[16..16 + n].copy_from_slice(&payload[start..start + n]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ly_pads_to_four() {
        let data: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let out = packetize(&data, false);
        assert_eq!(out.len(), 4 * 512); // 3 real packets + 1 zero packet
        assert_eq!(
            &out[0..16],
            &[1, 0xFF, 0xE8, 0x03, 0, 0, 0xF0, 0x01, 1, 3, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(&out[512 + 6..512 + 13], &[0xF0, 0x01, 1, 3, 0, 1, 0]);
        assert_eq!(&out[1024 + 6..1024 + 8], &[8, 0]); // 1000 - 992
        assert_eq!(out[1024 + 16], data[992]);
        assert!(out[1536..].iter().all(|&b| b == 0));
    }

    #[test]
    fn ly1_exact_multiple_adds_empty_packet() {
        let out = packetize(&[7u8; 496], true);
        assert_eq!(out.len(), 2 * 512);
        assert_eq!(out[8], 2);
        assert_eq!(&out[512 + 6..512 + 13], &[0, 0, 2, 2, 0, 1, 0]);
    }
}
