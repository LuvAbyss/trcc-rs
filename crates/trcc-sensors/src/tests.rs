use crate::{parse, Kind};

const SAMPLE: &str = concat!(
    "HWi32_GetNumberOfDetectedSensors:\ncpu [#0]: x\n",
    r#"{"cpu [#0]: x":[{"Core 0 VID":{"type":"voltage","value":"1.1"}},"#,
    r#"{"Core 0 Clock (perf #1/2)":{"type":"clock","value":"4042.71"}},"#,
    r#"{"Core0 (CCD1)":{"type":"temperature","value":"41.1"}},"#,
    r#"{"Core 1 Temp":{"type":"temperature","value":"40"}},"#,
    r#"{"CPU (Tctl/Tdie)":{"type":"temperature","value":"49.125000"}}],"#,
    r#""drive: a [c:]":[{"Read Rate":{"type":"other","value":"0.5"}}],"#,
    r#""drive: b [e:]":[{"Read Rate":{"type":"other","value":"2.0"}}],"#,
    r#""network: nic":[{"Current DL rate":{"type":"other","value":"16.9"}}],"#,
    r#""board":[{"CPU":{"type":"fan","value":"1642.0"}},{"Name \"q\"":{"type":"power","value":"3"}}]}"#,
);

#[test]
fn parses_groups_types_and_filters() {
    let r = parse(SAMPLE);
    let names: Vec<_> = r.iter().map(|x| (x.device.as_str(), x.name.as_str())).collect();
    assert_eq!(
        names,
        [
            ("cpu [#0]: x", "Core 0 Clock (perf #1/2)"),
            ("cpu [#0]: x", "Core0 (CCD1)"),
            ("cpu [#0]: x", "CPU (Tctl/Tdie)"),
            ("drive: a [c:]", "Read Rate"),
            ("drive: b [e:]", "Read Rate"),
            ("network: nic", "Current DL rate"),
            ("board", "CPU"),
            ("board", "Name \"q\""),
        ]
    );
    assert_eq!(r[2].value, 49.125);
    assert_eq!(r[6].kind, Kind::Fan);
    assert_eq!(r[4].unit(), "MB/s");
    assert_eq!(r[5].unit(), "KB/s");
}

