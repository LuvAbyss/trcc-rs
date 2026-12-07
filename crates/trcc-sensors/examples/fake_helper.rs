//! Stand-in for TRCC's HWINFO.exe, for the spawn test (`tests::spawn_*`). Publishes to the
//! mapping named by `TRCC_FAKE_MAP` every 100 ms, then freezes (keeps running, stops
//! writing) after `TRCC_FAKE_FREEZE` seconds, like a hung helper.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, FILE_MAP_WRITE, PAGE_READWRITE,
};

fn main() {
    let map = std::env::var("TRCC_FAKE_MAP").expect("TRCC_FAKE_MAP");
    let freeze: u64 = std::env::var("TRCC_FAKE_FREEZE").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
    let name: Vec<u16> = map.encode_utf16().chain([0]).collect();
    // SAFETY: test helper; the view stays mapped until exit.
    let view = unsafe {
        let h = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, 2 << 20, name.as_ptr());
        assert!(!h.is_null());
        let v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 1 << 20);
        assert!(!v.Value.is_null());
        std::slice::from_raw_parts_mut(v.Value as *mut u8, 1 << 20)
    };
    let pid = std::process::id();
    let start = Instant::now();
    let mut n = 0u64;
    loop {
        if start.elapsed() < Duration::from_secs(freeze) {
            let text = format!(
                "HWi32_GetNumberOfDetectedSensors:\ncpu\n{{\"cpu pid {pid}\":[{{\"Total CPU Usage\":{{\"type\":\"usage\",\"value\":\"{n}.0\"}}}}]}}\0"
            );
            view[..text.len()].copy_from_slice(text.as_bytes());
        }
        n += 1;
        std::thread::sleep(Duration::from_millis(100));
    }
}
