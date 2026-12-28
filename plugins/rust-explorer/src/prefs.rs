//! Persistent customization settings for `rust-explorer`:
//! - UI & text scale (`80..=150%`, multiplies monitor DPI)
//! - Details row density (`0 = Compact 30px`, `1 = Normal 40px`, `2 = Cozy 50px`)
//! - Item selection checkboxes (`0 = Auto on hover/selected`, `1 = Always`, `2 = Off`)
//! - Screentone accents (`1 = Follow global WinRust settings`, `0 = Off`)
//!
//! Files live in `%APPDATA%\rust-explorer-*.txt` (BOM-free) and screentone settings
//! read directly from `%APPDATA%\topbar-screentone*.txt` so they stay in sync globally.
#![allow(unsafe_op_in_unsafe_fn)]

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU8, AtomicU16, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::HDC,
};

pub const SCALE_STEPS: [u16; 6] = [80, 90, 100, 115, 130, 150];

fn appdata_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(name))
}

fn read_u32(name: &str, default: u32) -> u32 {
    appdata_file(name)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim_start_matches('\u{feff}').trim().parse().ok())
        .unwrap_or(default)
}

fn write_u32(name: &str, val: u32) {
    if let Some(p) = appdata_file(name) {
        let _ = std::fs::write(p, val.to_string());
    }
}

static UI_SCALE: AtomicU16 = AtomicU16::new(0);
static DENSITY: AtomicU8 = AtomicU8::new(255);
static CHECKBOXES: AtomicU8 = AtomicU8::new(255);
static SCREENTONE_ON: AtomicU8 = AtomicU8::new(255);

pub fn ui_scale_pct() -> u16 {
    let v = UI_SCALE.load(Relaxed);
    if v != 0 {
        return v;
    }
    let loaded = read_u32("rust-explorer-scale.txt", 100).clamp(70, 180) as u16;
    UI_SCALE.store(loaded, Relaxed);
    loaded
}

pub fn set_ui_scale_pct(pct: u16) {
    let clamped = pct.clamp(75, 160);
    UI_SCALE.store(clamped, Relaxed);
    write_u32("rust-explorer-scale.txt", clamped as u32);
}

pub fn step_ui_scale(delta: i32) -> u16 {
    let cur = ui_scale_pct();
    let idx = SCALE_STEPS
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| (**v as i32 - cur as i32).abs())
        .map_or(2, |(i, _)| i);
    let next = (idx as i32 + delta).clamp(0, SCALE_STEPS.len() as i32 - 1) as usize;
    let pct = SCALE_STEPS[next];
    set_ui_scale_pct(pct);
    pct
}

/// 0 = Compact (30px), 1 = Normal (40px), 2 = Cozy (50px).
pub fn density() -> u8 {
    let v = DENSITY.load(Relaxed);
    if v != 255 {
        return v;
    }
    let loaded = read_u32("rust-explorer-density.txt", 1).min(2) as u8;
    DENSITY.store(loaded, Relaxed);
    loaded
}

pub fn set_density(d: u8) {
    let clamped = d.min(2);
    DENSITY.store(clamped, Relaxed);
    write_u32("rust-explorer-density.txt", clamped as u32);
}

#[inline]
pub fn density_row_h(d: u8) -> i32 {
    match d {
        0 => 30, // Compact
        2 => 50, // Cozy
        _ => 40, // Normal
    }
}

/// 0 = Auto (hover & selected), 1 = Always show, 2 = Off.
pub fn checkbox_mode() -> u8 {
    let v = CHECKBOXES.load(Relaxed);
    if v != 255 {
        return v;
    }
    let loaded = read_u32("rust-explorer-checkboxes.txt", 0).min(2) as u8;
    CHECKBOXES.store(loaded, Relaxed);
    loaded
}

pub fn set_checkbox_mode(m: u8) {
    let clamped = m.min(2);
    CHECKBOXES.store(clamped, Relaxed);
    write_u32("rust-explorer-checkboxes.txt", clamped as u32);
}

pub fn screentone_enabled() -> bool {
    let v = SCREENTONE_ON.load(Relaxed);
    if v != 255 {
        return v != 0;
    }
    let loaded = read_u32("rust-explorer-screentone.txt", 1) != 0;
    SCREENTONE_ON.store(loaded as u8, Relaxed);
    loaded
}

pub fn set_screentone_enabled(on: bool) {
    SCREENTONE_ON.store(on as u8, Relaxed);
    write_u32("rust-explorer-screentone.txt", on as u32);
}

/// Blends the exact taskbar/island full-surface screentone algorithm over `r`.
pub unsafe fn paint_screentone_surface(dc: HDC, r: RECT, bg_col: u32, text_col: u32, accent_col: u32, strength: f32) {
    if !screentone_enabled() {
        return;
    }
    let dot_c = winrust_common::screentone::theme_dot_color(bg_col, text_col, winrust_common::style::style().light());
    let dpr = crate::ui::scale().max(1.0);
    winrust_common::screentone::paint_dc_raw(
        dc as _,
        [r.left, r.top, r.right, r.bottom],
        dpr,
        dot_c,
        accent_col,
        winrust_common::screentone::Shape::Surface,
        strength,
    );
}

/// Blends a subtle global-synced screentone accent over `r` onto an arbitrary GDI `dc`
/// using the shared `winrust_common::screentone` engine.
pub unsafe fn paint_screentone_accent(dc: HDC, r: RECT, dot_col: u32, accent_col: u32, fade_right_only: bool, strength: f32) {
    if !screentone_enabled() {
        return;
    }
    let shape = if fade_right_only {
        winrust_common::screentone::Shape::RightFade
    } else {
        winrust_common::screentone::Shape::Edges
    };
    let dpr = crate::ui::scale().max(1.0);
    winrust_common::screentone::paint_dc_raw(
        dc as _,
        [r.left, r.top, r.right, r.bottom],
        dpr,
        dot_col,
        accent_col,
        shape,
        strength,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn density_and_scale_steps_are_monotonic() {
        assert!(density_row_h(0) < density_row_h(1));
        assert!(density_row_h(1) < density_row_h(2));
        assert_eq!(density_row_h(1), 40);
        for w in SCALE_STEPS.windows(2) {
            assert!(w[0] < w[1]);
        }
    }

    #[test]
    fn screentone_delegation_preserves_left_clean_and_marks_right() {
        let (w, h) = (120usize, 32usize);
        let mut px = vec![0xFF15_1515u32; w * h];
        let cfg = winrust_common::screentone::Config { mode: 3, cell_px: 6.0, alpha: 0.45, tint: 1 };
        winrust_common::screentone::apply_dib(
            &mut px,
            w,
            h,
            cfg,
            1.0,
            0x00E6_E8E2,
            0x0065_7796,
            winrust_common::screentone::Shape::RightFade,
            1.0,
        );
        let left_changed = (0..h).any(|y| px[y * w + 4] != 0xFF15_1515);
        let right_changed = (0..h).flat_map(|y| (w - 28..w).map(move |x| (x, y))).any(|(x, y)| px[y * w + x] != 0xFF15_1515);
        assert!(!left_changed, "left area behind text must remain untouched");
        assert!(right_changed, "right fade region should receive halftone dots");
    }
}
