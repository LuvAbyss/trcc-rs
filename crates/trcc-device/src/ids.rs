//! USB IDs and device families (spec §1.1).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// 87AD:70DB, libusb bulk, 64-byte header.
    Bulk87AD,
    /// 0416:5302 bound to WinUSB/libusb, 20-byte header.
    BulkH,
    /// 0416:5406, raw RGB565 behind an F5 command header.
    Ali,
    /// 0416:5408, 512-byte packets, 64-byte header.
    Ly,
    /// 0416:5409, 512-byte packets, 20-byte header.
    Ly1,
    /// 0416:8001 HID LED controller, 64-byte reports.
    HidLed,
    /// 0416:5302 HID LCD, 512-byte reports, 20-byte header.
    HidLcd,
    /// 0418:5304 secondary screen; presence only (rendered by TRCCLCDAPP.exe in the original).
    HidSecondary,
    /// Mass-storage SPI LCD driven through SCSI pass-through (USBLCD.exe).
    Scsi,
}

/// Which TRCC-side header precedes the frame payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderKind {
    H64,
    H20,
    None,
}

pub const BULK_IDS: [(u16, u16, Family); 5] = [
    (0x87AD, 0x70DB, Family::Bulk87AD),
    (0x0416, 0x5302, Family::BulkH),
    (0x0416, 0x5406, Family::Ali),
    (0x0416, 0x5408, Family::Ly),
    (0x0416, 0x5409, Family::Ly1),
];

/// 0418:5303 is omitted: the original crashes on it (null reply), so it never worked.
pub const HID_IDS: [(u16, u16, Family); 3] = [
    (0x0416, 0x8001, Family::HidLed),
    (0x0416, 0x5302, Family::HidLcd),
    (0x0418, 0x5304, Family::HidSecondary),
];

impl Family {
    pub fn header(self) -> HeaderKind {
        match self {
            Family::Bulk87AD | Family::Ly => HeaderKind::H64,
            Family::BulkH | Family::Ly1 | Family::HidLcd => HeaderKind::H20,
            _ => HeaderKind::None,
        }
    }

    pub fn bulk(vid: u16, pid: u16) -> Option<Family> {
        BULK_IDS
            .iter()
            .find(|(v, p, _)| *v == vid && *p == pid)
            .map(|e| e.2)
    }

    pub fn hid(vid: u16, pid: u16) -> Option<Family> {
        HID_IDS
            .iter()
            .find(|(v, p, _)| *v == vid && *p == pid)
            .map(|e| e.2)
    }

    /// HID output report length (without the report-ID byte), spec §4.1.
    pub fn hid_report_len(self) -> usize {
        if self == Family::HidLcd {
            512
        } else {
            64
        }
    }
}
