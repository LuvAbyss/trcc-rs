//! The official HWiNFO's shared memory (`HWiNFO_SENS_SM2`), published when "Shared Memory
//! Support" is on in its settings. Read only: HWiNFO is started and configured by the user.
//! Layout (packed, little-endian) from HWiNFO's public SDK header `hwisenssm2.h`.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
    MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
};

use crate::{hwinfo::keep, Kind, Reading};

const NAMES: [&str; 2] = ["Global\\HWiNFO_SENS_SM2", "HWiNFO_SENS_SM2"];
/// "HWiS"; HWiNFO writes "DEAD" when it stops sharing.
const SIGNATURE: u32 = u32::from_le_bytes(*b"HWiS");
/// HWiNFO stopped updating (closed, or the free version's 12-hour limit) after this long.
const STALE_SECS: i64 = 15;

pub(crate) struct Sm2 {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

// The handles are only used from the sensor thread that owns this value.
unsafe impl Send for Sm2 {}

impl Sm2 {
    /// Opens HWiNFO's mapping, or None when it is not running or not sharing.
    pub(crate) fn open() -> Option<Sm2> {
        NAMES.iter().find_map(|n| {
            let name: Vec<u16> = n.encode_utf16().chain([0]).collect();
            // SAFETY: plain Win32 calls; every handle is checked and released in Drop.
            unsafe {
                let mapping = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
                if mapping.is_null() {
                    return None;
                }
                let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
                if view.Value.is_null() {
                    CloseHandle(mapping);
                    return None;
                }
                let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                VirtualQuery(view.Value, &mut info, std::mem::size_of_val(&info));
                Some(Sm2 { mapping, view, len: info.RegionSize })
            }
        })
    }

    /// Fresh readings, or None once HWiNFO stops updating (then drop this and reopen later).
    pub(crate) fn poll(&self) -> Option<Vec<Reading>> {
        // SAFETY: the view is `len` readable bytes for as long as `self` lives.
        let mem = unsafe { std::slice::from_raw_parts(self.view.Value as *const u8, self.len) };
        let (polled, readings) = parse_sm2(mem)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        (now - polled < STALE_SECS).then_some(readings)
    }
}

impl Drop for Sm2 {
    fn drop(&mut self) {
        // SAFETY: handles came from the matching Open/Map calls in `open`.
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.mapping);
        }
    }
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// NUL-terminated text in a fixed field (HWiNFO writes the system code page; labels are ASCII).
fn text_at(b: &[u8], at: usize, len: usize) -> Option<String> {
    let f = b.get(at..at + len)?;
    let n = f.iter().position(|&c| c == 0).unwrap_or(len);
    Some(String::from_utf8_lossy(&f[..n]).into_owned())
}

/// Parses the mapping: its poll time (Unix seconds) and the readings, named as TRCC's helper
/// names them (sensor group lowercased, original labels) so default slots resolve.
pub(crate) fn parse_sm2(b: &[u8]) -> Option<(i64, Vec<Reading>)> {
    if u32_at(b, 0)? != SIGNATURE {
        return None;
    }
    let polled = i64::from_le_bytes(b.get(12..20)?.try_into().ok()?);
    let field = |i: usize| u32_at(b, 20 + 4 * i).map(|v| v as usize);
    let (s_off, s_size, s_num) = (field(0)?, field(1)?, field(2)?);
    let (r_off, r_size, r_num) = (field(3)?, field(4)?, field(5)?);
    let sensors: Vec<String> = (0..s_num)
        .map(|i| text_at(b, s_off + i * s_size + 8, 128).map(|s| s.to_lowercase()))
        .collect::<Option<_>>()?;
    let mut out = Vec::new();
    for i in 0..r_num {
        let at = r_off + i * r_size;
        let kind = match u32_at(b, at)? {
            1 => Kind::Temperature,
            3 => Kind::Fan,
            5 => Kind::Power,
            6 => Kind::Clock,
            7 => Kind::Usage,
            8 => Kind::Other,
            _ => continue, // none, voltage, current: not shown by TRCC
        };
        let Some(device) = sensors.get(u32_at(b, at + 4)? as usize) else { continue };
        let name = text_at(b, at + 12, 128)?;
        if !keep(kind, &name) {
            continue;
        }
        let unit = text_at(b, at + 268, 16)?;
        let mut value = f64::from_le_bytes(b.get(at + 284..at + 292)?.try_into().ok()?);
        if kind == Kind::Temperature && unit.ends_with('F') {
            value = (value - 32.) * 5. / 9.;
        }
        out.push(Reading { device: device.clone(), name, kind, value });
    }
    Some((polled, out))
}
