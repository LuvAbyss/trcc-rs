//! Software rasteriser for LCD frames. Draws the same scene the GPUI preview shows (gradient,
//! optional cover-fit background image, centred text, brightness overlay) into an RGBA buffer,
//! then applies the panel's native-order rotation from `trcc-device`.

pub mod clip;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::{imageops, Rgba, RgbaImage};
use trcc_device::panel::{Border, Rotation};

pub use clip::{Clip, CLIP_FPS};

/// One overlay string anchored at (`x`, `y`) in canvas pixels; `size` is the font em size.
#[derive(Clone, Debug, PartialEq)]
pub struct TextItem {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: u32,
    pub text: String,
    /// File in `%WINDIR%\Fonts`; `None` (or missing) uses the default font.
    pub font: Option<&'static str>,
    /// Part of the text's width left of `x`: 0 = starts at x, 0.5 = centred, 1 = ends at x.
    pub anchor: f32,
    /// Dark outline around the glyphs.
    pub outline: bool,
}

impl TextItem {
    /// Centred, default font, no outline.
    pub fn new(x: f32, y: f32, size: f32, color: u32, text: impl Into<String>) -> Self {
        TextItem {
            x,
            y,
            size,
            color,
            text: text.into(),
            font: None,
            anchor: 0.5,
            outline: false,
        }
    }
}

/// Everything needed to draw one frame in user orientation.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    /// 135° gradient stops, `0xRRGGBB`.
    pub bg: (u32, u32),
    pub bg_image: Option<PathBuf>,
    /// Clip from `trcc-media`; drawn over `bg_image` (its poster) when it opens.
    pub bg_video: Option<PathBuf>,
    /// Layer mask (TRCC's `01.png`): a PNG with transparency drawn over the background,
    /// under the text.
    pub mask: Option<PathBuf>,
    /// Centre of a mask smaller than the canvas (the original's `XvalMB`/`YvalMB`); `None`
    /// centres it. A mask as big as the canvas or bigger is scaled to cover it instead.
    pub mask_at: Option<(f32, f32)>,
    /// Screen-cast region (x, y, w, h) on the desktop. The renderer does not capture; the
    /// caller grabs it into `bg_frame` each frame.
    pub cast: Option<[i32; 4]>,
    /// A ready frame drawn instead of the background (screen cast), panel-sized.
    pub bg_frame: Option<RgbaImage>,
    pub texts: Vec<TextItem>,
    /// 0..=100; software only, a black overlay of alpha `(100 - b) / 100` like TRCC.
    pub brightness: u8,
}

pub struct Renderer {
    font: Option<FontArc>,
    image: Option<(PathBuf, u32, u32, RgbaImage)>,
    mask: Option<(PathBuf, u32, u32, RgbaImage)>,
    clip: Option<Clip>,
    /// Fonts by file name, loaded on first use (`None` = not found).
    fonts: HashMap<&'static str, Option<FontArc>>,
}

