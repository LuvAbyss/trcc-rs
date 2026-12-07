//! Theme files: export a theme to a self-contained folder, import one back, and import the
//! original TRCC's `.tr` export.
//!
//! An export folder holds `theme.json` plus copies of its background, video and overlay under
//! fixed names, so the folder can be zipped and shared. Imports copy media into
//! `%APPDATA%\trcc-rs\themes\<name>\`, so deleting the source folder keeps the theme working.

use std::io;
use std::path::{Path, PathBuf};

use crate::model::{ElementKind, Font, LcdTheme, OverlayElement};

const JSON: &str = "theme.json";

/// Writes `theme` into the new folder `dir`.
pub fn export(theme: &LcdTheme, dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut t = theme.clone();
    let copy = |src: &Option<PathBuf>, stem: &str| -> io::Result<Option<PathBuf>> {
        let Some(src) = src else { return Ok(None) };
        let ext = src.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        let name = PathBuf::from(format!("{stem}.{ext}"));
        std::fs::copy(src, dir.join(&name))?;
        Ok(Some(name))
    };
    t.bg_image = copy(&theme.bg_image, "background")?;
    t.bg_video = copy(&theme.bg_video, "video")?;
    t.mask = copy(&theme.mask, "overlay")?;
    t.user = true;
    std::fs::write(dir.join(JSON), serde_json::to_vec_pretty(&t).map_err(io::Error::other)?)
}

/// Loads a theme from our `theme.json` (or the folder holding it) or an original `.tr` file.
pub fn import(path: &Path) -> Result<LcdTheme, String> {
    let path = if path.is_dir() { path.join(JSON) } else { path.to_path_buf() };
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    let mut t = match ext.as_deref() {
        Some("json") => {
            let b = std::fs::read(&path).map_err(|e| e.to_string())?;
            let mut t: LcdTheme = serde_json::from_slice(&b).map_err(|e| format!("not a theme file: {e}"))?;
            let base = path.parent().unwrap_or(Path::new("."));
            let dest = store_dir(&t.name)?;
            for p in [&mut t.bg_image, &mut t.bg_video, &mut t.mask].into_iter().flatten() {
                let src = base.join(&*p);
                let to = dest.join(p.file_name().ok_or("bad media path")?);
                std::fs::copy(&src, &to).map_err(|e| format!("{}: {e}", src.display()))?;
                *p = to;
            }
            t
        }
        Some("tr") | Some("lzt") => {
            let b = std::fs::read(&path).map_err(|e| e.to_string())?;
            let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            read_tr(&b, &name)?
        }
        _ => return Err("Pick a theme.json, .tr or .lzt file".into()),
    };
    t.user = true;
    Ok(t)
}

/// `%APPDATA%\trcc-rs\themes\<name>\`, made fresh.
fn store_dir(name: &str) -> Result<PathBuf, String> {
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == ' ' { c } else { '_' })
        .collect();
    let root = PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA not set")?)
        .join("trcc-rs")
        .join("themes");
    let mut dir = root.join(safe.trim());
    let mut n = 2;
    while dir.exists() {
        dir = root.join(format!("{} {n}", safe.trim()));
        n += 1;
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// .NET `BinaryReader` over a byte slice.
struct Bin<'a>(&'a [u8]);

