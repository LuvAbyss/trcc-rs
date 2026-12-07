//! Mass-storage SPI LCDs (USBLCD.exe, PROTOCOL.md §3, spec §6.2).
//!
//! Command = 16-byte vendor CDB `F5 op sub idx 0 0 0 0 0 0 0 0 len(u32 LE)`; USBLCD.exe also
//! computed a CRC32 over it ([`Cdb::crc`]), but a pass-through CDB is at most 16 bytes, so only the
//! CDB itself reaches the device (CRC kept for reference; unverified on hardware).
//!
//! Safety gate: vendor `F5` commands are only sent to disks whose standard INQUIRY vendor is
//! `Xsail` (the INQUIRY string `Xsail   USB PRC System` is embedded in USBLCD.exe's firmware
//! blob; inferred). Pass-through needs administrator rights (the original ran elevated).

use std::time::Duration;

use crate::info::{from_scsi, DeviceInfo};
use crate::{Error, Result};

pub const VENDOR: &str = "Xsail";
/// Device-info read length (op 0).
pub const INFO_LEN: usize = 0xE100;
const NOT_READY: [u8; 4] = [0xA1, 0xA2, 0xA3, 0xA4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    In,
    Out,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cdb(pub [u8; 16]);

impl Cdb {
    pub fn new(op: u8, sub: u8, index: u8, len: u32) -> Cdb {
        let mut b = [0u8; 16];
        b[0] = 0xF5;
        b[1] = op;
        b[2] = sub;
        b[3] = index;
        b[12..16].copy_from_slice(&len.to_le_bytes());
        Cdb(b)
    }

    /// zlib CRC32 of the 16 CDB bytes (USBLCD.exe appended it to form a 20-byte command).
    pub fn crc(&self) -> u32 {
        crc32fast::hash(&self.0)
    }
}

/// Frame chunk size per model code (PROTOCOL.md §3): 320x320 panels use 64 KiB chunks.
pub fn chunk_len(code: u8) -> usize {
    if matches!(code, 0x64 | 0x65) {
        0x10000
    } else {
        0xE100
    }
}

/// Platform pass-through: run one CDB with an optional data phase.
pub trait PassThrough {
    fn exec(&mut self, cdb: &[u8], dir: Dir, data: &mut [u8]) -> std::io::Result<()>;
}

pub struct ScsiLcd<P: PassThrough> {
    io: P,
    pub info: DeviceInfo,
    code: u8,
}

/// Standard 6-byte INQUIRY; returns (vendor, product), trimmed.
pub fn inquiry<P: PassThrough>(io: &mut P) -> std::io::Result<(String, String)> {
    let mut buf = [0u8; 36];
    io.exec(&[0x12, 0, 0, 0, 36, 0], Dir::In, &mut buf)?;
    let s = |r: std::ops::Range<usize>| String::from_utf8_lossy(&buf[r]).trim().to_owned();
    Ok((s(8..16), s(16..32)))
}

impl<P: PassThrough> ScsiLcd<P> {
    /// Verify the vendor, then read device info (op 0). Retries "not ready" up to `retries` times,
    /// 3 s apart, like USBLCD.exe.
    pub fn open(mut io: P, serial: String, retries: u32) -> Result<ScsiLcd<P>> {
        let (vendor, _) = inquiry(&mut io)?;
        if vendor != VENDOR {
            return Err(Error::Unsupported("not a Thermalright SPI LCD"));
        }
        let mut buf = vec![0u8; INFO_LEN];
        for attempt in 0..=retries {
            io.exec(&Cdb::new(0, 0, 0, INFO_LEN as u32).0, Dir::In, &mut buf)?;
            if buf[4..8] != NOT_READY {
                let code = buf[0];
                return Ok(ScsiLcd {
                    io,
                    info: from_scsi(code, serial),
                    code,
                });
            }
            if attempt < retries {
                std::thread::sleep(Duration::from_secs(3));
            }
        }
        Err(Error::NotReady)
    }

    /// Send one raw RGB565 frame (no header), chunked as `F5 01 01 idx`.
    pub fn send(&mut self, rgb565: &[u8]) -> Result<()> {
        for (i, chunk) in rgb565.chunks(chunk_len(self.code)).enumerate() {
            let mut data = chunk.to_vec();
            self.io.exec(
                &Cdb::new(1, 1, i as u8, chunk.len() as u32).0,
                Dir::Out,
                &mut data,
            )?;
        }
        Ok(())
    }
}

pub use win::Disk;

mod win {
    use super::{Dir, PassThrough};
    use std::io;
    use std::mem::{offset_of, size_of};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetLogicalDrives, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::Storage::IscsiDisc::{
        IOCTL_SCSI_PASS_THROUGH_DIRECT, SCSI_PASS_THROUGH_DIRECT,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    #[repr(C)]
    struct Sptd {
        sptd: SCSI_PASS_THROUGH_DIRECT,
        sense: [u8; 32],
    }

    /// A volume opened as `\\.\X:`.
    pub struct Disk {
        handle: HANDLE,
        pub path: String,
    }

    impl Disk {
        pub fn open(letter: char) -> io::Result<Disk> {
            let path = format!(r"\\.\{letter}:");
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            // SAFETY: valid NUL-terminated path; handle checked below.
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(Disk { handle, path })
        }

        /// Drive letters present on the system.
        pub fn letters() -> Vec<char> {
            // SAFETY: no arguments.
            let mask = unsafe { GetLogicalDrives() };
            (0..26)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| (b'A' + i as u8) as char)
                .collect()
        }
    }

    impl PassThrough for Disk {
        fn exec(&mut self, cdb: &[u8], dir: Dir, data: &mut [u8]) -> io::Result<()> {
            // SAFETY: plain-old-data struct, zero is a valid bit pattern.
            let mut req: Sptd = unsafe { std::mem::zeroed() };
            let s = &mut req.sptd;
            s.Length = size_of::<SCSI_PASS_THROUGH_DIRECT>() as u16;
            s.TargetId = 1; // as coded in USBLCD.exe
            s.CdbLength = cdb.len() as u8;
            s.SenseInfoLength = 32;
            s.DataIn = match dir {
                Dir::Out => 0,
                Dir::In => 1,
                Dir::None => 2,
            };
            s.DataTransferLength = if dir == Dir::None {
                0
            } else {
                data.len() as u32
            };
            s.TimeOutValue = 10;
            s.DataBuffer = data.as_mut_ptr().cast();
            s.SenseInfoOffset = offset_of!(Sptd, sense) as u32;
            s.Cdb[..cdb.len()].copy_from_slice(cdb);
            let mut returned = 0u32;
            let ptr = (&mut req as *mut Sptd).cast();
            let size = size_of::<Sptd>() as u32;
            // USBLCD.exe retried on ERROR_GEN_FAILURE (31); one retry here.
            for attempt in 0..2 {
                // SAFETY: req and data outlive the synchronous call.
                let ok = unsafe {
                    DeviceIoControl(
                        self.handle,
                        IOCTL_SCSI_PASS_THROUGH_DIRECT,
                        ptr,
                        size,
                        ptr,
                        size,
                        &mut returned,
                        std::ptr::null_mut(),
                    )
                };
                if ok != 0 {
                    return if req.sptd.ScsiStatus == 0 {
                        Ok(())
                    } else {
                        Err(io::Error::other(format!(
                            "scsi status {:#x}",
                            req.sptd.ScsiStatus
                        )))
                    };
                }
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(31) || attempt == 1 {
                    return Err(err);
                }
            }
            unreachable!()
        }
    }

    // SAFETY: the handle is exclusively owned and only used through &mut self.
    unsafe impl Send for Disk {}

    impl Drop for Disk {
        fn drop(&mut self) {
            // SAFETY: handle owned by self.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        log: Vec<(Vec<u8>, Dir, usize)>,
        vendor: &'static [u8; 8],
        code: u8,
    }

    impl PassThrough for Fake {
        fn exec(&mut self, cdb: &[u8], dir: Dir, data: &mut [u8]) -> std::io::Result<()> {
            self.log.push((cdb.to_vec(), dir, data.len()));
            if cdb[0] == 0x12 {
                data[8..16].copy_from_slice(self.vendor);
            } else if cdb[1] == 0 {
                data[0] = self.code;
            }
            Ok(())
        }
    }

    #[test]
    fn cdb_layout() {
        let c = Cdb::new(1, 1, 2, 0x9600);
        assert_eq!(
            c.0,
            [0xF5, 1, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x96, 0, 0]
        );
        assert_eq!(c.crc(), crc32fast::hash(&c.0));
    }

    #[test]
    fn chunks_320x240() {
        let io = Fake {
            log: vec![],
            vendor: b"Xsail   ",
            code: 0x32,
        };
        let mut lcd = ScsiLcd::open(io, "S".into(), 0).unwrap();
        assert_eq!(lcd.info.fbl, 0x32);
        lcd.send(&vec![0u8; 153_600]).unwrap();
        let lens: Vec<_> = lcd.io.log[2..]
            .iter()
            .map(|(c, d, n)| (c[3], *d, *n))
            .collect();
        assert_eq!(
            lens,
            vec![
                (0, Dir::Out, 0xE100),
                (1, Dir::Out, 0xE100),
                (2, Dir::Out, 0x9600)
            ]
        );
    }

    #[test]
    fn chunks_320x320_and_vendor_gate() {
        let io = Fake {
            log: vec![],
            vendor: b"Xsail   ",
            code: 0x64,
        };
        let mut lcd = ScsiLcd::open(io, String::new(), 0).unwrap();
        lcd.send(&vec![0u8; 204_800]).unwrap();
        assert_eq!(lcd.io.log.len(), 2 + 4);
        assert_eq!(lcd.io.log[5].2, 0x2000);

        let io = Fake {
            log: vec![],
            vendor: b"Samsung ",
            code: 0x64,
        };
        let Err(err) = ScsiLcd::open(io, String::new(), 0) else {
            panic!("gate must reject")
        };
        assert!(matches!(err, Error::Unsupported(_)));
    }
}