/// Segoe UI Semibold first (the preview uses semibold), then fallbacks.
fn font_candidates() -> Vec<PathBuf> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    ["seguisb.ttf", "segoeui.ttf", "arial.ttf"]
        .iter()
        .map(|f| Path::new(&dir).join("Fonts").join(f))
        .collect()
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    pub fn new() -> Self {
        let font = font_candidates().into_iter().find_map(|p| {
            std::fs::read(&p)
                .ok()
                .and_then(|b| FontArc::try_from_vec(b).ok())
        });
        if font.is_none() {
            log::warn!("no system font found; LCD text will not be drawn");
        }
        Self {
            font,
            image: None,
            mask: None,
            clip: None,
            fonts: HashMap::new(),
        }
    }

    pub fn with_font(font: FontArc) -> Self {
        Self {
            font: Some(font),
            image: None,
            mask: None,
            clip: None,
            fonts: HashMap::new(),
        }
    }

    pub fn render(&mut self, s: &Scene) -> RgbaImage {
        let frame = match &s.bg_frame {
            Some(f) if f.dimensions() == (s.width, s.height) => Some(f.clone()),
            Some(f) => Some(cover(&image::DynamicImage::ImageRgba8(f.clone()), s.width, s.height)),
            None => self.video_frame(s),
        };
        let mut img = match frame {
            Some(frame) => frame,
            None => {
                let mut img = gradient(s.width, s.height, s.bg);
                if let Some(path) = &s.bg_image {
                    if let Some(bg) = cached_cover(&mut self.image, path, s.width, s.height) {
                        imageops::overlay(&mut img, bg, 0, 0);
                    }
                }
                img
            }
        };
        if let Some(path) = &s.mask {
            if let Some(m) = cached_fit(&mut self.mask, path, s.width, s.height, mask_fit) {
                let (x, y) = mask_origin(m.dimensions(), s.width, s.height, s.mask_at);
                imageops::overlay(&mut img, m, x, y);
            }
        }
        for t in &s.texts {
            let Some(font) = self.font_for(t.font) else { continue };
            if t.outline {
                // 8 dark copies around the glyphs, ~1 px per 16 px of em size
                let r = (t.size / 16.).clamp(1., 3.);
                for (dx, dy) in [(-1., -1.), (0., -1.), (1., -1.), (-1., 0.), (1., 0.), (-1., 1.), (0., 1.), (1., 1.)] {
                    let mut shadow = t.clone();
                    shadow.x += dx * r;
                    shadow.y += dy * r;
                    shadow.color = 0x000000;
                    draw_text(&mut img, &font, &shadow);
                }
            }
            draw_text(&mut img, &font, t);
        }
        if s.brightness < 100 {
            let keep = s.brightness as u32;
            for p in img.pixels_mut() {
                for c in &mut p.0[..3] {
                    *c = (*c as u32 * keep / 100) as u8;
                }
            }
        }
        img
    }

    /// The font for a text item: its own file if it loads, else the default.
    fn font_for(&mut self, file: Option<&'static str>) -> Option<FontArc> {
        if let Some(f) = file {
            let loaded = self.fonts.entry(f).or_insert_with(|| {
                let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
                let font = std::fs::read(Path::new(&dir).join("Fonts").join(f))
                    .ok()
                    .and_then(|b| FontArc::try_from_vec(b).ok());
                if font.is_none() {
                    log::warn!("font {f} not found; using the default");
                }
                font
            });
            if let Some(font) = loaded {
                return Some(font.clone());
            }
        }
        self.font.clone()
    }

    /// Current clip frame at canvas size, or None without a playable clip. A clip made for
    /// the other orientation is cover-fitted per frame (slower, until it is re-made).
    fn video_frame(&mut self, s: &Scene) -> Option<RgbaImage> {
        let Some(path) = &s.bg_video else {
            self.clip = None;
            return None;
        };
        if self.clip.as_ref().map(Clip::path) != Some(path.as_path()) {
            self.clip = match Clip::open(path) {
                Ok(c) => {
                    log::info!("playing clip {} ({} frames)", path.display(), c.len());
                    Some(c)
                }
                Err(e) => {
                    log::warn!("clip {}: {e}", path.display());
                    None
                }
            };
        }
        let frame = self.clip.as_mut()?.current()?;
        if frame.dimensions() == (s.width, s.height) {
            Some(frame.clone())
        } else {
            Some(cover(&image::DynamicImage::ImageRgba8(frame.clone()), s.width, s.height))
        }
    }
}

/// Decoded, cover-fitted image, cached in `slot` for the last (path, size).
fn cached_cover<'a>(
    slot: &'a mut Option<(PathBuf, u32, u32, RgbaImage)>,
    path: &Path,
    w: u32,
    h: u32,
) -> Option<&'a RgbaImage> {
    cached_fit(slot, path, w, h, cover)
}

/// A mask that fits the canvas keeps its size; a bigger one covers the canvas.
fn mask_fit(src: &image::DynamicImage, w: u32, h: u32) -> RgbaImage {
    if src.width() <= w && src.height() <= h {
        src.to_rgba8()
    } else {
        cover(src, w, h)
    }
}

/// Top-left corner of a `size` mask centred on `at` (canvas centre when `None`).
pub fn mask_origin(size: (u32, u32), w: u32, h: u32, at: Option<(f32, f32)>) -> (i64, i64) {
    let (cx, cy) = at.unwrap_or((w as f32 / 2., h as f32 / 2.));
    ((cx - size.0 as f32 / 2.).round() as i64, (cy - size.1 as f32 / 2.).round() as i64)
}

fn cached_fit<'a>(
    slot: &'a mut Option<(PathBuf, u32, u32, RgbaImage)>,
    path: &Path,
    w: u32,
    h: u32,
    fit: fn(&image::DynamicImage, u32, u32) -> RgbaImage,
) -> Option<&'a RgbaImage> {
    let hit = matches!(slot, Some((p, iw, ih, _)) if p == path && *iw == w && *ih == h);
    if !hit {
        let src = match image::open(path) {
            Ok(i) => i,
            Err(e) => {
                log::warn!("image {}: {e}", path.display());
                return None;
            }
        };
        *slot = Some((path.to_owned(), w, h, fit(&src, w, h)));
    }
    slot.as_ref().map(|(_, _, _, i)| i)
}

