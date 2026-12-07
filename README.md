# trcc-rs

A native Rust rewrite of **TRCC**, the control app for Thermalright cooler LCD and LED panels.
Windows only. The UI uses [GPUI](https://www.gpui.rs/); device I/O, rendering and video playback
are plain Rust with no .NET runtime.

> Unofficial. Not affiliated with or endorsed by Thermalright.

## Why

The original app is heavy, and playing a video on the LCD makes games stutter. This rewrite:

- prepares a video once (ffmpeg → small MJPEG clip) and plays it on a below-normal-priority
  thread, so a looping background costs almost no CPU;
- skips sending frames when nothing on the panel changed;
- casts part of the screen with DXGI Desktop Duplication (GPU downscale, ~5% of one core at
  ~12 fps on a 320x240 panel);
- animates the editor preview only while the app is in front.

## Features

- **LCD themes**: the original TRCC's themes and its overlay templates, plus your own.
- **Backgrounds**: picture, video, colour gradient, live screen cast (pick an area), or one of
  the original's cloud backgrounds (downloaded once).
- **Customize**: drag, resize and nudge layers on the preview; sensor readings, time, date,
  weekday and text; fonts, bold, alignment, outline, labels and units; overlay picture;
  layer visibility and order; undo/redo; starter layouts.
- **Theme files**: export and import folders, and import the original's `.tr` / `.lzt` files.
- **LED devices**: lighting modes, colours and sensor readouts.
- **Tray**: closing the window keeps trcc running in the tray, so the panels keep updating.
  Click the tray icon to show or hide the window; right-click it for **Exit**. Starting
  `trcc.exe` again brings back the running one.
- **Start with Windows**: switch on the About page. It adds a Task Scheduler logon task named
  `trcc-rs` that starts `trcc.exe --tray` elevated (no UAC prompt) and hidden in the tray. If
  the original TRCC also starts with Windows (task `TRCCAppStartup`), turn that off in the
  original, since both would drive the same panel.
- **Sensors** built in (CPU load, memory, network, NVIDIA GPU), plus every HWiNFO reading
  from a running [HWiNFO](https://www.hwinfo.com/) or the original's HWiNFO helper.

Tested on a FROZEN WARFRAME SE (HID 0416:5302, 320x240). Other panels use the same code paths
from the original's device tables but are untested. The secondary screen (0418:5304) is not
supported.

## Install

Download `trcc.exe` from [Releases](../../releases) and run it. That is all: no installer,
no runtime, no other files. It asks for administrator rights.

Built into Windows or the GPU driver, so nothing extra is needed:

- **Video backgrounds** are decoded by Windows Media Foundation (MP4/H.264, WMV, AVI, MOV,
  and MKV/HEVC where Windows has the codec). If `ffmpeg.exe` is on PATH or next to
  `trcc.exe`, it is used for formats Windows cannot read.
- **Sensors**: CPU load and clock, memory, network, and on NVIDIA GPUs temperature, load,
  clocks and power (NVML, part of the NVIDIA driver).

Optional, for CPU temperature, fans and every other sensor: a running
[HWiNFO](#full-sensors-hwinfo) with shared memory on, or, if the original TRCC is installed:

- its sensor helper `HWINFO.exe` adds CPU, drive and memory temperatures, fans and AMD GPU
  readings (see [Full sensors](#full-sensors-hwinfo));
- its data folder `C:\TRCCCAP\Data\USBLCD` adds its themes, the Online cloud backgrounds and
  the Overlays templates. Without it you get the built-in themes, and those two tabs say
  where their content comes from.

### Full sensors (HWiNFO)

CPU temperature and fan speeds need a kernel driver, which this project does not ship. Two
ways to get them; `trcc.exe` uses the first one it finds.

**Option A: HWiNFO (free).**

1. Download and install [HWiNFO](https://www.hwinfo.com/download/) (the 64-bit installer or
   portable version).
2. Start it, choose **Sensors-only**, open **Settings** (the gear in the sensor window) and
   tick **Shared Memory Support**. On the free version this turns itself off after 12 hours;
   tick it again, or use HWiNFO Pro.
3. Optional: in the same settings, tick **Auto Start** and **Minimize Sensors on Startup** so
   it runs in the tray with Windows.
4. Start `trcc.exe`. While HWiNFO is sharing, its readings are used and TRCC's helper is not
   started. If HWiNFO closes or stops sharing, `trcc.exe` switches to the next source within
   about 15 seconds.

Temperatures shown in °F by HWiNFO are converted to °C.

**Option B: the original TRCC's helper.** The original TRCC includes the driver through its
helper `HWINFO.exe` (Thermalright's, built on the licensed HWiNFO SDK). It cannot be
redistributed here, but you can get it from Thermalright:

1. Download the official TRCC installer from the
   [Thermalright support page](https://www.thermalright.com/support/download/) (TRCC
   Control Software, about 900 MB). Unzip it and run the setup. This also installs the
   original's themes and backgrounds into `C:\TRCCCAP\Data\USBLCD`.
2. Open the folder you installed TRCC to and find `HWINFO.exe` and `HWiNFO64.dll`.
3. Make `trcc.exe` find them, in one of these ways:
   - copy both files next to `trcc.exe`;
   - put `trcc.exe` in the original's install folder, or in a subfolder of it up to four
     levels deep;
   - install the original to `C:\Program Files\TRCC` or `C:\Program Files (x86)\TRCC`;
   - set the environment variable `TRCC_HWINFO` to the full path of `HWINFO.exe`.
4. Close the original TRCC (and remove it from startup if it starts with Windows). Both apps
   use the same helper and the same USB panel, so only one should run.
5. Start `trcc.exe`. It starts `HWINFO.exe` in the background with no window (it shows in
   Task Manager under Background processes as `HWINFO`) and closes it on exit. The first
   readings can take up to a minute while the helper scans the hardware.

If neither is running, `trcc.exe` keeps working with the built-in sensors.

## Build

Needs Rust (stable, MSVC toolchain) on Windows.

```powershell
cargo build --release -p trcc
```

The exe is `target\release\trcc.exe`. It links the C runtime statically and needs no
redistributable.

For development without the admin prompt (sensors fall back to basic):

```powershell
$env:TRCC_DEV_ASINVOKER = "1"; cargo build -p trcc
```

Tests: `cargo test --workspace`.

## Layout

| Path | What |
|---|---|
| `app/` | The GPUI app: shell, pages (dashboard, LCD, LED), theme files, screen cast |
| `crates/trcc-device` | USB HID / bulk / SCSI device discovery and wire formats |
| `crates/trcc-render` | Scene rendering for the LCD, video clip playback |
| `crates/trcc-media` | ffmpeg transcoding to MJPEG clips |
| `crates/trcc-sensors` | HWiNFO shared memory and helper readers, Windows fallback |
| `crates/trcc-led` | LED effects and settings |

## Data

- Your themes and the theme being edited: `%APPDATA%\trcc-rs\`
- Prepared video clips and downloads: `%LOCALAPPDATA%\trcc-rs\media\`

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your
option.
