//! Playback side of video backgrounds. `trcc-media` transcodes a video once into a clip file:
//! JPEG frames at [`CLIP_FPS`], back to back, already cover-fitted to the LCD canvas. Playing
//! it costs one small JPEG decode per frame, read from disk on demand — no video decoder runs
//! while a game does, which is what made the original (ffmpeg -> BMP files) stutter.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::RgbaImage;

/// Frame rate clips are transcoded to. Above what HID panels take (~12 fps at 320x240), so
/// they run at their link's limit; frames are picked by wall time, so playback speed holds.
pub const CLIP_FPS: u32 = 15;

pub struct Clip {
    path: PathBuf,
    file: File,
    /// (offset, length) of each JPEG in the file.
    index: Vec<(u64, u32)>,
    start: Instant,
    shown: Option<(usize, RgbaImage)>,
}

impl Clip {
    pub fn open(path: &Path) -> std::io::Result<Clip> {
        let data = std::fs::read(path)?;
        let index = split_jpegs(&data);
        if index.is_empty() {
            return Err(std::io::Error::other("no frames"));
        }
        Ok(Clip {
            path: path.to_owned(),
            file: File::open(path)?,
            index,
            start: Instant::now(),
            shown: None,
        })
    }

    /// When playback started; frame `frame_at(started().elapsed())` is the current one.
    pub fn started(&self) -> Instant {
        self.start
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// The frame for the time since playback started, looping.
    pub fn current(&mut self) -> Option<&RgbaImage> {
        let i = frame_at(self.start.elapsed(), self.index.len());
        self.frame(i)
    }

    /// Decoded frame `i`; the last one is kept, so an unchanged index costs nothing.
    pub fn frame(&mut self, i: usize) -> Option<&RgbaImage> {
        if self.shown.as_ref().map(|(n, _)| *n) != Some(i) {
            let (off, len) = *self.index.get(i)?;
            let mut buf = vec![0u8; len as usize];
            self.file.seek(SeekFrom::Start(off)).ok()?;
            self.file.read_exact(&mut buf).ok()?;
            let img = image::load_from_memory_with_format(&buf, image::ImageFormat::Jpeg)
                .ok()?
                .to_rgba8();
            self.shown = Some((i, img));
        }
        self.shown.as_ref().map(|(_, img)| img)
    }
}

/// Index of the frame shown `t` into a looping clip of `n` frames.
pub fn frame_at(t: Duration, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    ((t.as_millis() as u64 * CLIP_FPS as u64 / 1000) % n as u64) as usize
}

/// Splits concatenated JPEGs by walking their marker segments, so table bytes that happen to
/// read FF D9 are not taken for an end-of-image marker.
pub fn split_jpegs(b: &[u8]) -> Vec<(u64, u32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = find_soi(b, i) {
        match jpeg_end(b, p) {
            Some(end) => {
                out.push((p as u64, (end - p) as u32));
                i = end;
            }
            None => break, // truncated tail
        }
    }
    out
}

fn find_soi(b: &[u8], from: usize) -> Option<usize> {
    b.get(from..)?
        .windows(3)
        .position(|w| w == [0xFF, 0xD8, 0xFF])
        .map(|p| p + from)
}

/// End (exclusive) of the JPEG starting at `start` (its SOI).
fn jpeg_end(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 2;
    loop {
        if *b.get(i)? != 0xFF {
            return None;
        }
        let m = *b.get(i + 1)?;
        match m {
            0xFF => i += 1, // fill byte
            0xD9 => return Some(i + 2),
            0x01 | 0xD0..=0xD7 => i += 2, // standalone markers
            _ => {
                let len = u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
                i += 2 + len;
                if m == 0xDA {
                    // entropy-coded data runs until a marker other than stuffing or RSTn
                    loop {
                        if *b.get(i)? == 0xFF {
                            let n = *b.get(i + 1)?;
                            if n != 0x00 && n != 0xFF && !(0xD0..=0xD7).contains(&n) {
                                break;
                            }
                            i += if n == 0xFF { 1 } else { 2 };
                        } else {
                            i += 1;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(c: u8) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(16, 8, image::Rgb([c, 255 - c, 40]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn splits_back_to_back_jpegs_and_ignores_truncated_tail() {
        let (a, b) = (jpeg(10), jpeg(200));
        let mut all = a.clone();
        all.extend(&b);
        all.extend(&a[..a.len() / 2]);
        let idx = split_jpegs(&all);
        assert_eq!(idx, vec![(0, a.len() as u32), (a.len() as u64, b.len() as u32)]);
    }

    #[test]
    fn decodes_and_loops() {
        let path = std::env::temp_dir().join(format!("trcc-clip-{}.mjpg", std::process::id()));
        let mut all = jpeg(10);
        all.extend(jpeg(200));
        std::fs::write(&path, &all).unwrap();
        let mut clip = Clip::open(&path).unwrap();
        assert_eq!(clip.len(), 2);
        let px = clip.frame(1).unwrap().get_pixel(4, 4).0;
        assert!(px[0] > 150, "{px:?}");
        assert_eq!(frame_at(Duration::from_secs(1), 2), CLIP_FPS as usize % 2);
        std::fs::remove_file(&path).ok();
    }
}