/// Scales `src` to cover `w`x`h` and crops the centre.
fn cover(src: &image::DynamicImage, w: u32, h: u32) -> RgbaImage {
    let scale = (w as f32 / src.width() as f32).max(h as f32 / src.height() as f32);
    let (sw, sh) = (
        (src.width() as f32 * scale).ceil() as u32,
        (src.height() as f32 * scale).ceil() as u32,
    );
    let resized = src
        .resize_exact(sw.max(w), sh.max(h), imageops::FilterType::Triangle)
        .to_rgba8();
    imageops::crop_imm(
        &resized,
        (resized.width() - w) / 2,
        (resized.height() - h) / 2,
        w,
        h,
    )
    .to_image()
}

fn rgb(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 0xFF) as f32,
        ((c >> 8) & 0xFF) as f32,
        (c & 0xFF) as f32,
    ]
}

/// CSS `linear-gradient(135deg, a, b)`.
pub fn gradient(w: u32, h: u32, (a, b): (u32, u32)) -> RgbaImage {
    let (a, b) = (rgb(a), rgb(b));
    let len = (w + h) as f32 * std::f32::consts::FRAC_1_SQRT_2;
    let (cx, cy) = (w as f32 / 2., h as f32 / 2.);
    RgbaImage::from_fn(w, h, |x, y| {
        let t = (((x as f32 + 0.5 - cx) + (y as f32 + 0.5 - cy)) * std::f32::consts::FRAC_1_SQRT_2
            / len
            + 0.5)
            .clamp(0., 1.);
        let m = |i: usize| (a[i] + (b[i] - a[i]) * t).round() as u8;
        Rgba([m(0), m(1), m(2), 255])
    })
}

fn draw_text(img: &mut RgbaImage, font: &FontArc, t: &TextItem) {
    // CSS font-size is the em size; ab_glyph's PxScale is ascent - descent.
    let em = font.units_per_em().unwrap_or(1000.);
    let scaled = font.as_scaled(PxScale::from(t.size * font.height_unscaled() / em));
    let width: f32 = {
        let mut w = 0.;
        let mut prev = None;
        for ch in t.text.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(p) = prev {
                w += scaled.kern(p, id);
            }
            w += scaled.h_advance(id);
            prev = Some(id);
        }
        w
    };
    let baseline = t.y + (scaled.ascent() + scaled.descent()) / 2.;
    let mut x = t.x - width * t.anchor;
    let color = rgb(t.color);
    let mut prev = None;
    for ch in t.text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = prev {
            x += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(scaled.scale(), ab_glyph::point(x, baseline));
        x += scaled.h_advance(id);
        prev = Some(id);
        let Some(outline) = scaled.outline_glyph(glyph) else {
            continue;
        };
        let b = outline.px_bounds();
        outline.draw(|gx, gy, cov| {
            let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
            if px < 0 || py < 0 || px >= img.width() as i32 || py >= img.height() as i32 {
                return;
            }
            let p = img.get_pixel_mut(px as u32, py as u32);
            for i in 0..3 {
                p.0[i] = (p.0[i] as f32 * (1. - cov) + color[i] * cov).round() as u8;
            }
        });
    }
}