impl Bin<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8], String> {
        if self.0.len() < n {
            return Err("theme file is truncated".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }
    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    /// Length-prefixed (7-bit varint) UTF-8.
    fn string(&mut self) -> Result<String, String> {
        let mut len = 0usize;
        for shift in (0..35).step_by(7) {
            let b = self.u8()?;
            len |= ((b & 0x7f) as usize) << shift;
            if b & 0x80 == 0 {
                break;
            }
        }
        Ok(String::from_utf8_lossy(self.bytes(len)?).into_owned())
    }
    /// An `i32` length, then that many bytes; a negative or absurd length is corrupt.
    fn blob(&mut self) -> Result<&[u8], String> {
        let n = self.i32()?;
        usize::try_from(n).ok().filter(|&n| n <= self.0.len()).ok_or("theme file is corrupt")?;
        self.bytes(n as usize)
    }
}

/// A GDI font and colour as the original stores it.
struct FontRec {
    family: String,
    px: f32,
    bold: bool,
    color: u32,
}

impl Bin<'_> {
    fn font(&mut self) -> Result<FontRec, String> {
        let family = self.string()?;
        let size = self.f32()?;
        let style = self.u8()?;
        let unit = self.u8()?;
        self.u8()?; // GdiCharSet
        let [_, r, g, b] = [self.u8()?, self.u8()?, self.u8()?, self.u8()?];
        // GDI font units: 2 pixel, 3 point (at 96 dpi), 6 millimetre; the rest are rare
        let px = match unit {
            3 => size * 96. / 72.,
            6 => size * 96. / 25.4,
            _ => size,
        };
        Ok(FontRec { family, px, bold: style & 1 != 0, color: u32::from_be_bytes([0, r, g, b]) })
    }
}

/// One of the original's layers (`UCXiTongXianShiSub`): mode 0 reading, 1 time, 2 weekday,
/// 3 date, 4 text. `None` for custom readings and app icons, which have no counterpart.
/// `what` is (mode, sub-mode, reading group, reading slot); `at` the layer's centre.
fn layer(what: [i32; 4], at: (i32, i32), f: &FontRec, text: String) -> Option<OverlayElement> {
    let [mode, sub, main, slot] = what;
    let (x, y) = at;
    let (kind, format) = match mode {
        0 if main == 10000 => (ElementKind::Metric(20), 0),
        // CPU, GPU, memory, disk, network, fan, four readings each, same order as our slots
        0 if (0..6).contains(&main) && (1..=4).contains(&slot) => (ElementKind::Metric((main * 4 + slot - 1) as usize), 0),
        1 => (ElementKind::Time, usize::from(sub == 1)),
        2 => (ElementKind::Weekday, 0),
        3 => (ElementKind::Date, [2, 2, 3, 0, 1].get(sub as usize).copied().unwrap_or(2)),
        4 => (ElementKind::Text(text.into()), 0),
        _ => return None,
    };
    let mut el = OverlayElement::new(kind, x as f32, y as f32, f.px.round().max(6.), f.color);
    el.format = format;
    el.unit = !(mode == 0 && sub != 1); // the original shows the unit only for sub-mode 1
    el.font = font_named(&f.family);
    el.bold = f.bold;
    Some(el)
}

/// Layers and settings of a theme: `config1.dc`, and the start of `.tr` / `.lzt` files.
struct Config {
    elements: Vec<OverlayElement>,
    cast: Option<[i32; 4]>,
    mask_on: bool,
    mask_at: (f32, f32),
}

/// Cast region (if set), overlay on, overlay position.
type Tail = (Option<[i32; 4]>, bool, (f32, f32));

/// The settings after the layers, shared by both versions.
fn read_tail(r: &mut Bin) -> Result<Tail, String> {
    let _mode = r.i32()?;
    let _hide_border = r.bool()?;
    let region = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
    let mask_on = r.bool()?;
    let (mx, my) = (r.i32()?, r.i32()?);
    Ok((Some(region).filter(|r| r[2] > 0 && r[3] > 0), mask_on, (mx as f32, my as f32)))
}

