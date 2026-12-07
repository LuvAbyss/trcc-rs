//! TRCC's HWiNFO bridge. `HWINFO.exe` fills the first MiB of the 2 MiB `shareMemory_SysInfo`
//! mapping with NUL-terminated ASCII: a header naming each sensor group, then
//! `{"<group>":[{"<name>":{"type":"<t>","value":"<v>"}},...],...}`. Group keys repeat, so this
//! is scanned rather than parsed as a JSON object.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

use crate::{Kind, Reading};

const NAME: &str = "shareMemory_SysInfo";
const MAP_SIZE: u32 = 2 << 20;
const VIEW_SIZE: usize = 1 << 20;
const MARKER: &str = "HWi32_GetNumberOfDetectedSensors";
/// Identical text this many polls in a row means the helper died.
const STALE_POLLS: u32 = 5;
const MAX_SPAWNS: u32 = 3;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) struct HwInfo {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    helper: Option<PathBuf>,
    pub(crate) child: Option<Child>,
    /// Kill-on-close job: the helper we start exits with us.
    pub(crate) job: HANDLE,
    last: Vec<u8>,
    same: u32,
    pub(crate) spawns: u32,
    spawned_at: Option<Instant>,
}

// The handles are only used from the sensor thread that owns this value.
unsafe impl Send for HwInfo {}

impl HwInfo {
    /// Creates or opens the mapping, as the original's `MemoryMappedFile.CreateOrOpen`.
    pub(crate) fn open(helper: Option<PathBuf>) -> Option<HwInfo> {
        Self::open_named(NAME, helper)
    }

    /// `open` on another mapping name; tests use a private one.
    pub(crate) fn open_named(map: &str, helper: Option<PathBuf>) -> Option<HwInfo> {
        let name: Vec<u16> = map.encode_utf16().chain([0]).collect();
        // SAFETY: plain Win32 calls; every handle is checked and released in Drop.
        unsafe {
            let mapping = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                MAP_SIZE,
                name.as_ptr(),
            );
            if mapping.is_null() {
                log::warn!("sensors: cannot create {NAME}");
                return None;
            }
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, VIEW_SIZE);
            if view.Value.is_null() {
                CloseHandle(mapping);
                return None;
            }
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !job.is_null() {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of_val(&info) as u32,
                );
            }
            Some(HwInfo {
                mapping,
                view,
                helper,
                child: None,
                job,
                last: Vec::new(),
                same: 0,
                spawns: 0,
                spawned_at: None,
            })
        }
    }

    fn text(&self) -> Vec<u8> {
        // SAFETY: the view is VIEW_SIZE readable bytes for as long as `self` lives.
        let all = unsafe { std::slice::from_raw_parts(self.view.Value as *const u8, VIEW_SIZE) };
        let n = all.iter().position(|&b| b == 0).unwrap_or(VIEW_SIZE);
        all[..n].to_vec()
    }

    /// Fresh readings, or None while the helper is absent, starting or dead.
    pub(crate) fn poll(&mut self) -> Option<Vec<Reading>> {
        let text = self.text();
        let live = text.len() > MARKER.len()
            && text[..text.len().min(100)].windows(MARKER.len()).any(|w| w == MARKER.as_bytes());
        if live && text == self.last {
            self.same += 1;
        } else {
            self.same = 0;
        }
        self.last = text;
        if live && self.same < STALE_POLLS {
            return Some(parse(&String::from_utf8_lossy(&self.last)));
        }
        self.ensure_helper();
        None
    }

    fn ensure_helper(&mut self) {
        let settling = self
            .spawned_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(15));
        if settling {
            return; // starting up, or failed fast: retry no sooner than 15 s after the last start
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill(); // started but never published, or went stale
        }
        let Some(exe) = self.helper.clone() else { return };
        if self.spawns >= MAX_SPAWNS {
            return;
        }
        self.spawns += 1;
        self.spawned_at = Some(Instant::now());
        let mut cmd = Command::new(&exe);
        // it prints status and ends with "Press any key" on failure: give it nothing to block on
        cmd.creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir); // HWiNFO64.dll sits beside it
        }
        match cmd.spawn() {
            Ok(child) => {
                if !self.job.is_null() {
                    // SAFETY: both handles are valid; failure only loses kill-on-exit.
                    unsafe { AssignProcessToJobObject(self.job, child.as_raw_handle() as HANDLE) };
                }
                log::info!("sensors: started {}", exe.display());
                self.child = Some(child);
            }
            Err(e) => log::warn!("sensors: cannot start {}: {e}", exe.display()),
        }
    }
}