/// Apply a panel rotation (clockwise, then optional horizontal mirror, then border fix-up).
pub fn rotate(img: RgbaImage, rot: Rotation) -> RgbaImage {
    let mut out = match rot.degrees % 360 {
        90 => imageops::rotate90(&img),
        180 => imageops::rotate180(&img),
        270 => imageops::rotate270(&img),
        _ => img,
    };
    if rot.flip_x {
        imageops::flip_horizontal_in_place(&mut out);
    }
    let (w, h) = out.dimensions();
    if w < 3 || h < 3 {
        return out;
    }
    match rot.border {
        Border::None => {}
        Border::Black => {
            let black = Rgba([0, 0, 0, 255]);
            for x in 0..w {
                out.put_pixel(x, 0, black);
                out.put_pixel(x, h - 1, black);
            }
            for y in 0..h {
                out.put_pixel(0, y, black);
                out.put_pixel(w - 1, y, black);
            }
        }
        Border::Copy => {
            // shortcut: TRCC copies only rows/cols 160..319 on 480x480; whole edges copied here.
            for x in 0..w {
                let (t, b) = (*out.get_pixel(x, 1), *out.get_pixel(x, h - 2));
                out.put_pixel(x, 0, t);
                out.put_pixel(x, h - 1, b);
            }
            for y in 0..h {
                let (l, r) = (*out.get_pixel(1, y), *out.get_pixel(w - 2, y));
                out.put_pixel(0, y, l);
                out.put_pixel(w - 1, y, r);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_ends() {
        let g = gradient(100, 50, (0x000000, 0xFFFFFF));
        assert!(g.get_pixel(0, 0).0[0] < 20);
        assert!(g.get_pixel(99, 49).0[0] > 235);
    }

    #[test]
    fn rotation_dims_and_order() {
        let mut img = RgbaImage::new(4, 2);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        let r = rotate(
            img.clone(),
            Rotation {
                degrees: 90,
                border: Border::None,
                flip_x: false,
            },
        );
        assert_eq!(r.dimensions(), (2, 4));
        assert_eq!(r.get_pixel(1, 0).0[0], 255); // top-left goes to top-right when rotated clockwise
        let f = rotate(
            img,
            Rotation {
                degrees: 0,
                border: Border::None,
                flip_x: true,
            },
        );
        assert_eq!(f.get_pixel(3, 0).0[0], 255);
    }

    #[test]
    fn brightness_and_text() {
        let mut r = Renderer::new();
        let s = Scene {
            width: 64,
            height: 32,
            bg: (0x808080, 0x808080),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_at: None,
            cast: None,
            bg_frame: None,
            texts: vec![TextItem::new(32., 16., 20., 0xFFFFFF, "88")],
            brightness: 50,
        };
        let img = r.render(&s);
        assert_eq!(img.get_pixel(0, 0).0[0], 64);
        if r.font.is_some() {
            assert!(img.pixels().any(|p| p.0[0] > 100), "text should be drawn");
        }
    }

    fn scene(texts: Vec<TextItem>) -> Scene {
        Scene {
            width: 120,
            height: 40,
            bg: (0x000000, 0x000000),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_at: None,
            cast: None,
            bg_frame: None,
            texts,
            brightness: 100,
        }
    }

    /// Columns holding any non-black pixel.
    fn lit_columns(img: &RgbaImage) -> Vec<u32> {
        (0..img.width())
            .filter(|&x| (0..img.height()).any(|y| img.get_pixel(x, y).0[..3] != [0, 0, 0]))
            .collect()
    }

    #[test]
    fn anchor_places_text_relative_to_x() {
        let mut r = Renderer::new();
        let mut left = TextItem::new(60., 20., 20., 0xFFFFFF, "88");
        left.anchor = 0.;
        let cols = lit_columns(&r.render(&scene(vec![left])));
        assert!(*cols.first().unwrap() >= 59, "left-anchored text starts at x: {cols:?}");
        let mut right = TextItem::new(60., 20., 20., 0xFFFFFF, "88");
        right.anchor = 1.;
        let cols = lit_columns(&r.render(&scene(vec![right])));
        assert!(*cols.last().unwrap() <= 61, "right-anchored text ends at x: {cols:?}");
    }

    #[test]
    fn outline_darkens_around_glyphs_and_fonts_fall_back() {
        let mut r = Renderer::new();
        let mut t = TextItem::new(60., 20., 24., 0xFFFFFF, "8");
        t.font = Some("no-such-font.ttf");
        let mut plain = scene(vec![t.clone()]);
        plain.bg = (0x808080, 0x808080);
        let a = r.render(&plain);
        t.outline = true;
        plain.texts = vec![t];
        let b = r.render(&plain);
        let dark = |img: &RgbaImage| img.pixels().filter(|p| p.0[0] < 40).count();
        assert_eq!(dark(&a), 0);
        assert!(dark(&b) > 10, "outline drew dark pixels");
    }

    #[test]
    fn mask_blends_over_background_and_under_text() {
        let path = std::env::temp_dir().join(format!("trcc-mask-{}.png", std::process::id()));
        // canvas-sized: left half opaque red, right half fully transparent
        image::RgbaImage::from_fn(120, 40, |x, _| {
            if x < 60 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 0, 0]) }
        })
        .save(&path)
        .unwrap();
        let mut s = scene(vec![]);
        s.bg = (0x0000FF, 0x0000FF);
        s.mask = Some(path.clone());
        let img = Renderer::new().render(&s);
        assert_eq!(img.get_pixel(5, 20).0[..3], [255, 0, 0], "opaque part covers the background");
        assert_eq!(img.get_pixel(115, 20).0[..3], [0, 0, 255], "transparent part shows it");
        s.texts = vec![TextItem::new(30., 20., 30., 0x00FF00, "8")];
        let img = Renderer::new().render(&s);
        assert!(img.pixels().any(|p| p.0[1] > 200 && p.0[0] < 60), "text drawn over the mask");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn small_mask_keeps_its_size_at_its_centre() {
        let path = std::env::temp_dir().join(format!("trcc-small-mask-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(10, 10, Rgba([255, 0, 0, 255])).save(&path).unwrap();
        let mut s = scene(vec![]);
        s.mask = Some(path.clone());
        let img = Renderer::new().render(&s);
        assert_eq!(img.get_pixel(60, 20).0[0], 255, "centred by default");
        assert_eq!(img.get_pixel(50, 20).0[0], 0, "not stretched");
        s.mask_at = Some((10., 10.));
        let img = Renderer::new().render(&s);
        assert_eq!(img.get_pixel(5, 5).0[0], 255);
        assert_eq!(img.get_pixel(60, 20).0[0], 0);
        std::fs::remove_file(&path).ok();
    }
}