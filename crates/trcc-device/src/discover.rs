//! One-shot enumeration of every supported device. Hot-plug = call [`discover`] again (the
//! original rescanned on `DBT_DEVNODES_CHANGED` and every second in USBLCDNEW).

use hidapi::HidApi;
use rusb::{Context, Device};

use crate::bulk::{self, BulkLcd};
use crate::hid::{self, Hid};
use crate::ids::Family;
use crate::panel::{Panel, Payload};
use crate::{Error, Result};

/// A device seen on the bus, not yet opened.
pub enum Found {
    Bulk(Device<Context>, Family),
    Hid(String, Family),
    Scsi(String),
}

impl Found {
    /// Stable identity while plugged in (bus/address, HID path or disk path).
    pub fn key(&self) -> String {
        match self {
            Found::Bulk(d, f) => format!("{f:?}@{}-{}", d.bus_number(), d.address()),
            Found::Hid(p, _) => p.clone(),
            Found::Scsi(p) => format!("scsi:{p}"),
        }
    }

    pub fn family(&self) -> Family {
        match self {
            Found::Bulk(_, f) | Found::Hid(_, f) => *f,
            Found::Scsi(_) => Family::Scsi,
        }
    }
}

/// Enumerate bulk, HID and (when `scsi`) SCSI candidates. SCSI probing opens
/// volumes, so callers scan it less often.
pub fn discover(ctx: &Context, api: &mut HidApi, scsi: bool) -> Vec<Found> {
    let mut out: Vec<Found> = bulk::scan(ctx)
        .into_iter()
        .map(|(d, f)| Found::Bulk(d, f))
        .collect();
    if let Err(e) = api.refresh_devices() {
        log::warn!("hid refresh: {e}");
    }
    out.extend(hid::scan(api).into_iter().map(|(p, f)| Found::Hid(p, f)));
    // 0416:5302 is either HID- or WinUSB-bound; libusb also lists HID-bound units (Windows HID
    // backend), where bulk transfers time out. Prefer HID when it is present.
    // shortcut: assumes one 5302 unit or all bound the same way; mixed setups lose the bulk one.
    if out
        .iter()
        .any(|f| matches!(f, Found::Hid(_, Family::HidLcd)))
    {
        out.retain(|f| !matches!(f, Found::Bulk(_, Family::BulkH)));
    }
    if !scsi {
        return out;
    }
    out.extend(
        crate::scsi::Disk::letters()
            .into_iter()
            .map(|l| Found::Scsi(l.to_string())),
    );
    out
}

enum Link {
    Bulk(BulkLcd),
    Hid(Hid),
    Scsi(crate::scsi::ScsiLcd<crate::scsi::Disk>),
}

/// An opened LCD with its panel model; send frames built by [`Panel::frame`] / [`Panel::rgb565`].
pub struct LcdDevice {
    link: Link,
    pub panel: Panel,
    pub info: crate::DeviceInfo,
}

impl LcdDevice {
    pub fn open(found: &Found, api: &HidApi) -> Result<LcdDevice> {
        let (link, info) = match found {
            Found::Bulk(d, f) => {
                let b = BulkLcd::open(d, *f)?;
                let info = b.info.clone();
                (Link::Bulk(b), info)
            }
            Found::Hid(path, Family::HidLcd) => {
                let h = Hid::open(api, path, Family::HidLcd)?;
                let info = h.info.clone();
                (Link::Hid(h), info)
            }
            Found::Hid(..) => return Err(Error::Unsupported("not an LCD")),
            Found::Scsi(letter) => {
                let disk = crate::scsi::Disk::open(letter.chars().next().unwrap_or('?'))?;
                let s = crate::scsi::ScsiLcd::open(disk, letter.clone(), 10)?;
                let info = s.info.clone();
                (Link::Scsi(s), info)
            }
        };
        Ok(LcdDevice {
            link,
            panel: Panel::from_info(&info),
            info,
        })
    }

    /// Send a frame already rotated to panel order. `payload` must match [`Panel::encoding`].
    pub fn send(&mut self, payload: Payload) -> Result<()> {
        match &mut self.link {
            Link::Bulk(b) => b.send(&self.panel.frame(payload)),
            Link::Hid(h) => h.send_frame(&self.panel.frame(payload)),
            Link::Scsi(s) => match payload {
                Payload::Rgb565(d) => s.send(d),
                Payload::Jpeg(_) => Err(Error::Unsupported("SPI panels take RGB565")),
            },
        }
    }

    /// Fan speed from fan-LCD HID models, if a status report is pending.
    pub fn poll_fan(&self) -> Option<u32> {
        match &self.link {
            Link::Hid(h) if self.panel.fan_lcd => h.poll_fan(),
            _ => None,
        }
    }
}
