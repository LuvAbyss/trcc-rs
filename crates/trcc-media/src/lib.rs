//! Video backgrounds, prepared once. The original TRCC ran ffmpeg to dump BMP files and drew
//! them through GDI while playing, which competes with games. Here a video is decoded a single
//! time per file, by Windows Media Foundation (built in) or, for formats Windows cannot read,
//! ffmpeg when one is installed, at below-normal priority, into a compact clip of JPEG frames
//! already scaled and cropped to the LCD canvas (`trcc_render::Clip` plays it back).
//! Clips are cached by source file, size and modification time, so a video is only
//! transcoded again when it changes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use trcc_render::{Clip, CLIP_FPS};

mod mf;

/// Longest stretch of a video that is kept (from its start).
// shortcut: fixed 10 min cap (~100 MB of cache at 320x240); make it a setting if asked.
pub const MAX_SECS: u32 = 600;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

pub const VIDEO_EXTS: [&str; 8] = ["mp4", "avi", "mkv", "mov", "webm", "wmv", "flv", "m4v"];
pub const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "bmp", "gif", "webp"];

fn ext_in(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn is_video(path: &Path) -> bool {
    ext_in(path, &VIDEO_EXTS)
}

pub fn is_image(path: &Path) -> bool {
    ext_in(path, &IMAGE_EXTS)
}

/// `TRCC_FFMPEG`, next to this exe or a few folders up, TRCC's install folders, then PATH.
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TRCC_FFMPEG") {
        return Some(PathBuf::from(p));
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        candidates.extend(exe.ancestors().skip(1).take(5).map(|d| d.join("ffmpeg.exe")));
    }
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(pf) = std::env::var_os(var) {
            candidates.push(PathBuf::from(pf).join("TRCC").join("ffmpeg.exe"));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join("ffmpeg.exe")));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// A ready clip and a still from it for the editor's preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub clip: PathBuf,
    pub poster: PathBuf,
    pub frames: usize,
}

/// One transcode in flight. Dropping it stops the decode.
pub struct Job {
    permille: Arc<AtomicU32>,
    rx: Receiver<Result<Prepared, String>>,
    child: Arc<Mutex<Option<Child>>>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    /// Prepares `src` for a `w`x`h` canvas, from the cache when it is already there.
    pub fn start(src: PathBuf, w: u32, h: u32) -> Job {
        let permille = Arc::new(AtomicU32::new(0));
        let child = Arc::new(Mutex::new(None));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (p, c, x) = (permille.clone(), child.clone(), cancel.clone());
        std::thread::Builder::new()
            .name("transcode".into())
            .spawn(move || {
                below_normal_priority();
                let r = prepare(&src, w, h, &p, &c, &x);
                if let Err(e) = &r {
                    log::warn!("video {}: {e}", src.display());
                }
                let _ = tx.send(r);
            })
            .expect("spawn transcode thread");
        Job { permille, rx, child, cancel }
    }

    /// 0.0..=1.0 through the transcode.
    pub fn progress(&self) -> f32 {
        self.permille.load(Ordering::Relaxed) as f32 / 1000.
    }

    /// The result, once.
    pub fn poll(&self) -> Option<Result<Prepared, String>> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(c) = self.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = c.kill();
        }
    }
}

pub fn cache_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("trcc-rs")
        .join("media")
}

/// Cache file stem for `src` at `w`x`h`; changes when the file does.
fn cache_key(src: &Path, w: u32, h: u32) -> Option<String> {
    let meta = std::fs::metadata(src).ok()?;
    let mut hs = DefaultHasher::new();
    (src, meta.len(), meta.modified().ok(), w, h, CLIP_FPS, MAX_SECS, 1u8).hash(&mut hs);
    let name = src.file_stem()?.to_string_lossy();
    let name: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    Some(format!("{name}-{w}x{h}-{:016x}", hs.finish()))
}

