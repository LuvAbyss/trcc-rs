//! Fallback when TRCC's HWiNFO helper is unavailable: what Windows reports without a driver.
//! Readings use HWiNFO's names so the default slots still resolve. NVIDIA GPUs also get
//! temperature, load, clocks and power through NVML; no CPU temperatures or fans.

use std::time::Instant;

use sysinfo::{Networks, System};

use crate::{Kind, Reading};

pub(crate) struct Basic {
    sys: System,
    nets: Networks,
    at: Instant,
    nvml: Option<crate::nvml::Nvml>,
}

impl Basic {
    pub(crate) fn new() -> Basic {
        let mut sys = System::new();
        sys.refresh_cpu_all();
        Basic {
            sys,
            nets: Networks::new_with_refreshed_list(),
            at: Instant::now(),
            nvml: crate::nvml::Nvml::open(),
        }
    }

    pub(crate) fn poll(&mut self) -> Vec<Reading> {
        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        self.nets.refresh(true);
        let secs = self.at.elapsed().as_secs_f64().max(0.001);
        self.at = Instant::now();
        const MB: f64 = 1024.0 * 1024.0;
        let (mut up, mut dl, mut total_up, mut total_dl) = (0u64, 0u64, 0u64, 0u64);
        for n in self.nets.values() {
            up += n.transmitted();
            dl += n.received();
            total_up += n.total_transmitted();
            total_dl += n.total_received();
        }
        let total = self.sys.total_memory() as f64;
        let avail = self.sys.available_memory() as f64;
        let r = |device: &str, name: &str, kind, value| Reading {
            device: device.into(),
            name: name.into(),
            kind,
            value,
        };
        let mut out = vec![
            r("cpu", "Total CPU Usage", Kind::Usage, self.sys.global_cpu_usage() as f64),
            r("system", "Physical Memory Load", Kind::Other, if total > 0.0 { (total - avail) / total * 100.0 } else { 0.0 }),
            r("system", "Physical Memory Used", Kind::Other, (total - avail) / MB),
            r("system", "Physical Memory Available", Kind::Other, avail / MB),
            r("network", "Current UP rate", Kind::Other, up as f64 / 1024.0 / secs),
            r("network", "Current DL rate", Kind::Other, dl as f64 / 1024.0 / secs),
            r("network", "Total UP", Kind::Other, total_up as f64 / MB),
            r("network", "Total DL", Kind::Other, total_dl as f64 / MB),
        ];
        if let Some(c) = self.sys.cpus().first() {
            out.push(r("cpu", "Core 0 Clock", Kind::Clock, c.frequency() as f64));
        }
        if let Some(n) = &self.nvml {
            out.extend(n.poll());
        }
        out
    }
}
