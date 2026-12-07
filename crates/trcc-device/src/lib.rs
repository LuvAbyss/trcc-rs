//! Thermalright LCD/LED device protocols, ported from TRCC + USBLCDNEW.exe + UsbHid.dll + USBLCD.exe.
//!
//! Layering (spec: `docs/spec/devices.md`):
//! - pure wire formats: [`header`], [`pixel`], [`packet`], [`led`], [`scsi::Cdb`]
//! - device identification: [`ids`], [`info`] (handshake reply -> [`info::DeviceInfo`])
//! - panel model: [`panel`] (FormCZTVInit rules -> resolution, encoding, rotation, frame bytes)
//! - transports: [`bulk`] (libusb), [`hid`] (hidapi), [`scsi`] (pass-through), [`discover`]
//!
//! Unlike the original there is no helper process or shared memory: TRCC built the frame
//! (header + payload) and the helper only moved bytes; here [`panel::Panel::frame`] builds the same
//! bytes and a transport sends them directly.

pub mod bulk;
pub mod discover;
pub mod header;
pub mod hid;
pub mod ids;
pub mod info;
pub mod led;
pub mod names;
pub mod packet;
pub mod panel;
pub mod pixel;
pub mod scsi;

pub use discover::{discover, Found, LcdDevice};
pub use ids::Family;
pub use info::DeviceInfo;
pub use panel::{Panel, Payload, Rotation};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("usb: {0}")]
    Usb(#[from] rusb::Error),
    #[error("hid: {0}")]
    Hid(#[from] hidapi::HidError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("handshake rejected ({0})")]
    Handshake(&'static str),
    #[error("device not ready")]
    NotReady,
    #[error("short transfer: {0}")]
    Short(&'static str),
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Uppercase hex without separators, like `BitConverter.ToString(..).Replace("-", "")`.
pub(crate) fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
