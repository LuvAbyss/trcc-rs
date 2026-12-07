//! System sensors, read the way TRCC does: its bundled `HWINFO.exe` helper publishes every
//! HWiNFO reading as text in the `shareMemory_SysInfo` mapping (UCSystemInfo.timer_event).
//! A running official HWiNFO with "Shared Memory Support" on is read first (`sm2`).
//! When neither is there, a sysinfo fallback covers CPU load/clock, memory and network.

mod basic;
mod hwinfo;
mod nvml;
mod sm2;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

pub use hwinfo::parse;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Temperature,
    Fan,
    Clock,
    Usage,
    Power,
    Other,
}

impl Kind {
    /// HWiNFO type names; voltage and current are not shown by TRCC.
    fn from_type(t: &str) -> Option<Kind> {
        Some(match t {
            "temperature" => Kind::Temperature,
            "fan" => Kind::Fan,
            "clock" => Kind::Clock,
            "usage" => Kind::Usage,
            "power" => Kind::Power,
            "other" => Kind::Other,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// HWiNFO sensor group, e.g. "cpu [#0]: amd ryzen 7 5700x3d".
    pub device: String,
    pub name: String,
    pub kind: Kind,
    pub value: f64,
}

impl Reading {
    /// Display unit. "other" readings carry none in HWiNFO, so it is inferred from the name.
    pub fn unit(&self) -> &'static str {
        match self.kind {
            Kind::Temperature => "°C",
            Kind::Fan => "RPM",
            Kind::Clock => "MHz",
            Kind::Usage => "%",
            Kind::Power => "W",
            Kind::Other => {
                let n = self.name.as_str();
                if n.starts_with("Current UP") || n.starts_with("Current DL") {
                    "KB/s"
                } else if n.ends_with(" Rate") || n.contains("Bandwidth") {
                    "MB/s"
                } else if n.ends_with("Load") || n.ends_with("Usage") || n.contains("[% of") {
                    "%"
                } else if n.starts_with("Total UP")
                    || n.starts_with("Total DL")
                    || n.ends_with(" Total")
                    || n.starts_with("Total Host")
                    || (n.contains("Memory")
                        && ["Available", "Used", "Allocated", "Committed", "Dedicated", "Dynamic"]
                            .iter()
                            .any(|w| n.ends_with(w)))
                {
                    "MB"
                } else if n.starts_with("Framerate") {
                    "FPS"
                } else if n == "Frame Time" {
                    "ms"
                } else {
                    ""
                }
            }
        }
    }
}

/// Where readings came from on the last poll.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    HwInfo,
    Basic,
}

/// Polls once a second on its own thread (the original's 1000 ms timer).
pub struct Sensors {
    rx: Receiver<(Source, Vec<Reading>)>,
}

impl Sensors {
    /// `helper`: path to TRCC's `HWINFO.exe`, if found. It is started only when no other
    /// instance is already publishing.
    pub fn start(helper: Option<PathBuf>) -> Sensors {
        let (tx, rx) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("sensors".into())
            .spawn(move || {
                let mut hw = hwinfo::HwInfo::open(helper);
                let mut sm2: Option<sm2::Sm2> = None;
                let mut basic = basic::Basic::new();
                loop {
                    // a running HWiNFO that shares memory first: then TRCC's helper is not started
                    if sm2.is_none() {
                        sm2 = sm2::Sm2::open();
                    }
                    let shared = sm2.as_ref().and_then(|s| s.poll());
                    if shared.is_none() {
                        sm2 = None; // closed or stopped sharing: reopen on a later poll
                    }
                    let frame = match shared {
                        Some(r) => (Source::HwInfo, r),
                        None => match hw.as_mut().and_then(|h| h.poll()) {
                            Some(r) => (Source::HwInfo, r),
                            None => (Source::Basic, basic.poll()),
                        },
                    };
                    if tx.send(frame).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1000));
                }
            })
            .expect("spawn sensor thread");
        Sensors { rx }
    }

    /// Latest frame since the last call, if any.
    pub fn latest(&self) -> Option<(Source, Vec<Reading>)> {
        self.rx.try_iter().last()
    }
}

/// Finds TRCC's helper: `TRCC_HWINFO`, next to this exe or a few folders up (dev builds sit in
/// `trcc-rs/target/<profile>`), then the default install folders.
pub fn find_helper() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TRCC_HWINFO") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let mut candidates: Vec<PathBuf> = exe.ancestors().skip(1).take(5).map(|d| d.join("HWINFO.exe")).collect();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(pf) = std::env::var_os(var) {
            candidates.push(PathBuf::from(pf).join("TRCC").join("HWINFO.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}
