//! Product names for the sidebar (`UCDevice.ADDUserButton`, spec §1.3). Unknown codes fall back
//! to a generic label with the panel size.

use crate::ids::Family;
use crate::info::DeviceInfo;
use crate::panel::Panel;

pub fn led_name(pm: u32) -> &'static str {
    match pm {
        1 => "FROZEN HORIZON PRO",
        2 => "FROZEN MAGIC PRO",
        3 => "AX120 DIGITAL",
        16 => "PA120 DIGITAL",
        23 => "RK120 DIGITAL",
        32 => "AK120 Digital",
        48 => "LF8",
        49 | 96 => "LF10",
        80 => "LF12",
        112 => "LC2",
        128 => "LC1",
        129 => "LF11",
        144 => "LF15",
        160 => "LF13",
        176 => "LF25",
        208 => "CZ1",
        _ => "KVMALED C6",
    }
}

fn hid_lcd_name(fbl: u32, sub: u32) -> Option<&'static str> {
    Some(match fbl {
        36 => "AS120 VISION",
        49..=51 => "FROZEN WARFRAME",
        52 => "BA120 VISION",
        53 if sub == 1 => "LC03",
        53 => "LF20",
        54 if sub == 2 => "LC13",
        54 if sub == 3 || sub == 4 => "CORE VISION",
        54 => "LC5",
        58 if sub == 0 => "FROZEN WARFRAME SE",
        58 => "LM26",
        59 if sub <= 1 => "LC7",
        59 if sub == 4 => "LC18",
        59 => "LC9",
        60 => "LC15",
        100 => "FROZEN WARFRAME PRO",
        101 => "ELITE VISION",
        128 => "LM24",
        _ => return None,
    })
}

fn usb_lcd_name(pm: u32, sub: u32) -> Option<&'static str> {
    Some(match (pm, sub) {
        (4, 0) => "LM32",
        (4, 1) => "HYPER VISION",
        (4, 2) => "RP130 VISION",
        (4, 3) => "LM16SE",
        (4, 4) => "LF10V",
        (4, 5) | (4, 7) => "LM19SE",
        (4, 6) => "LF014",
        (5, _) => "Mjolnir VISION",
        (63 | 64, 0) => "FROZEN WARFRAME PRO",
        (63 | 64, 1) => "LM22",
        (63 | 64, 2) => "LM27",
        (63 | 64, 3) => "LM30",
        (63 | 64, 4) => "RX1",
        (65 | 66, 0) => "ELITE VISION",
        (65 | 66, 1) => "LF14",
        (65 | 66, 2) => "LD7",
        (65 | 66, 3) => "LD11",
        (68, _) => "LM24",
        (69, 2) => "LD9",
        (129, _) => "GRAND VISION",
        _ => return None,
    })
}

/// Sidebar label for an LCD.
pub fn lcd_name(info: &DeviceInfo, panel: &Panel) -> String {
    let known = match info.family {
        Family::HidLcd | Family::BulkH => hid_lcd_name(info.fbl, info.sub),
        Family::Scsi => None,
        _ => usb_lcd_name(info.pm, info.sub),
    };
    known
        .map(str::to_owned)
        .unwrap_or_else(|| format!("LCD {}x{}", panel.width, panel.height))
}