/// `version` is the header byte: 221 (current) or 220 (TRCC before layers were free-form).
fn read_config(r: &mut Bin, version: u8) -> Result<Config, String> {
    match version {
        221 => {
            let show = r.bool()?;
            let mut elements = Vec::new();
            for _ in 0..r.i32()?.clamp(0, 1000) {
                let (mode, sub, x, y, main, slot) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?, r.i32()?, r.i32()?);
                let f = r.font()?;
                let text = r.string()?;
                elements.extend(layer([mode, sub, main, slot], (x, y), &f, text));
            }
            let _bg_on = r.bool()?;
            let cast_on = r.bool()?;
            let _direction = r.i32()?;
            let _ui_mode = r.i32()?;
            let (region, mask_on, mask_at) = read_tail(r)?;
            for el in &mut elements {
                el.hidden = !show;
            }
            Ok(Config { elements, cast: region.filter(|_| cast_on), mask_on, mask_at })
        }
        220 => {
            // fixed slots: a text, then CPU temp/clock/usage and GPU temp/clock/usage, each a
            // reading plus a "CPU"/"GPU" label (FormLCD.ReadSystemConfiguration, case 220)
            r.i32()?;
            r.i32()?;
            let text_on = r.bool()?;
            let show = r.bool()?;
            let on: Vec<bool> = (0..6).map(|_| r.bool()).collect::<Result<_, _>>()?;
            r.i32()?;
            let text = r.string()?;
            // (enabled, mode, main, slot, text) in file order
            let mut slots = vec![(text_on && !text.is_empty(), 4, 0, 0, text)];
            for (i, (main, slot)) in [(0, 1), (0, 3), (0, 2), (1, 1), (1, 3), (1, 2)].into_iter().enumerate() {
                slots.push((on[i], 0, main, slot, String::new()));
                slots.push((on[i], 4, 0, 0, if main == 0 { "CPU" } else { "GPU" }.into()));
            }
            let fonts: Vec<FontRec> = slots.iter().map(|_| r.font()).collect::<Result<_, _>>()?;
            let _bg_on = r.bool()?;
            let cast_on = r.bool()?;
            let _direction = r.i32()?;
            let _ui_mode = r.i32()?;
            let pos: Vec<(i32, i32)> = slots.iter().map(|_| Ok((r.i32()?, r.i32()?))).collect::<Result<_, String>>()?;
            r.string()?;
            let unit = r.bool()?;
            let (region, mask_on, mask_at) = read_tail(r)?;
            let mut elements: Vec<OverlayElement> = Vec::new();
            for (i, (enabled, mode, main, slot, text)) in slots.into_iter().enumerate() {
                if enabled {
                    let sub = if mode == 0 { i32::from(unit) } else { 0 };
                    elements.extend(layer([mode, sub, main, slot], pos[i], &fonts[i], text));
                }
            }
            // date, time and weekday come last
            let (dt_on, date_on, time_on) = (r.bool()?, r.bool()?, r.bool()?);
            let (date_fmt, time_fmt) = (r.i32()?, r.i32()?);
            let (date_at, time_at) = ((r.i32()?, r.i32()?), (r.i32()?, r.i32()?));
            let (date_font, time_font) = (r.font()?, r.font()?);
            let day_on = r.bool()?;
            let day_at = (r.i32()?, r.i32()?);
            let day_font = r.font()?;
            if dt_on && date_on {
                elements.extend(layer([3, date_fmt, 0, 0], date_at, &date_font, String::new()));
            }
            if dt_on && time_on {
                elements.extend(layer([1, time_fmt, 0, 0], time_at, &time_font, String::new()));
            }
            if dt_on && day_on {
                elements.extend(layer([2, 0, 0, 0], day_at, &day_font, String::new()));
            }
            // each reading repeats its "CPU"/"GPU" label; the copies at one spot draw as one
            let mut seen = Vec::new();
            elements.retain(|e| match &e.kind {
                ElementKind::Text(t) => {
                    let key = (t.clone(), e.x as i32, e.y as i32);
                    let new = !seen.contains(&key);
                    seen.push(key);
                    new
                }
                _ => true,
            });
            for el in &mut elements {
                el.hidden = !show;
            }
            Ok(Config { elements, cast: region.filter(|_| cast_on), mask_on, mask_at })
        }
        _ => Err("unknown theme format".into()),
    }
}

fn theme(name: &str, c: Config) -> LcdTheme {
    LcdTheme {
        name: name.to_string().into(),
        bg: (0x000000, 0x000000),
        bg_image: None,
        bg_video: None,
        mask: None,
        mask_on: c.mask_on,
        mask_at: Some(c.mask_at),
        cast: c.cast,
        elements: c.elements,
        user: true,
    }
}