fn prepare(
    src: &Path,
    w: u32,
    h: u32,
    permille: &AtomicU32,
    child: &Mutex<Option<Child>>,
    cancel: &AtomicBool,
) -> Result<Prepared, String> {
    let key = cache_key(src, w, h).ok_or("cannot read the file")?;
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let clip = dir.join(format!("{key}.mjpg"));
    let poster = dir.join(format!("{key}.jpg"));
    if !clip.is_file() {
        let tmp = clip.with_extension("part");
        let r = mf::transcode(src, &tmp, w, h, permille, cancel);
        let r = match (r, find_ffmpeg()) {
            (Err(e), Some(ff)) if !cancel.load(Ordering::Relaxed) => {
                log::info!("Media Foundation: {e}; trying ffmpeg");
                transcode(&ff, src, &tmp, w, h, permille, child)
            }
            (r, _) => r,
        };
        if let Err(e) = r {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        std::fs::rename(&tmp, &clip).map_err(|e| e.to_string())?;
    }
    let mut c = Clip::open(&clip).map_err(|e| format!("clip unreadable: {e}"))?;
    if !poster.is_file() {
        // a frame ~1 s in: first frames are often black
        let i = (CLIP_FPS as usize).min(c.len() - 1);
        let still = c.frame(i).ok_or("first frames do not decode")?;
        image::DynamicImage::ImageRgba8(still.clone())
            .to_rgb8()
            .save(&poster)
            .map_err(|e| e.to_string())?;
    }
    permille.store(1000, Ordering::Relaxed);
    Ok(Prepared {
        clip,
        poster,
        frames: c.len(),
    })
}

fn transcode(
    ffmpeg: &Path,
    src: &Path,
    out: &Path,
    w: u32,
    h: u32,
    permille: &AtomicU32,
    child: &Mutex<Option<Child>>,
) -> Result<(), String> {
    let tmp = out;
    let vf = format!(
        "fps={CLIP_FPS},scale={w}:{h}:force_original_aspect_ratio=increase:flags=bilinear,crop={w}:{h}"
    );
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-threads", "2", "-t"])
        .arg(MAX_SECS.to_string())
        .arg("-i")
        .arg(src)
        .args(["-an", "-sn", "-dn", "-vf", &vf])
        .args(["-c:v", "mjpeg", "-q:v", "4", "-pix_fmt", "yuvj420p", "-threads", "2"])
        .args(["-f", "mjpeg", "-progress", "pipe:1", "-nostats"])
        .arg(tmp)
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut proc = cmd.spawn().map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    let stdout = proc.stdout.take();
    let stderr = proc.stderr.take();
    *child.lock().unwrap_or_else(|e| e.into_inner()) = Some(proc);

    // stderr: "Duration: 00:01:02.50" for progress, and the last lines for errors
    let duration_ms = Arc::new(AtomicU32::new(0));
    let d = duration_ms.clone();
    let err_tail = std::thread::spawn(move || {
        let mut tail = Vec::new();
        for line in BufReader::new(stderr?).lines().map_while(Result::ok) {
            if let Some(ms) = parse_duration(&line) {
                d.store(ms.min(MAX_SECS * 1000), Ordering::Relaxed);
            }
            tail.push(line);
            if tail.len() > 4 {
                tail.remove(0);
            }
        }
        Some(tail.join(" | "))
    });
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            // "out_time_us=12345678" (also printed as out_time_ms, in µs too)
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<u64>().ok()) {
                let total_ms = duration_ms.load(Ordering::Relaxed) as u64;
                if let Some(p) = us.checked_div(total_ms) {
                    permille.store(p.min(999) as u32, Ordering::Relaxed); // µs / ms = permille
                }
            }
        }
    }
    let status = child
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .map(|mut c| c.wait());
    let tail = err_tail.join().ok().flatten().unwrap_or_default();
    match status {
        Some(Ok(s)) if s.success() => Ok(()),
        Some(Ok(_)) => Err(if tail.is_empty() { "ffmpeg failed".into() } else { tail }),
        _ => Err("cancelled".into()),
    }
}

/// Decoding is a background job: it must not take CPU from a game.
fn below_normal_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    // SAFETY: changes only this thread's priority
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Milliseconds from ffmpeg's `  Duration: 00:01:02.50, start: ...` line.
fn parse_duration(line: &str) -> Option<u32> {
    let rest = line.trim_start().strip_prefix("Duration: ")?;
    let hms = rest.split(',').next()?;
    let mut parts = hms.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(((h * 3600. + m * 60. + s) * 1000.) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_line() {
        assert_eq!(
            parse_duration("  Duration: 00:01:02.50, start: 0.000000, bitrate: 1 kb/s"),
            Some(62_500)
        );
        assert_eq!(parse_duration("  Duration: N/A, bitrate: N/A"), None);
        assert_eq!(parse_duration("Stream #0:0"), None);
    }

    #[test]
    fn kinds() {
        assert!(is_video(Path::new("a/B.MP4")));
        assert!(is_image(Path::new("x.webp")));
        assert!(!is_video(Path::new("x.png")));
    }

    /// Media Foundation on a real video: `TRCC_VIDEO=<file.mp4> cargo test -p trcc-media -- --ignored mf`.
    #[test]
    #[ignore]
    fn mf_decodes_real_video() {
        let src = PathBuf::from(std::env::var_os("TRCC_VIDEO").expect("TRCC_VIDEO"));
        let out = std::env::temp_dir().join(format!("trcc-mf-{}.mjpg", std::process::id()));
        let (p, c) = (AtomicU32::new(0), AtomicBool::new(false));
        let t = std::time::Instant::now();
        mf::transcode(&src, &out, 320, 240, &p, &c).unwrap();
        let mut clip = Clip::open(&out).unwrap();
        println!("{} frames in {:?}", clip.len(), t.elapsed());
        assert!(clip.len() > CLIP_FPS as usize);
        assert_eq!(clip.frame(clip.len() / 2).unwrap().dimensions(), (320, 240));
        clip.frame(clip.len() / 2).unwrap().save(out.with_extension("png")).unwrap();
        println!("middle frame: {}", out.with_extension("png").display());
        std::fs::remove_file(&out).ok();
    }

    /// Real ffmpeg on a generated test video (`TRCC_FFMPEG` or found as the app would).
    #[test]
    #[ignore]
    fn transcodes_generated_video() {
        let ff = find_ffmpeg().expect("ffmpeg");
        let dir = std::env::temp_dir().join(format!("trcc-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("test.mp4");
        let ok = Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=duration=3:size=640x360:rate=30")
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let job = Job::start(src.clone(), 320, 240);
        let r = loop {
            if let Some(r) = job.poll() {
                break r;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let p = r.unwrap();
        assert_eq!(p.frames, 3 * CLIP_FPS as usize);
        let mut c = Clip::open(&p.clip).unwrap();
        assert_eq!(c.frame(0).unwrap().dimensions(), (320, 240));
        assert!(p.poster.is_file());
        // second run comes from the cache
        let again = Job::start(src, 320, 240);
        let r2 = loop {
            if let Some(r) = again.poll() {
                break r;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(r2.unwrap(), p);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_file(&p.clip).ok();
        std::fs::remove_file(&p.poster).ok();
    }
}
