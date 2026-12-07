//! Screen cast ("push flow" in the original): a desktop region scaled onto the LCD.
//!
//! DXGI desktop duplication hands over the desktop as a GPU texture, but only when the screen
//! changes. The region is copied and scaled down on the GPU (mipmaps), so just a panel-sized
//! image is read back. GDI `StretchBlt` is the fallback.

use std::sync::Mutex;

use image::RgbaImage;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HALFTONE,
    HBITMAP, HDC, SRCCOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

/// Latest cast frame and a counter that moves when it changes, for the editor preview.
static LATEST: Mutex<Option<(u64, RgbaImage)>> = Mutex::new(None);

pub fn publish(frame: &RgbaImage) {
    let mut l = LATEST.lock().unwrap();
    let n = l.as_ref().map_or(0, |(n, _)| n + 1);
    *l = Some((n, frame.clone()));
}

/// The latest frame if its counter differs from `seen`.
pub fn latest(seen: Option<u64>) -> Option<(u64, RgbaImage)> {
    let l = LATEST.lock().unwrap();
    l.as_ref().filter(|(n, _)| Some(*n) != seen).cloned()
}

/// Primary screen size in pixels.
pub fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// The part of `region` (x, y, w, h) with the panel's aspect ratio, centred, so the cast
/// fills the panel without stretching.
pub fn cover(region: [i32; 4], w: u32, h: u32) -> [i32; 4] {
    let [x, y, rw, rh] = region;
    let (rw, rh) = (rw.max(1), rh.max(1));
    if rw as i64 * h as i64 > rh as i64 * w as i64 {
        let cw = (rh as i64 * w as i64 / h as i64) as i32;
        [x + (rw - cw) / 2, y, cw, rh]
    } else {
        let ch = (rw as i64 * h as i64 / w as i64) as i32;
        [x, y + (rh - ch) / 2, rw, ch]
    }
}

/// Fallback when desktop duplication is unavailable: GDI objects for one panel size.
/// Reading the screen through GDI makes the compositor sync with the GPU each frame.
struct Gdi {
    dc: HDC,
    bmp: HBITMAP,
    old: isize,
    bits: *mut u8,
    w: u32,
    h: u32,
}

// The handles are only used from the thread that owns the Grabber.
unsafe impl Send for Gdi {}

impl Gdi {
    pub fn new(w: u32, h: u32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp) as isize;
            SetStretchBltMode(dc, HALFTONE);
            Some(Gdi { dc, bmp, old, bits: bits.cast(), w, h })
        }
    }

    /// Copies `region` of the desktop, cropped to the panel's aspect, into a panel-sized frame.
    pub fn grab(&mut self, region: [i32; 4]) -> Option<RgbaImage> {
        let [x, y, w, h] = cover(region, self.w, self.h);
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let ok = StretchBlt(self.dc, 0, 0, self.w as i32, self.h as i32, screen, x, y, w, h, SRCCOPY);
            ReleaseDC(std::ptr::null_mut(), screen);
            if ok == 0 {
                return None;
            }
            let n = (self.w * self.h * 4) as usize;
            let mut px = std::slice::from_raw_parts(self.bits, n).to_vec();
            for p in px.as_chunks_mut::<4>().0 {
                p.swap(0, 2); // BGRA -> RGBA
                p[3] = 255;
            }
            RgbaImage::from_raw(self.w, self.h, px)
        }
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old as _);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// Grabs a desktop region at panel size, with duplication when it works, GDI otherwise.
pub struct Grabber {
    dup: Option<Dup>,
    gdi: Option<Gdi>,
    w: u32,
    h: u32,
}

