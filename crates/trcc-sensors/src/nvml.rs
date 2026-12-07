//! NVIDIA GPU readings through NVML (`nvml.dll`, installed with the NVIDIA driver), for when
//! TRCC's HWiNFO helper is not there. Loaded at run time: other GPUs simply get none.

use std::ffi::c_void;

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::{Kind, Reading};

type Dev = *mut c_void;
type Init = unsafe extern "C" fn() -> i32;
type Handle = unsafe extern "C" fn(u32, *mut Dev) -> i32;
type U32Of = unsafe extern "C" fn(Dev, u32, *mut u32) -> i32;
type Util = unsafe extern "C" fn(Dev, *mut [u32; 2]) -> i32;
type Power = unsafe extern "C" fn(Dev, *mut u32) -> i32;

pub(crate) struct Nvml {
    dev: Dev,
    temp: U32Of,
    clock: U32Of,
    util: Util,
    power: Power,
}

// SAFETY: the device handle is only used from the sensor thread that owns this value
unsafe impl Send for Nvml {}

impl Nvml {
    /// The first NVIDIA GPU, or None without an NVIDIA driver.
    pub(crate) fn open() -> Option<Nvml> {
        let name: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
        // SAFETY: nvml.dll stays loaded for the life of the process; the function types are
        // NVML's documented C signatures
        unsafe {
            let lib = LoadLibraryW(name.as_ptr());
            if lib.is_null() {
                return None;
            }
            let f = |n: &[u8]| GetProcAddress(lib, n.as_ptr());
            let init: Init = std::mem::transmute(f(b"nvmlInit_v2\0")?);
            let handle: Handle = std::mem::transmute(f(b"nvmlDeviceGetHandleByIndex_v2\0")?);
            if init() != 0 {
                return None;
            }
            let mut dev = std::ptr::null_mut();
            if handle(0, &mut dev) != 0 {
                return None;
            }
            let temp: U32Of = std::mem::transmute(f(b"nvmlDeviceGetTemperature\0")?);
            let clock: U32Of = std::mem::transmute(f(b"nvmlDeviceGetClockInfo\0")?);
            let util: Util = std::mem::transmute(f(b"nvmlDeviceGetUtilizationRates\0")?);
            let power: Power = std::mem::transmute(f(b"nvmlDeviceGetPowerUsage\0")?);
            Some(Nvml { dev, temp, clock, util, power })
        }
    }

    /// Readings named as HWiNFO names them, so the default slots resolve.
    pub(crate) fn poll(&self) -> Vec<Reading> {
        let r = |name: &str, kind, value: f64| Reading { device: "gpu [#0]: nvidia".into(), name: name.into(), kind, value };
        let mut out = Vec::new();
        let mut v = 0u32;
        let mut u = [0u32; 2];
        // SAFETY: valid device handle and out-pointers to locals
        unsafe {
            if (self.temp)(self.dev, 0, &mut v) == 0 {
                out.push(r("GPU Temperature", Kind::Temperature, v as f64));
            }
            if (self.util)(self.dev, &mut u) == 0 {
                out.push(r("GPU Core Load", Kind::Usage, u[0] as f64));
                out.push(r("GPU Memory Controller Load", Kind::Usage, u[1] as f64));
            }
            if (self.clock)(self.dev, 0, &mut v) == 0 {
                out.push(r("GPU Clock", Kind::Clock, v as f64));
            }
            if (self.clock)(self.dev, 2, &mut v) == 0 {
                out.push(r("GPU Memory Clock", Kind::Clock, v as f64));
            }
            if (self.power)(self.dev, &mut v) == 0 {
                out.push(r("GPU Power", Kind::Power, v as f64 / 1000.));
            }
        }
        out
    }
}