fn decode(b: &[u8]) -> Result<image::DynamicImage, String> {
    image::load_from_memory(b).map_err(|e| format!("bad picture in theme: {e}"))
}

/// Animation frames (any image format) with cumulative end times, as a clip for the LCD.
/// Returns the clip bytes and the first frame.
fn frames_to_clip(frames: &[&[u8]], ends: &[i32]) -> Result<(Vec<u8>, image::DynamicImage), String> {
    let mut jpegs = Vec::new();
    let mut poster = None;
    for f in frames {
        let frame = decode(f)?.to_rgb8();
        let mut j = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 85)
            .encode_image(&frame)
            .map_err(|e| e.to_string())?;
        jpegs.push(j);
        poster.get_or_insert(frame);
    }
    let poster = poster.ok_or("animation has no frames")?;
    let mut clip = Vec::new();
    for i in resample(ends, trcc_render::CLIP_FPS) {
        clip.extend_from_slice(&jpegs[i]);
    }
    Ok((clip, poster.into()))
}

/// Animation as stored after the layers (in `.tr`) or in `Theme.zt` after its 220 byte:
/// a count, that many end times, then the frames.
fn read_frames<'a>(r: &mut Bin<'a>, n: i32) -> Result<(Vec<&'a [u8]>, Vec<i32>), String> {
    let n = usize::try_from(n).ok().filter(|&n| n <= 100_000).ok_or("theme file is corrupt")?;
    let ends = (0..n).map(|_| r.i32()).collect::<Result<Vec<_>, _>>()?;
    let mut frames = Vec::with_capacity(n);
    for _ in 0..n {
        let len = r.i32()?;
        let len = usize::try_from(len).ok().filter(|&l| l <= r.0.len()).ok_or("theme file is corrupt")?;
        let (a, b) = r.0.split_at(len);
        r.0 = b;
        frames.push(a);
    }
    Ok((frames, ends))
}

/// The original TRCC's export: `.tr` (header DD DC DD DC) or the older `.lzt` (DC DC DC DC),
/// with the overlay and background (picture or animation) inside.
fn read_tr(b: &[u8], name: &str) -> Result<LcdTheme, String> {
    let mut r = Bin(b);
    let version = match r.bytes(4)? {
        [221, 220, 221, 220] => 221,
        [220, 220, 220, 220] => 220,
        _ => return Err("not a TRCC theme file".into()),
    };
    let c = read_config(&mut r, version)?;
    r.bytes(10240)?; // reserved
    let mut t = theme(name, c);
    let dir = store_dir(name)?;
    let save = |img: &image::DynamicImage, file: &str| -> Result<PathBuf, String> {
        let p = dir.join(file);
        img.save(&p).map_err(|e| e.to_string())?;
        Ok(p)
    };
    let overlay = r.blob()?;
    if !overlay.is_empty() {
        t.mask = Some(save(&decode(overlay)?, "overlay.png")?); // centred on mask_at, as drawn there
    }
    let frames = r.i32()?;
    if frames == 0 {
        t.bg_image = Some(save(&decode(r.blob()?)?, "background.png")?);
    } else {
        let (frames, ends) = read_frames(&mut r, frames)?;
        let (clip, poster) = frames_to_clip(&frames, &ends)?;
        t.bg_image = Some(save(&poster, "background.png")?);
        let path = dir.join("video.mjpg");
        std::fs::write(&path, clip).map_err(|e| e.to_string())?;
        t.bg_video = Some(path);
    }
    Ok(t)
}