impl Grabber {
    pub fn new(w: u32, h: u32) -> Option<Self> {
        let dup = Dup::new()
            .map_err(|e| log::info!("screen cast: desktop duplication unavailable ({e}); using GDI"))
            .ok();
        let gdi = if dup.is_none() { Some(Gdi::new(w, h)?) } else { None };
        Some(Grabber { dup, gdi, w, h })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// Whether the last `grab` saw a new desktop frame (GDI cannot tell, so always).
    pub fn fresh(&self) -> bool {
        self.dup.as_ref().is_none_or(|d| d.fresh)
    }

    pub fn grab(&mut self, region: [i32; 4]) -> Option<RgbaImage> {
        if let Some(d) = &mut self.dup {
            match d.grab(region, self.w, self.h) {
                Ok(f) => return f,
                Err(e) => {
                    log::warn!("screen cast: duplication failed ({e}); using GDI");
                    self.dup = None;
                    self.gdi = Gdi::new(self.w, self.h);
                }
            }
        }
        self.gdi.as_mut()?.grab(region)
    }
}

use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

/// Textures for one source size: the copied region with a mip chain, and a staging copy of
/// the mip level nearest the panel size.
struct Chain {
    src: (u32, u32),
    tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    level: u32,
    staging: ID3D11Texture2D,
    level_size: (u32, u32),
}

struct Dup {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: Option<IDXGIOutputDuplication>,
    /// Top-left of the duplicated monitor in desktop coordinates, and its size.
    origin: (i32, i32),
    bounds: (i32, i32),
    chain: Option<Chain>,
    /// Shown again while the desktop has not changed.
    last: Option<RgbaImage>,
    last_region: [i32; 4],
    fresh: bool,
}

impl Dup {
    fn new() -> windows::core::Result<Self> {
        let mut dev = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
        }
        let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
        let mut d = Dup { dev, ctx, dup: None, origin: (0, 0), bounds: (0, 0), chain: None, last: None, last_region: [0; 4], fresh: false };
        d.reopen()?;
        Ok(d)
    }

    /// (Re)creates the duplication of the primary monitor, e.g. after a mode change.
    fn reopen(&mut self) -> windows::core::Result<()> {
        self.dup = None;
        unsafe {
            let adapter = self.dev.cast::<IDXGIDevice>()?.GetAdapter()?;
            let output = adapter.EnumOutputs(0)?;
            let r = output.GetDesc()?.DesktopCoordinates;
            self.origin = (r.left, r.top);
            self.bounds = (r.right - r.left, r.bottom - r.top);
            self.dup = Some(output.cast::<IDXGIOutput1>()?.DuplicateOutput(&self.dev)?);
        }
        Ok(())
    }

    /// `Ok(None)` when no frame is available yet; `Err` when duplication cannot go on.
    fn grab(&mut self, region: [i32; 4], w: u32, h: u32) -> windows::core::Result<Option<RgbaImage>> {
        self.fresh = false;
        if self.dup.is_none() {
            // lost earlier (full-screen switch, UAC prompt): retry, keep showing the last frame
            if self.reopen().is_err() {
                return Ok(self.last.clone());
            }
        }
        let dup = self.dup.as_ref().unwrap();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        match unsafe { dup.AcquireNextFrame(0, &mut info, &mut res) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT && region == self.last_region && self.last.is_some() => {
                return Ok(self.last.clone()); // nothing changed on screen
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                // the area moved while the screen is still: wait briefly for a frame
                match unsafe { dup.AcquireNextFrame(100, &mut info, &mut res) } {
                    Ok(()) => {}
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(self.last.clone()),
                    Err(e) => return self.lost(e),
                }
            }
            Err(e) => return self.lost(e),
        }
        let frame = self.copy(res, region, w, h);
        unsafe { self.dup.as_ref().unwrap().ReleaseFrame().ok() };
        let img = frame?;
        self.last = Some(img.clone());
        self.last_region = region;
        self.fresh = true;
        Ok(Some(img))
    }

    fn lost(&mut self, e: windows::core::Error) -> windows::core::Result<Option<RgbaImage>> {
        if e.code() == DXGI_ERROR_ACCESS_LOST {
            self.dup = None;
            Ok(self.last.clone())
        } else {
            Err(e)
        }
    }

