//! libusb bulk transport per family (USBLCDNEW.exe, spec §7). Needs the device bound to WinUSB /
//! libusbK (as the original LibUsbDotNet helper did).

use std::time::Duration;

use rusb::{Context, Device, DeviceHandle, UsbContext};

use crate::header::{ali_header, handshake20, handshake_87ad, handshake_ali, handshake_ly};
use crate::ids::Family;
use crate::info::{parse_bulk, DeviceInfo};
use crate::packet::packetize;
use crate::{Error, Result};

const EP_IN: u8 = 0x81;
/// The original used 100 ms timeouts; the handshake is given a little more slack here since we
/// write then read sequentially instead of overlapping the two transfers.
const T_SHORT: Duration = Duration::from_millis(100);
const T_HANDSHAKE: Duration = Duration::from_millis(500);
const T_LONG: Duration = Duration::from_millis(1000);

pub struct BulkLcd {
    handle: DeviceHandle<Context>,
    pub family: Family,
    pub info: DeviceInfo,
    ep_out: u8,
}

fn ep_out(family: Family) -> u8 {
    match family {
        Family::Bulk87AD => 0x01,
        Family::Ly => 0x09, // WriteEndpointID.Ep09 as decompiled; unverified on hardware
        _ => 0x02,
    }
}

impl BulkLcd {
    /// Open, claim interface 0 and run the family handshake.
    pub fn open(device: &Device<Context>, family: Family) -> Result<BulkLcd> {
        let handle = device.open()?;
        if handle.active_configuration().ok() != Some(1) {
            handle.set_active_configuration(1)?;
        }
        handle.claim_interface(0)?;
        let mut me = BulkLcd {
            handle,
            family,
            info: DeviceInfo {
                family,
                fbl: 0,
                mode: 0,
                pm: 0,
                sub: 0,
                serial: String::new(),
            },
            ep_out: ep_out(family),
        };
        me.info = me.handshake()?;
        if me.info.serial.is_empty() {
            // 87AD without a serial: the original used the libusb instance id.
            me.info.serial = format!("{:03}-{:03}", device.bus_number(), device.address());
        }
        Ok(me)
    }

    fn handshake(&mut self) -> Result<DeviceInfo> {
        let (out, in_len) = match self.family {
            Family::Bulk87AD => (handshake_87ad().to_vec(), 1024),
            Family::BulkH => (handshake20(512), 512),
            Family::Ali => (handshake_ali(), 1024),
            Family::Ly => (handshake_ly(2048), 512),
            Family::Ly1 => (handshake_ly(512), 511),
            _ => return Err(Error::Unsupported("not a bulk family")),
        };
        std::thread::sleep(Duration::from_millis(50));
        self.handle.write_bulk(self.ep_out, &out, T_HANDSHAKE)?;
        let mut buf = vec![0u8; in_len];
        let n = self.handle.read_bulk(EP_IN, &mut buf, T_HANDSHAKE)?;
        buf.truncate(n);
        parse_bulk(self.family, &buf).ok_or(Error::Handshake("bulk reply"))
    }

    fn write_all(&self, mut data: &[u8], timeout: Duration) -> Result<()> {
        while !data.is_empty() {
            let n = self.handle.write_bulk(self.ep_out, data, timeout)?;
            if n == 0 {
                return Err(Error::Short("bulk write"));
            }
            data = &data[n..];
        }
        Ok(())
    }

    /// Send one frame as built by [`crate::Panel::frame`] (header + payload; raw RGB565 for ALi).
    pub fn send(&mut self, frame: &[u8]) -> Result<()> {
        match self.family {
            Family::Bulk87AD => {
                self.write_all(frame, T_LONG)?;
                if frame.len().is_multiple_of(512) {
                    self.handle.write_bulk(self.ep_out, &[], T_SHORT)?;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Family::BulkH => {
                let mut buf = frame.to_vec();
                buf.resize(frame.len().div_ceil(512) * 512, 0);
                self.write_all(&buf, T_LONG)?;
                std::thread::sleep(Duration::from_millis(1));
            }
            Family::Ali => {
                let mut buf = ali_header(1, 1, frame.len() as u32).to_vec();
                buf.extend_from_slice(frame);
                self.write_all(&buf, T_LONG)?;
                let mut ack = [0u8; 16];
                self.handle.read_bulk(EP_IN, &mut ack, T_LONG)?;
            }
            Family::Ly => {
                let packets = packetize(payload(frame, 64)?, false);
                for chunk in packets.chunks(4096) {
                    self.write_all(chunk, T_LONG)?;
                }
                let mut ack = [0u8; 512];
                self.handle.read_bulk(EP_IN, &mut ack, T_LONG)?;
            }
            Family::Ly1 => {
                let packets = packetize(payload(frame, 20)?, true);
                self.write_all(&packets, T_LONG)?;
                let mut ack = [0u8; 511];
                self.handle.read_bulk(EP_IN, &mut ack, T_LONG)?;
            }
            _ => return Err(Error::Unsupported("not a bulk family")),
        }
        Ok(())
    }
}

/// Payload after a TRCC header, length taken from the header like the helper did.
fn payload(frame: &[u8], header: usize) -> Result<&[u8]> {
    let at = if header == 64 { 60 } else { 16 };
    let len = frame
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        .ok_or(Error::Short("frame header"))?;
    frame
        .get(header..header + len)
        .ok_or(Error::Short("frame payload"))
}

impl Drop for BulkLcd {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(0);
    }
}

/// All attached bulk-family devices (opening is left to the caller).
pub fn scan(ctx: &Context) -> Vec<(Device<Context>, Family)> {
    let Ok(list) = ctx.devices() else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|d| {
            let desc = d.device_descriptor().ok()?;
            Family::bulk(desc.vendor_id(), desc.product_id()).map(|f| (d, f))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_from_header() {
        let mut f = crate::header::header64(2, 1, 1, 2, 3).to_vec();
        f.extend_from_slice(&[7, 8, 9, 0xEE]);
        assert_eq!(payload(&f, 64).unwrap(), &[7, 8, 9]);
        assert!(payload(&f[..60], 64).is_err());
    }
}