/// A theme folder of the original (`USBLCD\Theme<w><h>\<name>` or a `Web\zt<w><h>` template):
/// `config1.dc` layers, `00.png` background, `01.png` overlay, `Theme.zt` animation.
/// Pictures are used in place; an animation is converted once into the media cache.
pub fn load_folder(dir: &Path) -> Result<LcdTheme, String> {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let b = std::fs::read(dir.join("config1.dc")).map_err(|e| e.to_string())?;
    let mut r = Bin(&b);
    let version = r.u8()?;
    let mut t = theme(&name, read_config(&mut r, version)?);
    t.user = false;
    let bg = dir.join("00.png");
    t.bg_image = bg.exists().then_some(bg);
    let mask = dir.join("01.png");
    t.mask = mask.exists().then_some(mask);
    let zt = dir.join("Theme.zt");
    if let Ok(meta) = std::fs::metadata(&zt) {
        let stamp = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let cache = trcc_media::cache_dir();
        let clip = cache.join(format!("trcc-{name}-{stamp}.mjpg"));
        let poster = clip.with_extension("png");
        if !clip.exists() {
            let b = std::fs::read(&zt).map_err(|e| e.to_string())?;
            let mut r = Bin(&b);
            if r.u8()? != 220 {
                return Err("unknown Theme.zt format".into());
            }
            let n = r.i32()?;
            let (frames, ends) = read_frames(&mut r, n)?;
            let (bytes, first) = frames_to_clip(&frames, &ends)?;
            std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            first.save(&poster).map_err(|e| e.to_string())?;
            std::fs::write(&clip, bytes).map_err(|e| e.to_string())?;
        }
        t.bg_image = Some(poster);
        t.bg_video = Some(clip);
    }
    Ok(t)
}

