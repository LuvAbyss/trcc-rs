//! HID transport (UsbHid.dll, spec §4): LED controllers (0416:8001), HID LCD (0416:5302),
//! secondary screen presence (0418:5304).

use std::ffi::CString;
use std::time::Duration;

use hidapi::{HidApi, HidDevice};

use crate::header::handshake20;
use crate::ids::Family;
use crate::info::{parse_hid, parse_hid_status, DeviceInfo};
use crate::{led, Error, Result};

const HANDSHAKE_TIMEOUT_MS: i32 = 1000;

pub struct Hid {
    dev: HidDevice,
    pub family: Family,
    pub info: DeviceInfo,
    pub path: String,
}

impl Hid {
    /// Open by hidapi path and handshake. 0418:5304 has no handshake (presence only).
    pub fn open(api: &HidApi, path: &str, family: Family) -> Result<Hid> {
        let c = CString::new(path).map_err(|_| Error::Unsupported("hid path"))?;
        let dev = api.open_path(&c)?;
        let mut me = Hid {
            dev,
            family,
            info: DeviceInfo {
                family,
                fbl: 0,
                mode: 0,
                pm: 0,
                sub: 0,
                serial: String::new(),
            },
            path: path.to_owned(),
        };
        if family == Family::HidSecondary {
            me.info.fbl = 257;
            me.info.mode = 257;
            me.info.pm = 257;
            me.info.sub = 1;
            me.info.serial = path
                .chars()
                .filter(|c| c.is_ascii_hexdigit())
                .collect::<String>()
                .to_uppercase();
            return Ok(me);
        }
        me.write_report(&handshake20(20))?;
        let mut buf = vec![0u8; family.hid_report_len() + 1];
        loop {
            let n = me.dev.read_timeout(&mut buf, HANDSHAKE_TIMEOUT_MS)?;
            if n == 0 {
                return Err(Error::Handshake("hid timeout"));
            }
            // 5302 can also emit status reports ([12]==8); skip until the info reply.
            if let Some(info) = parse_hid(family, &buf[..n], path) {
                if family == Family::HidLed || buf[12] == 1 {
                    me.info = info;
                    return Ok(me);
                }
            }
        }
    }

    /// One output report: report ID 0 + `payload` zero padded to the report length.
    fn write_report(&self, payload: &[u8]) -> Result<()> {
        let len = self.family.hid_report_len();
        let mut r = vec![0u8; len + 1];
        let n = payload.len().min(len);
        r[1..1 + n].copy_from_slice(&payload[..n]);
        self.dev.write(&r)?;
        Ok(())
    }

    /// LED colours, already wire ordered and scaled (see [`led::scale`]). The original held the
    /// device busy for 30 ms after the last chunk.
    pub fn send_led(&self, colors: &[[u8; 3]]) -> Result<()> {
        for r in led::reports(&led::message(colors)) {
            self.dev.write(&r)?;
        }
        std::thread::sleep(Duration::from_millis(30));
        Ok(())
    }

    /// LCD frame (20-byte header + payload) split into 512-byte reports.
    pub fn send_frame(&self, frame: &[u8]) -> Result<()> {
        for chunk in frame.chunks(512) {
            self.write_report(chunk)?;
        }
        Ok(())
    }

    /// Non-blocking poll for the 5302 status report; returns fan speed (fan-LCD models).
    pub fn poll_fan(&self) -> Option<u32> {
        let mut buf = [0u8; 513];
        let n = self.dev.read_timeout(&mut buf, 0).ok()?;
        parse_hid_status(&buf[..n])
    }
}

/// Paths of all attached HID-family devices. Keyboard collections (`mi_01` + `kbd`) are skipped
/// like `DeviceDiscovery.FindTargetDevice`.
pub fn scan(api: &HidApi) -> Vec<(String, Family)> {
    api.device_list()
        .filter_map(|d| {
            let family = Family::hid(d.vendor_id(), d.product_id())?;
            let path = d.path().to_string_lossy().into_owned();
            let lower = path.to_lowercase();
            (!(lower.contains("mi_01") && lower.contains("kbd"))).then_some((path, family))
        })
        .collect()
}