impl Drop for HwInfo {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
        }
        // SAFETY: handles came from the matching Create/Map calls in `open`.
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.mapping);
            if !self.job.is_null() {
                CloseHandle(self.job);
            }
        }
    }
}

/// Reads a JSON string starting at the opening quote; returns it and the index after it.
fn string_at(b: &[u8], q: usize) -> Option<(String, usize)> {
    let mut out = Vec::new();
    let mut i = q + 1;
    while i < b.len() {
        match b[i] {
            b'"' => return Some((String::from_utf8_lossy(&out).into_owned(), i + 1)),
            b'\\' if i + 1 < b.len() => {
                out.push(b[i + 1]);
                i += 2;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    None
}

fn next_non_ws(b: &[u8], mut i: usize) -> Option<(u8, usize)> {
    while i < b.len() {
        if !b[i].is_ascii_whitespace() {
            return Some((b[i], i));
        }
        i += 1;
    }
    None
}

/// The original's filter: no per-core temperatures (`ToLower().Contains("core ")`), no usage
/// named with "core ".
pub(crate) fn keep(kind: Kind, name: &str) -> bool {
    match kind {
        Kind::Temperature => !name.to_lowercase().contains("core "),
        Kind::Usage => !name.contains("core "),
        _ => true,
    }
}

/// Parses the helper's text. Keeps the original's filters: no voltages or currents, no
/// per-core temperatures (`ToLower().Contains("core ")`), no usage named with "core ".
pub fn parse(text: &str) -> Vec<Reading> {
    let b = text.as_bytes();
    let Some(mut i) = text.find('{') else {
        return Vec::new();
    };
    let mut device = String::new();
    let mut out = Vec::new();
    while let Some(q) = b[i..].iter().position(|&c| c == b'"').map(|p| p + i) {
        let Some((key, end)) = string_at(b, q) else { break };
        let Some((b':', colon)) = next_non_ws(b, end) else {
            i = end;
            continue;
        };
        match next_non_ws(b, colon + 1) {
            Some((b'[', at)) => {
                device = key;
                i = at + 1;
            }
            Some((b'{', at)) => {
                // {"type":"<t>","value":"<v>"}; strings may hold any character
                let (mut ty, mut val) = (String::new(), String::new());
                let mut j = at + 1;
                let mut close = b.len();
                while let Some((b'"', k)) = next_non_ws(b, j) {
                    let Some((field, e1)) = string_at(b, k) else { break };
                    let Some((b':', c)) = next_non_ws(b, e1) else { break };
                    let Some((b'"', v)) = next_non_ws(b, c + 1) else { break };
                    let Some((value, e2)) = string_at(b, v) else { break };
                    match field.as_str() {
                        "type" => ty = value,
                        "value" => val = value,
                        _ => {}
                    }
                    match next_non_ws(b, e2) {
                        Some((b',', p)) => j = p + 1,
                        Some((b'}', p)) => {
                            close = p;
                            break;
                        }
                        _ => break,
                    }
                }
                i = (close + 1).min(b.len());
                let Some(kind) = Kind::from_type(&ty) else { continue };
                if !keep(kind, &key) {
                    continue;
                }
                if let Ok(value) = val.trim().parse::<f64>() {
                    out.push(Reading {
                        device: device.clone(),
                        name: key,
                        kind,
                        value,
                    });
                }
            }
            _ => i = colon + 1,
        }
    }
    out
}