/// The original's data folder for this panel size (`C:\TRCCCAP\Data\USBLCD`), if installed.
pub fn data_dir() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .and_then(|p| p.ancestors().last().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from(r"C:\"));
    let d = root.join("TRCCCAP").join("Data").join("USBLCD");
    d.is_dir().then_some(d)
}

/// The original's cloud backgrounds for a panel size: thumbnails `Web\<w><h>\<name>.png`,
/// sorted. The first letter of the name is the category.
pub fn cloud_thumbs(w: u32, h: u32) -> Vec<PathBuf> {
    let Some(dir) = data_dir().map(|d| d.join("Web").join(format!("{w}{h}"))) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .collect();
    v.sort();
    v
}

/// Where a cloud background's video is downloaded to (our cache, not the original's folder).
pub fn cloud_dest(w: u32, h: u32, name: &str) -> PathBuf {
    trcc_media::cache_dir().join(format!("cloud-{w}x{h}")).join(format!("{name}.mp4"))
}

/// The video for a cloud thumbnail if it is already on disk (downloaded by us or the original).
pub fn cloud_video(thumb: &Path, w: u32, h: u32) -> Option<PathBuf> {
    let name = thumb.file_stem()?.to_string_lossy();
    [thumb.with_extension("mp4"), cloud_dest(w, h, &name)].into_iter().find(|p| p.is_file())
}

/// Downloads a cloud background video from the original's server with Windows' `curl.exe`,
/// storing its size in `total` first so the caller can show progress from the `.part` file.
pub fn fetch_cloud(w: u32, h: u32, name: &str, total: &std::sync::atomic::AtomicU64) -> Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let url = format!("http://www.czhorde.cc/tr/bj{w}{h}/{name}.mp4");
    let dest = cloud_dest(w, h, name);
    let part = dest.with_extension("part");
    std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    let curl = || {
        let mut c = std::process::Command::new("curl.exe");
        c.creation_flags(NO_WINDOW).args(["-sSfL", "--max-time", "120"]);
        c
    };
    if let Ok(o) = curl().arg("-I").arg(&url).output() {
        let len = String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")))
            .filter_map(|(_, v)| v.trim().parse().ok())
            .next_back();
        total.store(len.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }
    let out = curl().arg("-o").arg(&part).arg(&url).output().map_err(|e| format!("cannot run curl.exe: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if msg.is_empty() { format!("download failed ({})", out.status) } else { msg });
    }
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Every theme folder under `dir` that loads, sorted by name.
pub fn load_folders(dir: &Path) -> Vec<LcdTheme> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("config1.dc").exists()).collect();
    dirs.sort();
    dirs.iter()
        .filter_map(|d| load_folder(d).map_err(|e| log::warn!("theme {}: {e}", d.display())).ok())
        .collect()
}

/// Which frame to show at each tick of a `fps` clip, from cumulative end times in ms.
/// Times that are missing or out of order fall back to one tick per frame.
fn resample(ends: &[i32], fps: u32) -> Vec<usize> {
    let total = ends.last().copied().unwrap_or(0);
    if total <= 0 || ends.windows(2).any(|w| w[1] < w[0]) {
        return (0..ends.len()).collect();
    }
    let ticks = ((total as u64 * fps as u64).div_ceil(1000)).clamp(1, 600 * fps as u64);
    let mut i = 0;
    (0..ticks)
        .map(|k| {
            let t = (k * 1000 / fps as u64) as i32;
            while i + 1 < ends.len() && ends[i] <= t {
                i += 1;
            }
            i
        })
        .collect()
}

fn font_named(family: &str) -> Font {
    let f = family.to_lowercase();
    Font::ALL
        .iter()
        .copied()
        .find(|x| f.contains(&x.family().to_lowercase()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &mut Vec<u8>, t: &str) {
        v.push(t.len() as u8);
        v.extend(t.as_bytes());
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut io::Cursor::new(&mut b), image::ImageFormat::Png)
            .unwrap();
        b.extend([0; 7]); // .NET GetBuffer() pads the stream
        b
    }

    /// A `.tr` laid out like the original's export: one CPU temp, one 12h clock, a 20x10
    /// overlay centred at (100, 50), a still background.
    fn sample_tr() -> Vec<u8> {
        let mut v = vec![221, 220, 221, 220, 1];
        v.extend(2i32.to_le_bytes());
        for (mode, sub, x, y, main, slot) in [(0, 1, 60, 70, 0, 1), (1, 1, 160, 120, 0, 1)] {
            for n in [mode, sub, x, y, main, slot] {
                v.extend(i32::to_le_bytes(n));
            }
            s(&mut v, "Microsoft YaHei");
            v.extend(18f32.to_le_bytes());
            v.extend([1, 3, 1, 255, 0x12, 0x34, 0x56]);
            s(&mut v, "");
        }
        v.extend([1, 0]);
        for n in [0, 0, 0] {
            v.extend(i32::to_le_bytes(n));
        }
        v.push(0);
        for n in [0, 0, 320, 240] {
            v.extend(i32::to_le_bytes(n));
        }
        v.push(1);
        v.extend(100i32.to_le_bytes());
        v.extend(50i32.to_le_bytes());
        v.extend([220; 10240]);
        let o = png(20, 10);
        v.extend((o.len() as i32).to_le_bytes());
        v.extend(o);
        v.extend(0i32.to_le_bytes());
        let bg = png(320, 240);
        v.extend((bg.len() as i32).to_le_bytes());
        v.extend(bg);
        v
    }

    #[test]
    fn reads_original_tr_and_round_trips_export() {
        let tmp = std::env::temp_dir().join(format!("trcc-theme-test-{}", std::process::id()));
        std::env::set_var("APPDATA", &tmp);
        let t = read_tr(&sample_tr(), "Old").unwrap();
        assert_eq!(t.elements.len(), 2);
        let (cpu, clock) = (&t.elements[0], &t.elements[1]);
        assert_eq!(cpu.kind, ElementKind::Metric(0));
        assert!(cpu.unit && cpu.bold);
        assert_eq!((cpu.x, cpu.y, cpu.size, cpu.color), (60., 70., 24., 0x123456));
        assert_eq!(cpu.font, Font::Segoe);
        assert_eq!((&clock.kind, clock.format), (&ElementKind::Time, 1));
        let mask = image::open(t.mask.as_ref().unwrap()).unwrap();
        assert_eq!((mask.width(), mask.height()), (20, 10));
        assert_eq!(t.mask_at, Some((100., 50.)));
        assert!(t.bg_image.as_ref().unwrap().exists() && t.bg_video.is_none());

        let out = tmp.join("export");
        export(&t, &out).unwrap();
        let back = import(&out).unwrap();
        assert_eq!(back.elements, t.elements);
        assert!(back.mask.unwrap().starts_with(tmp.join("trcc-rs").join("themes")));
        assert!(import(&tmp.join("nope.lzt")).is_err()); // missing file
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// `TRCC_TR=<file.tr> APPDATA=<scratch> cargo test -p trcc --bin trcc real_tr -- --ignored`
    #[test]
    #[ignore]
    fn real_tr() {
        let p = PathBuf::from(std::env::var_os("TRCC_TR").unwrap());
        let t = import(&p).unwrap();
        println!("{}", serde_json::to_string_pretty(&t).unwrap());
        let out = p.with_extension("png");
        render(&t).save(&out).unwrap();
        println!("rendered {}", out.display());
    }

    #[test]
    fn resamples_frame_delays_to_clip_rate() {
        // 200 ms, 66 ms, 400 ms frames at 15 fps (66.7 ms ticks)
        assert_eq!(resample(&[200, 266, 666], 15), [0, 0, 0, 1, 2, 2, 2, 2, 2, 2]);
        assert_eq!(resample(&[0, 0], 15), [0, 1]);
        assert_eq!(resample(&[100, 50], 15), [0, 1]);
        assert!(resample(&[], 15).is_empty());
    }

    /// The theme as the LCD would show it, with placeholder readings.
    fn render(t: &LcdTheme) -> image::RgbaImage {
        let texts = t
            .elements
            .iter()
            .filter(|el| !el.hidden)
            .map(|el| {
                let text = match &el.kind {
                    ElementKind::Metric(_) => "52°C".to_string(),
                    ElementKind::Text(s) => s.to_string(),
                    _ => "12:34".into(),
                };
                trcc_render::TextItem {
                    font: Some(el.font.file(el.bold)),
                    ..trcc_render::TextItem::new(el.x, el.y, el.size, el.color, text)
                }
            })
            .collect();
        let scene = trcc_render::Scene {
            width: 320,
            height: 240,
            bg: t.bg,
            bg_image: t.bg_image.clone(),
            bg_video: None,
            mask: t.mask.clone(),
            mask_at: t.mask_at,
            cast: None,
            bg_frame: None,
            texts,
            brightness: 100,
        };
        trcc_render::Renderer::new().render(&scene)
    }

    /// Loads every theme folder of an installed original TRCC (`cargo test ... -- --ignored`).
    #[test]
    #[ignore]
    fn original_theme_folders() {
        let data = data_dir().expect("original TRCC data folder");
        for sub in ["Theme320240", r"Web\zt320240"] {
            let dir = data.join(sub);
            let n = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().join("config1.dc").exists()).count();
            let themes = load_folders(&dir);
            println!("{sub}: {}/{n} loaded", themes.len());
            for t in themes.iter().take(4) {
                println!("  {} mask {:?} on={} at={:?}", t.name, t.mask.as_ref().map(|m| m.file_name()), t.mask_on, t.mask_at);
            }
            assert_eq!(themes.len(), n);
            if let Some(out) = std::env::var_os("TRCC_RENDER_DIR") {
                let out = PathBuf::from(out);
                std::fs::create_dir_all(&out).unwrap();
                for t in themes.iter().take(4) {
                    let tag = sub.replace('\\', "-");
                    render(t).save(out.join(format!("{tag}-{}.png", t.name))).unwrap();
                    std::fs::copy(dir.join(t.name.as_ref()).join("Theme.png"), out.join(format!("{tag}-{}-orig.png", t.name))).ok();
                }
            }
        }
    }

    #[test]
    fn truncated_tr_is_an_error_not_a_panic() {
        let b = sample_tr();
        for n in [0, 3, 10, 60, 200] {
            assert!(read_tr(&b[..n], "x").is_err());
        }
    }
}