#[test]
fn empty_or_garbage_is_empty() {
    assert!(parse("").is_empty());
    assert!(parse("HWi32 header only").is_empty());
    assert!(parse(r#"{"x":[{"y":{"type":"usage","value":"#).is_empty());
}

/// `TRCC_HWINFO_DUMP=<file> cargo test -p trcc-sensors -- --ignored --nocapture`
#[test]
#[ignore]
fn real_dump() {
    let p = std::env::var("TRCC_HWINFO_DUMP").expect("TRCC_HWINFO_DUMP");
    let r = parse(&std::fs::read_to_string(p).unwrap());
    for x in &r {
        println!("{:<12?} {:<40} {:>12.2} {}", x.kind, x.name, x.value, x.unit());
    }
    assert!(r.len() > 20);
}

/// Spawn path against `examples/fake_helper.rs` on a private mapping (never touches the
/// real `shareMemory_SysInfo`): start, publish, hang, respawn, kill-on-exit.
/// `cargo build -p trcc-sensors --example fake_helper`, then
/// `cargo test -p trcc-sensors -- --ignored spawn_ --nocapture`
#[test]
#[ignore]
fn spawn_publish_respawn_and_exit_kill() {
    use crate::hwinfo::HwInfo;
    use std::time::{Duration, Instant};

    // `cargo build -p trcc-sensors --example fake_helper` puts it here; TRCC_FAKE_HELPER overrides
    let helper = std::env::var_os("TRCC_FAKE_HELPER").map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/examples/fake_helper.exe")
    });
    assert!(helper.is_file(), "build it first: {}", helper.display());
    let map = format!("trcc_spawn_test_{}", std::process::id());
    // SAFETY (edition 2021): set before any helper starts; the helper inherits them.
    std::env::set_var("TRCC_FAKE_MAP", &map);
    std::env::set_var("TRCC_FAKE_FREEZE", "3");
    let alive = |pid: u32| {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains("fake_helper")
    };
    let mut hw = HwInfo::open_named(&map, Some(helper)).expect("mapping");
    let wait = |hw: &mut HwInfo, secs: u64, not: Option<&str>| -> Option<String> {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(secs) {
            if let Some(r) = hw.poll() {
                if Some(r[0].device.as_str()) != not {
                    return Some(r[0].device.clone());
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        None
    };

    // 1. nothing published: poll spawns the helper, readings follow
    assert!(hw.poll().is_none());
    assert_eq!(hw.spawns, 1);
    let first = wait(&mut hw, 10, None).expect("helper never published");
    let pid1 = hw.child.as_ref().unwrap().id();
    assert_eq!(first, format!("cpu pid {pid1}"));
    println!("spawned pid {pid1}, publishing");

    // 2. helper hangs at 3 s: stale after 5 identical polls, killed and replaced once the
    //    15 s settle window since its start has passed
    let second = wait(&mut hw, 40, Some(&first)).expect("no respawn after hang");
    let pid2 = hw.child.as_ref().unwrap().id();
    assert_ne!(pid1, pid2);
    assert_eq!(hw.spawns, 2);
    assert!(!alive(pid1), "hung helper {pid1} still running");
    println!("hung {pid1} replaced by {pid2} ({second})");

    // 3. exit without Drop (as at process exit): closing the job kills the helper
    unsafe { windows_sys::Win32::Foundation::CloseHandle(hw.job) };
    hw.job = std::ptr::null_mut();
    hw.child = None; // forget it: no explicit kill
    std::thread::sleep(Duration::from_millis(1000));
    assert!(!alive(pid2), "helper {pid2} outlived its job");
    println!("job close killed {pid2}");
}

/// Runs on any PC: an NVIDIA GPU reports through NVML, others report nothing.
#[test]
fn basic_reads_nvml_when_present() {
    let mut b = crate::basic::Basic::new();
    let r = b.poll();
    let gpu: Vec<_> = r.iter().filter(|x| x.name.starts_with("GPU")).collect();
    println!("{gpu:?}");
    if std::path::Path::new(r"C:\Windows\System32\nvml.dll").exists() {
        assert!(gpu.iter().any(|x| x.name == "GPU Temperature" && x.value > 0.0));
    }
}

/// A synthetic `HWiNFO_SENS_SM2` mapping: header, two sensors, five readings.
#[test]
fn parses_hwinfo_shared_memory() {
    const S_SIZE: usize = 8 + 128 * 3;
    const R_SIZE: usize = 316 + 128 + 16;
    let (s_off, r_off) = (44, 44 + 2 * S_SIZE);
    let mut b = vec![0u8; r_off + 5 * R_SIZE];
    let put = |b: &mut Vec<u8>, at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    put(&mut b, 0, b"HWiS");
    put(&mut b, 12, &1_700_000_000i64.to_le_bytes());
    for (i, v) in [s_off, S_SIZE, 2, r_off, R_SIZE, 5].into_iter().enumerate() {
        put(&mut b, 20 + 4 * i, &(v as u32).to_le_bytes());
    }
    put(&mut b, s_off + 8, b"CPU [#0]: AMD Ryzen 7 5700X3D: Enhanced");
    put(&mut b, s_off + S_SIZE + 8, b"GPU [#0]: NVIDIA GeForce RTX 3080");
    type Row = (u32, u32, &'static [u8], &'static [u8], f64); // type, sensor, label, unit, value
    let rows: [Row; 5] = [
        (1, 0, b"CPU (Tctl/Tdie)", "°C".as_bytes(), 49.5),
        (1, 0, b"Core 0 Temp", "°C".as_bytes(), 40.0), // per-core: filtered
        (2, 0, b"CPU Core Voltage", b"V", 1.1),        // voltage: skipped
        (1, 1, b"GPU Temperature", "°F".as_bytes(), 122.0),
        (3, 1, b"GPU Fan1", b"RPM", 1200.0),
    ];
    for (i, (t, s, label, unit, v)) in rows.into_iter().enumerate() {
        let at = r_off + i * R_SIZE;
        put(&mut b, at, &t.to_le_bytes());
        put(&mut b, at + 4, &s.to_le_bytes());
        put(&mut b, at + 12, label);
        put(&mut b, at + 268, unit);
        put(&mut b, at + 284, &v.to_le_bytes());
    }
    let (t, r) = crate::sm2::parse_sm2(&b).expect("parses");
    assert_eq!(t, 1_700_000_000);
    let got: Vec<_> = r.iter().map(|x| (x.device.as_str(), x.name.as_str(), x.kind, x.value)).collect();
    assert_eq!(
        got,
        [
            ("cpu [#0]: amd ryzen 7 5700x3d: enhanced", "CPU (Tctl/Tdie)", Kind::Temperature, 49.5),
            ("gpu [#0]: nvidia geforce rtx 3080", "GPU Temperature", Kind::Temperature, 50.0),
            ("gpu [#0]: nvidia geforce rtx 3080", "GPU Fan1", Kind::Fan, 1200.0),
        ]
    );
    put(&mut b, 0, b"DEAD");
    assert!(crate::sm2::parse_sm2(&b).is_none());
    assert!(crate::sm2::parse_sm2(&b[..10]).is_none());
}
