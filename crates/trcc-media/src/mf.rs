//! Video decoding with Windows Media Foundation (built into Windows): no ffmpeg needed for
//! the common formats (MP4/H.264, HEVC with the Store extension, WMV, AVI, MOV, MKV on
//! Windows 10+). Frames are converted to RGB32 by MF's video processor, picked at
//! `CLIP_FPS`, scaled to cover the canvas, and written as one JPEG per tick.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use image::{imageops, RgbImage};
use windows::core::{Interface, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::{CLIP_FPS, MAX_SECS};

const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const MEDIA_SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
/// Media Foundation time unit (100 ns) per second.
const TICKS: i64 = 10_000_000;

/// COM and MF for this thread, undone on drop.
struct Session;

impl Session {
    fn start() -> Result<Session, String> {
        // SAFETY: plain init calls, balanced in Drop
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(|e| e.to_string())?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                CoUninitialize();
                return Err(format!("Media Foundation unavailable: {e}"));
            }
        }
        Ok(Session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: matches the successful calls in start()
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// Decodes `src` into a clip at `out` (concatenated JPEGs, `w`x`h`, `CLIP_FPS`).
pub(crate) fn transcode(
    src: &Path,
    out: &Path,
    w: u32,
    h: u32,
    permille: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let _mf = Session::start()?;
    let e = |e: windows::core::Error| e.message().to_string();
    // SAFETY: COM calls on interfaces owned here; buffers are read only while locked
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1).map_err(e)?;
        let attrs = attrs.ok_or("no attributes")?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).map_err(e)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(src.as_os_str()), &attrs)
            .map_err(|err| format!("Windows cannot open this video: {}", err.message()))?;
        reader.SetStreamSelection(ALL_STREAMS, false).map_err(e)?;
        reader.SetStreamSelection(FIRST_VIDEO, true).map_err(|_| "no video stream")?;
        let want = MFCreateMediaType().map_err(e)?;
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(e)?;
        reader
            .SetCurrentMediaType(FIRST_VIDEO, None, &want)
            .map_err(|err| format!("Windows has no decoder for this video: {}", err.message()))?;
        let got = reader.GetCurrentMediaType(FIRST_VIDEO).map_err(e)?;
        let size = got.GetUINT64(&MF_MT_FRAME_SIZE).map_err(e)?;
        let (fw, fh) = ((size >> 32) as u32, size as u32);
        if fw == 0 || fh == 0 {
            return Err("video has no picture size".into());
        }
        let duration = reader
            .GetPresentationAttribute(MEDIA_SOURCE, &MF_PD_DURATION)
            .ok()
            .and_then(|v| u64::try_from(&v).ok())
            .map_or(0, |d| d as i64)
            .min(MAX_SECS as i64 * TICKS);

        let mut file = std::io::BufWriter::new(std::fs::File::create(out).map_err(|e| e.to_string())?);
        let tick = |k: i64| k * TICKS / CLIP_FPS as i64;
        let mut k = 0i64; // next clip tick to fill
        let mut prev: Option<Vec<u8>> = None; // JPEG of the last decoded frame
        let mut written = 0usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample = None;
            reader
                .ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))
                .map_err(e)?;
            let end = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            let Some(sample) = sample else {
                if end {
                    break;
                }
                continue;
            };
            if ts >= MAX_SECS as i64 * TICKS {
                break;
            }
            // the previous frame was on screen for every tick before this one
            if let Some(j) = &prev {
                while tick(k) < ts {
                    file.write_all(j).map_err(|e| e.to_string())?;
                    written += 1;
                    k += 1;
                }
            }
            // a frame that covers no tick is skipped without converting it
            let dur = sample.GetSampleDuration().unwrap_or(0);
            if prev.is_none() || dur <= 0 || tick(k) < ts + dur {
                let rgb = frame_rgb(&sample, fw, fh)?;
                prev = Some(encode(&cover(&rgb, w, h))?);
            }
            if duration > 0 {
                permille.store(((ts * 1000 / duration).clamp(0, 999)) as u32, Ordering::Relaxed);
            }
            if end {
                break;
            }
        }
        // the last frame until the end of the video (at least once)
        let j = prev.ok_or("the video has no frames Windows can decode")?;
        loop {
            file.write_all(&j).map_err(|e| e.to_string())?;
            written += 1;
            k += 1;
            if tick(k) >= duration {
                break;
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        log::info!("{}: {written} frames via Media Foundation", src.display());
        Ok(())
    }
}

/// The sample's picture as RGB (MF gives BGRX rows, top-down or bottom-up).
unsafe fn frame_rgb(sample: &IMFSample, fw: u32, fh: u32) -> Result<RgbImage, String> {
    let e = |e: windows::core::Error| e.message().to_string();
    let buf = sample.ConvertToContiguousBuffer().map_err(e)?;
    let mut img = RgbImage::new(fw, fh);
    let row = |dst: &mut RgbImage, y: u32, src: &[u8]| {
        for (x, px) in src.as_chunks::<4>().0.iter().take(fw as usize).enumerate() {
            dst.put_pixel(x as u32, y, image::Rgb([px[2], px[1], px[0]]));
        }
    };
    if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
        let mut scan0 = std::ptr::null_mut();
        let mut pitch = 0i32;
        b2.Lock2D(&mut scan0, &mut pitch).map_err(e)?;
        for y in 0..fh {
            let p = scan0.offset(y as isize * pitch as isize);
            row(&mut img, y, std::slice::from_raw_parts(p, fw as usize * 4));
        }
        let _ = b2.Unlock2D();
    } else {
        let mut p = std::ptr::null_mut();
        let mut len = 0u32;
        buf.Lock(&mut p, None, Some(&mut len)).map_err(e)?;
        let data = std::slice::from_raw_parts(p, len as usize);
        let stride = fw as usize * 4;
        // without a 2D buffer RGB32 is bottom-up
        for y in 0..fh as usize {
            if let Some(src) = data.get((fh as usize - 1 - y) * stride..(fh as usize - y) * stride) {
                row(&mut img, y as u32, src);
            }
        }
        let _ = buf.Unlock();
    }
    Ok(img)
}

/// Scales to cover `w`x`h` and crops the centre.
fn cover(img: &RgbImage, w: u32, h: u32) -> RgbImage {
    let s = (w as f32 / img.width() as f32).max(h as f32 / img.height() as f32);
    let (sw, sh) = (
        ((img.width() as f32 * s).round() as u32).max(w),
        ((img.height() as f32 * s).round() as u32).max(h),
    );
    let scaled = imageops::resize(img, sw, sh, imageops::FilterType::Triangle);
    imageops::crop_imm(&scaled, (sw - w) / 2, (sh - h) / 2, w, h).to_image()
}

fn encode(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut j = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 85)
        .encode_image(img)
        .map_err(|e| e.to_string())?;
    Ok(j)
}
