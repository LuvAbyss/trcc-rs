//! Design tokens: "dark glass". Near-black window over a Windows acrylic backdrop, translucent
//! white layers for cards and controls, one periwinkle accent, large readable numbers.

use std::time::Duration;

use gpui::{ease_out_quint, px, Animation, Pixels, Rgba};

const fn hex(v: u32) -> Rgba {
    Rgba {
        r: ((v >> 16) & 0xff) as f32 / 255.0,
        g: ((v >> 8) & 0xff) as f32 / 255.0,
        b: (v & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

const fn hexa(v: u32, a: f32) -> Rgba {
    let c = hex(v);
    Rgba { a, ..c }
}

/// Window base, drawn over the acrylic backdrop.
pub const WINDOW: Rgba = hexa(0x0B0C10, 0.94);
/// Wells: slider tracks, inputs, previews.
pub const BG: Rgba = hexa(0x000000, 0.35);
/// Cards and panels (glass layer 1).
pub const SURFACE: Rgba = hexa(0xFFFFFF, 0.045);
/// Quiet controls on top of a card (glass layer 2).
pub const SURFACE_DARK: Rgba = hexa(0xFFFFFF, 0.07);
pub const SURFACE_HOVER: Rgba = hexa(0xFFFFFF, 0.12);
/// Opaque overlays: menus, dialogs, tooltips, toasts.
pub const RAISED: Rgba = hex(0x171920);
pub const BORDER: Rgba = hexa(0xFFFFFF, 0.08);
pub const BORDER_STRONG: Rgba = hexa(0xFFFFFF, 0.16);
pub const ACCENT: Rgba = hex(0x8B9BFF);
pub const ACCENT_HOVER: Rgba = hex(0xA6B2FF);
pub const ACCENT_SOFT: Rgba = hexa(0x8B9BFF, 0.16);
pub const TEXT: Rgba = hex(0xF2F4F8);
pub const TEXT_DIM: Rgba = hex(0x8B91A1);
pub const TEXT_FAINT: Rgba = hex(0x5A6070);
pub const TEXT_ON_ACCENT: Rgba = hex(0x0B0C10);
pub const DANGER: Rgba = hex(0xFF5A6A);
pub const OK: Rgba = hex(0x4ADE80);
pub const SCRIM: Rgba = hexa(0x05060A, 0.6);

pub const CPU: Rgba = hex(0x38BDF8);
pub const GPU: Rgba = hex(0x34D399);
pub const MEMORY: Rgba = hex(0xA3E635);
pub const HDD: Rgba = hex(0xFBBF24);
pub const NETWORK: Rgba = hex(0xFB923C);
pub const FAN: Rgba = hex(0xF87171);
pub const PURPLE: Rgba = hex(0xC084FC);
pub const PINK: Rgba = hex(0xF472B6);

/// Colour picker swatches: hues, then white and black.
pub const SWATCHES: [u32; 11] = [
    0xFF3B3B, 0xFF7A1A, 0xFFC21A, 0x7CDB2B, 0x2EE6B8, 0x3BC8FF, 0x2F7BFF, 0x7A5CFF, 0xD04BFF,
    0xFFFFFF, 0x000000,
];

pub const RADIUS_WINDOW: Pixels = px(14.);
pub const RADIUS_CARD: Pixels = px(16.);
pub const RADIUS_CONTROL: Pixels = px(10.);

pub const FONT: &str = "Segoe UI";

/// Standard enter transition: fast start, soft landing.
pub fn enter(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint())
}