    /// Copies the region out of the desktop texture, scales it on the GPU and reads it back.
    fn copy(&mut self, res: Option<IDXGIResource>, region: [i32; 4], w: u32, h: u32) -> windows::core::Result<RgbaImage> {
        let desktop: ID3D11Texture2D = res.unwrap().cast()?;
        let [x, y, rw, rh] = cover(region, w, h);
        // into monitor coordinates, kept on the monitor
        let (bw, bh) = self.bounds;
        let rw = rw.clamp(1, bw);
        let rh = rh.clamp(1, bh);
        let x = (x - self.origin.0).clamp(0, bw - rw);
        let y = (y - self.origin.1).clamp(0, bh - rh);
        let src = (rw as u32, rh as u32);
        if self.chain.as_ref().map(|c| c.src) != Some(src) {
            self.chain = Some(self.make_chain(src, w, h)?);
        }
        let c = self.chain.as_ref().unwrap();
        let (lw, lh) = c.level_size;
        let mut px = vec![0u8; (lw * lh * 4) as usize];
        unsafe {
            let b = D3D11_BOX { left: x as u32, top: y as u32, front: 0, right: (x + rw) as u32, bottom: (y + rh) as u32, back: 1 };
            self.ctx.CopySubresourceRegion(&c.tex, 0, 0, 0, 0, &desktop, 0, Some(&b));
            self.ctx.GenerateMips(&c.srv);
            self.ctx.CopySubresourceRegion(&c.staging, 0, 0, 0, 0, &c.tex, c.level, None);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&c.staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            for row in 0..lh as usize {
                let from = std::slice::from_raw_parts((m.pData as *const u8).add(row * m.RowPitch as usize), lw as usize * 4);
                px[row * lw as usize * 4..][..lw as usize * 4].copy_from_slice(from);
            }
            self.ctx.Unmap(&c.staging, 0);
        }
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2); // BGRA -> RGBA
            p[3] = 255;
        }
        let img = RgbaImage::from_raw(lw, lh, px).unwrap();
        Ok(if (lw, lh) == (w, h) {
            img
        } else {
            image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
        })
    }

    fn make_chain(&self, src: (u32, u32), w: u32, h: u32) -> windows::core::Result<Chain> {
        // deepest level still at least panel-sized; the last small step is done on the CPU
        let mut level = 0;
        while (src.0 >> (level + 1)) >= w && (src.1 >> (level + 1)) >= h {
            level += 1;
        }
        let level_size = ((src.0 >> level).max(1), (src.1 >> level).max(1));
        let desc = |w: u32, h: u32, mips: u32, staging: bool| D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: mips,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
            BindFlags: if staging { 0 } else { (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32 },
            CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
            MiscFlags: if staging { 0 } else { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 },
        };
        unsafe {
            let mut tex = None;
            self.dev.CreateTexture2D(&desc(src.0, src.1, level + 1, false), None, Some(&mut tex))?;
            let tex = tex.unwrap();
            let mut srv = None;
            self.dev.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            let mut staging = None;
            self.dev.CreateTexture2D(&desc(level_size.0, level_size.1, 1, true), None, Some(&mut staging))?;
            Ok(Chain { src, tex, srv: srv.unwrap(), level, staging: staging.unwrap(), level_size })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_keeps_panel_aspect() {
        assert_eq!(cover([0, 0, 2560, 1440], 320, 240), [320, 0, 1920, 1440]);
        assert_eq!(cover([100, 50, 320, 480], 320, 240), [100, 170, 320, 240]);
        assert_eq!(cover([0, 0, 640, 480], 320, 240), [0, 0, 640, 480]);
    }

    fn thread_cpu() -> std::time::Duration {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut a, mut b, mut k, mut u) = (z, z, z, z);
        unsafe { GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u) };
        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) * 100;
        std::time::Duration::from_nanos(t(k) + t(u))
    }

    /// Grabs the screen at panel size and reports the cost per frame.
    #[test]
    fn grabs_desktop_quickly() {
        let (sw, sh) = screen_size();
        let mut g = Grabber::new(320, 240).unwrap();
        println!("duplication: {}", g.dup.is_some());
        g.grab([0, 0, sw, sh]); // first frame builds the textures
        let t = std::time::Instant::now();
        for _ in 0..20 {
            if let Some(f) = g.grab([0, 0, sw, sh]) {
                assert_eq!(f.dimensions(), (320, 240));
            }
        }
        let per = t.elapsed() / 20;
        let cpu = thread_cpu() / 20;
        println!("grab: {per:?} per frame, {cpu:?} CPU");
        assert!(per < std::time::Duration::from_millis(40), "{per:?}");
    }
}
