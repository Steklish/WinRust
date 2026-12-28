//! Graph-style organic Quick Settings / Control Center (`Opt::GraphQuick != 0`).
//!
//! Renders the Quick Settings panel in the exact visual language of `graph_search`:
//! a sculpted, gently waving organic metaball silhouette with a deep matte dark ink core,
//! a crisp tight accent inner rim, and a wide dissolving 45° Ben-Day halftone accent dot cloud
//! rendered on a per-pixel-alpha `UpdateLayeredWindow` canvas with zero rectangular clipping.
//! Reuses 100% of `fly`'s existing radio, brightness, volume, media, output, and submenu logic.

use super::*;
use crate::graph_search::{
    COS45, Canvas, anim_speed, blend_over_px, blob_colors, blob_opacity, color_rgb,
    draw_circle_ring, draw_text_alpha, keep_above_screenfx, screentone_params, smoothstep_f,
    warp_amp,
};
use std::time::Instant;

const CLASS: &str = "topbar_graph_quick";
const TIMER_ID: usize = 91;
const FRAME_MS: u32 = 33; // ~30 fps gentle organic breathing while idle
const DRAG_FRAME_MS: u32 = 16; // 60 fps during appearing bloom and slider drags
const INTRO_SECS: f32 = 0.38;
const REFRESH_MSG: u32 = WM_APP + 219;
const POLL_TICKS: u32 = 18; // ~600 ms radio/battery/media state refresh
const FOCUS_GRACE_MS: u128 = 220;
const TOGGLE_DEBOUNCE_MS: u128 = 180;
const CLOSE_DEACT_MS: u64 = 380;

// Logical pixel layout metrics (multiplied by `dpr` at runtime).
const PAD_L: f32 = 72.0; // generous transparent margin so halftone dots never clip
const CORE_W_L: f32 = 368.0;
const INNER_X_L: f32 = 22.0;
const TILE_TOP_L: f32 = 20.0;
const TILE_ROW_H_L: f32 = 90.0;
const TILE_ORB_R_L: f32 = 24.0;
const SLIDER_ROW_H_L: f32 = 42.0;
const OUTPUT_ROW_H_L: f32 = 36.0;
const MEDIA_H_L: f32 = 60.0;
const FOOTER_H_L: f32 = 44.0;
const SECTION_GAP_L: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Tile(u8),
    TileMore(u8),
    BrightSlide,
    VolSlide,
    Mute,
    Mixer,
    Outputs,
    Media(i32),
    Settings,
}

#[derive(Clone, Copy, Debug)]
struct RectF {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}

impl RectF {
    const fn new(l: f32, t: f32, r: f32, b: f32) -> Self {
        Self { l, t, r, b }
    }
    fn cx(self) -> f32 {
        (self.l + self.r) * 0.5
    }
    fn cy(self) -> f32 {
        (self.t + self.b) * 0.5
    }
    fn w(self) -> f32 {
        (self.r - self.l).max(0.0)
    }
    fn h(self) -> f32 {
        (self.b - self.t).max(0.0)
    }
    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.l && x <= self.r && y >= self.t && y <= self.b
    }
    fn to_rect(self) -> RECT {
        RECT {
            left: self.l.round() as i32,
            top: self.t.round() as i32,
            right: self.r.round() as i32,
            bottom: self.b.round() as i32,
        }
    }
}

/// Sculpted rounded-box lobe for the organic metaball silhouette.
#[derive(Clone, Copy, Debug)]
struct Lobe {
    cx: f32,
    cy: f32,
    hx: f32,
    hy: f32,
    rad: f32,
    weight: f32,
}

/// Pure, DPI-scaled layout computed from visible tile count and brightness availability.
#[derive(Clone, Debug)]
struct Layout {
    win_w: f32,
    win_h: f32,
    core: RectF,
    lobes: Vec<Lobe>,
    tile_orbs: Vec<(u8, f32, f32, f32, RectF, Option<RectF>)>, // (id, cx, cy, r, hit_rect, more_rect)
    bright_row: Option<(RectF, RectF, RectF)>, // (icon, track, pct)
    vol_row: (RectF, RectF, RectF, RectF), // (mute, track, pct, mixer)
    output_row: RectF,
    media_card: RectF,
    media_btns: [RectF; 3],
    battery_pill: RectF,
    gear_btn: RectF,
}

fn build_layout(tile_ids: &[u8], has_bright: bool, dpr: f32) -> Layout {
    let s = |v: f32| v * dpr;
    let pad = s(PAD_L);
    let cw = s(CORE_W_L);
    let core_l = pad;
    let core_r = pad + cw;
    let core_t = pad;

    let rows = tile_ids.len().div_ceil(3).max(1) as f32;
    let tile_top = core_t + s(TILE_TOP_L);
    let tiles_h = rows * s(TILE_ROW_H_L);
    let tile_bot = tile_top + tiles_h;

    let inner_l = core_l + s(INNER_X_L);
    let inner_r = core_r - s(INNER_X_L);
    let inner_w = inner_r - inner_l;
    let col_w = inner_w / 3.0;
    let orb_r = s(TILE_ORB_R_L);

    let mut tile_orbs = Vec::with_capacity(tile_ids.len());
    for (idx, &id) in tile_ids.iter().enumerate() {
        let row = (idx / 3) as f32;
        let col = (idx % 3) as f32;
        let cell_l = inner_l + col * col_w;
        let cell_t = tile_top + row * s(TILE_ROW_H_L);
        let cx = cell_l + col_w * 0.5;
        let cy = cell_t + orb_r + s(4.0);
        let hit = RectF::new(cell_l + s(2.0), cell_t, cell_l + col_w - s(2.0), cell_t + s(TILE_ROW_H_L - 4.0));
        let more = matches!(id, 0 | 1 | 6).then(|| {
            let mr = s(12.0);
            let mcx = cx + orb_r + s(11.0);
            let mcy = cy;
            RectF::new(mcx - mr, mcy - mr, mcx + mr, mcy + mr)
        });
        tile_orbs.push((id, cx, cy, orb_r, hit, more));
    }

    // Sliders + output device lobe
    let sl_top = tile_bot + s(SECTION_GAP_L);
    let mut y = sl_top + s(10.0);
    let bright_row = if has_bright {
        let ico = RectF::new(inner_l, y + s(4.0), inner_l + s(32.0), y + s(36.0));
        let track = RectF::new(inner_l + s(38.0), y + s(2.0), inner_r - s(46.0), y + s(38.0));
        let pct = RectF::new(inner_r - s(44.0), y, inner_r, y + s(40.0));
        y += s(SLIDER_ROW_H_L);
        Some((ico, track, pct))
    } else {
        None
    };
    let mute = RectF::new(inner_l, y + s(4.0), inner_l + s(32.0), y + s(36.0));
    let mixer = RectF::new(inner_r - s(32.0), y + s(4.0), inner_r, y + s(36.0));
    let vol_track = RectF::new(inner_l + s(38.0), y + s(2.0), inner_r - s(76.0), y + s(38.0));
    let vol_pct = RectF::new(inner_r - s(74.0), y, inner_r - s(34.0), y + s(40.0));
    y += s(SLIDER_ROW_H_L + 4.0);
    let output_row = RectF::new(inner_l, y, inner_r, y + s(OUTPUT_ROW_H_L));
    let sl_bot = output_row.b + s(10.0);

    // Media card lobe
    let media_top = sl_bot + s(SECTION_GAP_L);
    let media_card = RectF::new(inner_l, media_top, inner_r, media_top + s(MEDIA_H_L));
    let btn_sz = s(34.0);
    let btn_gap = s(4.0);
    let btns_r = inner_r - s(8.0);
    let btn_y = media_card.cy() - btn_sz * 0.5;
    let media_btns = [
        RectF::new(btns_r - btn_sz * 3.0 - btn_gap * 2.0, btn_y, btns_r - btn_sz * 2.0 - btn_gap * 2.0, btn_y + btn_sz),
        RectF::new(btns_r - btn_sz * 2.0 - btn_gap, btn_y, btns_r - btn_sz - btn_gap, btn_y + btn_sz),
        RectF::new(btns_r - btn_sz, btn_y, btns_r, btn_y + btn_sz),
    ];

    // Footer: battery capsule (bottom-left) + settings gear orb (bottom-right)
    let foot_top = media_card.b + s(SECTION_GAP_L);
    let battery_pill = RectF::new(inner_l, foot_top + s(2.0), inner_l + s(96.0), foot_top + s(FOOTER_H_L - 2.0));
    let gear_d = s(40.0);
    let gear_btn = RectF::new(inner_r - gear_d, foot_top + s(2.0), inner_r, foot_top + s(2.0) + gear_d);
    let core_b = foot_top + s(FOOTER_H_L + 10.0);

    let core = RectF::new(core_l, core_t, core_r, core_b);
    let win_w = core_r + pad;
    let win_h = core_b + pad;

    // Build sculpted organic metaball lobes matching the panel sections so the silhouette
    // breathes like a single fused liquid-ink constellation instead of a flat rectangle.
    let cx = core.cx();
    let lobes = vec![
        // Upper tile cluster lobe
        Lobe {
            cx,
            cy: (tile_top + tile_bot) * 0.5 - s(2.0),
            hx: cw * 0.5 - s(4.0),
            hy: (tile_bot - tile_top) * 0.5 + s(12.0),
            rad: s(44.0),
            weight: 1.0,
        },
        // Middle sliders + output lobe (slightly broader for organic waist curve)
        Lobe {
            cx,
            cy: (sl_top + sl_bot) * 0.5,
            hx: cw * 0.5 + s(4.0),
            hy: (sl_bot - sl_top) * 0.5 + s(6.0),
            rad: s(38.0),
            weight: 1.0,
        },
        // Lower media lobe (gently tucked inward)
        Lobe {
            cx,
            cy: media_card.cy(),
            hx: cw * 0.5 - s(10.0),
            hy: media_card.h() * 0.5 + s(8.0),
            rad: s(34.0),
            weight: 0.96,
        },
        // Bottom-left battery foot lobe
        Lobe {
            cx: battery_pill.cx() + s(8.0),
            cy: battery_pill.cy(),
            hx: battery_pill.w() * 0.5 + s(14.0),
            hy: battery_pill.h() * 0.5 + s(12.0),
            rad: s(28.0),
            weight: 0.90,
        },
        // Bottom-right gear foot lobe
        Lobe {
            cx: gear_btn.cx() - s(2.0),
            cy: gear_btn.cy(),
            hx: gear_btn.w() * 0.5 + s(16.0),
            hy: gear_btn.h() * 0.5 + s(16.0),
            rad: s(28.0),
            weight: 0.90,
        },
        // Subtle bridging spine connecting all sections cleanly
        Lobe {
            cx,
            cy: (tile_bot + media_card.b) * 0.5,
            hx: cw * 0.34,
            hy: (media_card.b - tile_bot) * 0.5 + s(18.0),
            rad: s(32.0),
            weight: 0.85,
        },
    ];

    Layout {
        win_w,
        win_h,
        core,
        lobes,
        tile_orbs,
        bright_row,
        vol_row: (mute, vol_track, vol_pct, mixer),
        output_row,
        media_card,
        media_btns,
        battery_pill,
        gear_btn,
    }
}

/// Signed distance to a rounded box centered at `(lobe.cx, lobe.cy)`.
#[inline]
fn sd_round_box(px: f32, py: f32, l: &Lobe) -> f32 {
    let qx = (px - l.cx).abs() - (l.hx - l.rad).max(0.0);
    let qy = (py - l.cy).abs() - (l.hy - l.rad).max(0.0);
    let out = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    out + inside - l.rad
}

/// Evaluates the smooth fused metaball potential field `phi` across the rounded-box lobes.
fn eval_field(wx: f32, wy: f32, lobes: &[Lobe], inv_falloff: f32) -> f32 {
    let mut phi = 0.0_f32;
    for l in lobes {
        let d = sd_round_box(wx, wy, l);
        let t = (1.0 - (d * inv_falloff).max(0.0)).clamp(0.0, 1.0);
        phi += t * t * l.weight;
    }
    phi
}

#[cfg(test)]
fn hit_test(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    hit_test_bodies(layout, &[], x, y)
}

struct FontCache {
    key: u64,
    semi: HFONT,
    small: HFONT,
    tiny: HFONT,
    glyph: HFONT,
    glyph_sm: HFONT,
}

impl FontCache {
    unsafe fn drop_res(&mut self) {
        for f in [self.semi, self.small, self.tiny, self.glyph, self.glyph_sm] {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TileBody {
    dx: f32,
    dy: f32,
    vx: f32,
    vy: f32,
}

#[derive(Clone, Copy, Debug)]
struct ConstellationEdge {
    a: usize,
    b: usize,
    alpha: f32,
    target: f32,
}

struct Physics {
    bodies: Vec<TileBody>,
    edges: Vec<ConstellationEdge>,
    seed: u64,
    next_rewire: f32,
    last_t: f32,
}

#[inline]
fn next_u64(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn next_f01(seed: &mut u64) -> f32 {
    ((next_u64(seed) >> 40) as f32) / ((1u32 << 24) as f32)
}

impl Physics {
    fn new(n: usize, seed: u64) -> Self {
        let mut s = seed;
        let bodies = (0..n)
            .map(|_| TileBody {
                dx: (next_f01(&mut s) - 0.5) * 6.0,
                dy: (next_f01(&mut s) - 0.5) * 4.0,
                vx: (next_f01(&mut s) - 0.5) * 14.0,
                vy: (next_f01(&mut s) - 0.5) * 12.0,
            })
            .collect();
        let mut p = Self {
            bodies,
            edges: Vec::new(),
            seed: s,
            next_rewire: 2.2,
            last_t: 0.0,
        };
        p.seed_initial_edges(n);
        p
    }

    fn has_edge(&self, a: usize, b: usize) -> bool {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        self.edges.iter().any(|e| {
            let (elo, ehi) = if e.a < e.b { (e.a, e.b) } else { (e.b, e.a) };
            elo == lo && ehi == hi && e.target > 0.01
        })
    }

    fn seed_initial_edges(&mut self, n: usize) {
        self.edges.clear();
        if n < 2 {
            return;
        }
        let target_count = (n + 1).clamp(3, 10);
        for _ in 0..48 {
            if self.edges.len() >= target_count {
                break;
            }
            let a = (next_u64(&mut self.seed) as usize) % n;
            let b = (next_u64(&mut self.seed) as usize) % n;
            if a == b || self.has_edge(a, b) {
                continue;
            }
            // Prefer reasonable constellations without spamming edge-to-edge spaghetti.
            let (ar, ac) = (a / 3, a % 3);
            let (br, bc) = (b / 3, b % 3);
            let grid_d = (ar as i32 - br as i32).abs() + (ac as i32 - bc as i32).abs();
            if grid_d <= 2 || next_f01(&mut self.seed) < 0.25 {
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                self.edges.push(ConstellationEdge {
                    a: lo,
                    b: hi,
                    alpha: 0.55 + next_f01(&mut self.seed) * 0.45,
                    target: 1.0,
                });
            }
        }
    }

    fn resize_if_needed(&mut self, n: usize) {
        if self.bodies.len() != n {
            *self = Self::new(n, self.seed.wrapping_add(17));
        }
    }

    /// Gives neighboring orbs a gentle radial kick when an orb is clicked.
    fn pulse_from(&mut self, layout: &Layout, clicked_idx: usize, dpr: f32) {
        if clicked_idx >= self.bodies.len() || clicked_idx >= layout.tile_orbs.len() {
            return;
        }
        let bx = layout.tile_orbs[clicked_idx].1 + self.bodies[clicked_idx].dx;
        let by = layout.tile_orbs[clicked_idx].2 + self.bodies[clicked_idx].dy;
        for i in 0..self.bodies.len().min(layout.tile_orbs.len()) {
            if i == clicked_idx {
                continue;
            }
            let ox = layout.tile_orbs[i].1 + self.bodies[i].dx - bx;
            let oy = layout.tile_orbs[i].2 + self.bodies[i].dy - by;
            let d = ox.hypot(oy).max(1.0);
            let kick = (68.0 * dpr) / (1.0 + d / (85.0 * dpr));
            self.bodies[i].vx += (ox / d) * kick;
            self.bodies[i].vy += (oy / d) * kick;
        }
    }

    fn step(&mut self, layout: &Layout, dt: f32, time_s: f32, dpr: f32, w_amp: f32, hover_id: Option<u8>) {
        let n = layout.tile_orbs.len();
        self.resize_if_needed(n);
        if n == 0 || dt <= 0.0001 {
            return;
        }
        let dt = dt.min(0.05);
        let speed = anim_speed().clamp(0.4, 2.0);
        let motion_on = w_amp > 0.01;
        let drift_scale = if motion_on { w_amp.clamp(0.3, 1.8) } else { 0.0 };

        // 1. Periodically fade out one random link and spawn a fresh random link.
        if motion_on && time_s >= self.next_rewire && n >= 2 {
            self.next_rewire = time_s + 1.8 + next_f01(&mut self.seed) * 2.2;
            let active_links: Vec<usize> = self
                .edges
                .iter()
                .enumerate()
                .filter(|(_, e)| e.target > 0.5)
                .map(|(i, _)| i)
                .collect();
            if active_links.len() >= (n + 1).min(9) && !active_links.is_empty() {
                let drop_i = active_links[(next_u64(&mut self.seed) as usize) % active_links.len()];
                self.edges[drop_i].target = 0.0;
            }
            for _ in 0..16 {
                let a = (next_u64(&mut self.seed) as usize) % n;
                let b = (next_u64(&mut self.seed) as usize) % n;
                if a != b && !self.has_edge(a, b) {
                    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                    self.edges.push(ConstellationEdge {
                        a: lo,
                        b: hi,
                        alpha: 0.0,
                        target: 1.0,
                    });
                    break;
                }
            }
        }
        for e in &mut self.edges {
            let rate = 1.9 * dt;
            if e.alpha < e.target {
                e.alpha = (e.alpha + rate).min(e.target);
            } else if e.alpha > e.target {
                e.alpha = (e.alpha - rate).max(e.target);
            }
        }
        self.edges.retain(|e| e.target > 0.01 || e.alpha > 0.01);

        // 2. Accumulate forces: home tether + pairwise Coulomb push-away + random link springs + gentle wander.
        let mut fx = vec![0.0_f32; n];
        let mut fy = vec![0.0_f32; n];
        let max_off_x = 18.0 * dpr * (0.65 + 0.35 * drift_scale.max(0.5));
        let max_off_y = 12.0 * dpr * (0.65 + 0.35 * drift_scale.max(0.5));
        let min_sep = (TILE_ORB_R_L * 2.0 + 52.0) * dpr;
        let repel_k = 520.0 * dpr * drift_scale.max(0.35);

        for i in 0..n {
            let b = self.bodies[i];
            let id = layout.tile_orbs[i].0;
            let is_hov = hover_id == Some(id);
            // Soft home spring keeps the 3x3 layout readable while still allowing free wandering.
            let tether = if is_hov { 14.0 } else { 2.6 };
            fx[i] += -b.dx * tether;
            fy[i] += -b.dy * tether;
            // Gentle continuous wander impulse so orbs keep swimming organically.
            if motion_on && !is_hov {
                let fid = id as f32;
                let wx = (time_s * (0.85 + fid * 0.09) + fid * 2.31).sin()
                    + 0.45 * (time_s * 0.41 - fid * 1.13).cos();
                let wy = (time_s * (0.72 + fid * 0.11) + fid * 1.57).cos()
                    + 0.45 * (time_s * 0.37 + fid * 1.89).sin();
                fx[i] += wx * 46.0 * dpr * drift_scale;
                fy[i] += wy * 34.0 * dpr * drift_scale;
            }
        }

        // Pairwise repulsion: orbs push each other away when they drift close!
        for i in 0..n {
            let pi_x = layout.tile_orbs[i].1 + self.bodies[i].dx;
            let pi_y = layout.tile_orbs[i].2 + self.bodies[i].dy;
            for j in (i + 1)..n {
                let pj_x = layout.tile_orbs[j].1 + self.bodies[j].dx;
                let pj_y = layout.tile_orbs[j].2 + self.bodies[j].dy;
                let dx = pj_x - pi_x;
                let dy = pj_y - pi_y;
                let d = dx.hypot(dy).max(1.0);
                let boost_h = if hover_id == Some(layout.tile_orbs[i].0) || hover_id == Some(layout.tile_orbs[j].0) {
                    1.55
                } else {
                    1.0
                };
                if d < min_sep * 1.35 {
                    let norm = (1.0 - d / (min_sep * 1.35)).clamp(0.0, 1.0);
                    let f = repel_k * (norm * norm + 0.18 * norm) * boost_h;
                    let ux = dx / d;
                    let uy = dy / d;
                    fx[i] -= ux * f;
                    fy[i] -= uy * f;
                    fx[j] += ux * f;
                    fy[j] += uy * f;
                }
            }
        }

        // Linked-edge weak spring tug: connected orbs gently pull toward a comfortable rest span.
        let rest_span = 112.0 * dpr;
        for e in &self.edges {
            if e.a >= n || e.b >= n || e.alpha <= 0.05 {
                continue;
            }
            let pax = layout.tile_orbs[e.a].1 + self.bodies[e.a].dx;
            let pay = layout.tile_orbs[e.a].2 + self.bodies[e.a].dy;
            let pbx = layout.tile_orbs[e.b].1 + self.bodies[e.b].dx;
            let pby = layout.tile_orbs[e.b].2 + self.bodies[e.b].dy;
            let dx = pbx - pax;
            let dy = pby - pay;
            let d = dx.hypot(dy).max(1.0);
            let stretch = d - rest_span;
            if stretch > 0.0 {
                let f = stretch * 1.15 * e.alpha;
                let ux = dx / d;
                let uy = dy / d;
                fx[e.a] += ux * f;
                fy[e.a] += uy * f;
                fx[e.b] -= ux * f;
                fy[e.b] -= uy * f;
            }
        }

        // 3. Semi-implicit Euler integrate with viscous liquid damping & soft box walls.
        for i in 0..n {
            let is_hov = hover_id == Some(layout.tile_orbs[i].0);
            let damp = (-((if is_hov { 9.5 } else { 3.2 }) * dt)).exp();
            let b = &mut self.bodies[i];
            b.vx = (b.vx + fx[i] * dt * speed) * damp;
            b.vy = (b.vy + fy[i] * dt * speed) * damp;
            b.dx += b.vx * dt;
            b.dy += b.vy * dt;
            if b.dx > max_off_x {
                b.dx = max_off_x;
                b.vx *= -0.45;
            } else if b.dx < -max_off_x {
                b.dx = -max_off_x;
                b.vx *= -0.45;
            }
            if b.dy > max_off_y {
                b.dy = max_off_y;
                b.vy *= -0.45;
            } else if b.dy < -max_off_y {
                b.dy = -max_off_y;
                b.vy *= -0.45;
            }
        }
    }
}

struct State {
    hwnd: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dpr: f32,
    detached: bool,
    open_at: Instant,
    canvas: Option<Canvas>,
    scratch: Option<Canvas>,
    fonts: Option<FontCache>,
    snap: fly::QuickSnapshot,
    layout: Layout,
    physics: Physics,
    hover: Option<Hit>,
    drag: u8, // 0 none, 1 vol, 2 bright
    intro_done: bool,
    tick_n: u32,
    closing: bool,
}

#[inline]
fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.45;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

#[inline]
fn bloom_scale(open_t: f32, no_bounce: bool) -> f32 {
    if no_bounce || open_t >= 1.0 {
        1.0
    } else {
        0.52 + 0.48 * ease_out_back(open_t)
    }
}

fn hit_test_bodies(layout: &Layout, bodies: &[TileBody], x: f32, y: f32) -> Option<Hit> {
    for (idx, &(id, _, _, _, hit, more)) in layout.tile_orbs.iter().enumerate() {
        let (dx, dy) = bodies.get(idx).map_or((0.0, 0.0), |b| (b.dx, b.dy));
        if let Some(mr) = more {
            let dmr = RectF::new(mr.l + dx, mr.t + dy, mr.r + dx, mr.b + dy);
            if dmr.contains(x, y) {
                return Some(Hit::TileMore(id));
            }
        }
        let dhit = RectF::new(hit.l + dx, hit.t + dy, hit.r + dx, hit.b + dy);
        if dhit.contains(x, y) {
            return Some(Hit::Tile(id));
        }
    }
    if let Some((_, tr, _)) = layout.bright_row && tr.contains(x, y) {
        return Some(Hit::BrightSlide);
    }
    let (mute, vtr, _, mixer) = layout.vol_row;
    if mute.contains(x, y) {
        return Some(Hit::Mute);
    }
    if mixer.contains(x, y) {
        return Some(Hit::Mixer);
    }
    if vtr.contains(x, y) {
        return Some(Hit::VolSlide);
    }
    if layout.output_row.contains(x, y) {
        return Some(Hit::Outputs);
    }
    for (j, rc) in layout.media_btns.iter().enumerate() {
        if rc.contains(x, y) {
            return Some(Hit::Media(j as i32));
        }
    }
    if layout.gear_btn.contains(x, y) {
        return Some(Hit::Settings);
    }
    None
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static REG_ONCE: Cell<bool> = const { Cell::new(false) };
    static LAST_DEACT_MS: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn is_open() -> bool {
    STATE
        .try_with(|cell| {
            cell.try_borrow()
                .ok()
                .is_some_and(|slot| slot.as_ref().is_some_and(|s| !s.closing && unsafe { IsWindow(s.hwnd) } != 0))
        })
        .unwrap_or(false)
}

pub(crate) fn is_detached() -> bool {
    STATE
        .try_with(|cell| {
            cell.try_borrow()
                .ok()
                .is_some_and(|slot| slot.as_ref().is_some_and(|s| !s.closing && s.detached && unsafe { IsWindow(s.hwnd) } != 0))
        })
        .unwrap_or(false)
}

pub(crate) unsafe fn close() {
    let hw = STATE
        .try_with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(st) = slot.as_mut() {
                    st.closing = true;
                    return st.hwnd;
                }
            }
            null_mut()
        })
        .unwrap_or(null_mut());
    if !hw.is_null() && IsWindow(hw) != 0 {
        DestroyWindow(hw);
    }
}

pub(crate) unsafe fn toggle_click() {
    let now = now_ms();
    if is_open() {
        close();
        return;
    }
    if now.saturating_sub(LAST_DEACT_MS.get()) < CLOSE_DEACT_MS {
        return;
    }
    open(None, false);
}

pub(crate) unsafe fn toggle() {
    let open_age_ms = STATE
        .try_with(|cell| {
            cell.try_borrow().ok().and_then(|slot| {
                slot.as_ref()
                    .filter(|s| !s.closing && IsWindow(s.hwnd) != 0)
                    .map(|s| s.open_at.elapsed().as_millis())
            })
        })
        .ok()
        .flatten();
    if let Some(age) = open_age_ms {
        if age >= TOGGLE_DEBOUNCE_MS {
            close();
        }
        return;
    }
    open(None, false);
}

pub(crate) unsafe fn open_anchored(x: i32, y: i32, detached: bool) {
    open(Some((x, y)), detached);
}

unsafe fn ensure_fonts(st: &mut State) {
    let uf = match opt(Opt::GraphFontIdx) {
        1 => "Segoe UI Variable Display",
        2 => "Consolas",
        3 => "Bahnschrift",
        4 => "Cascadia Mono",
        5 => "Georgia",
        _ => ui_face(),
    };
    let key = crate::paint::key_of(((st.dpr * 100.0).round() as i32, uf));
    if st.fonts.as_ref().is_some_and(|f| f.key == key) {
        return;
    }
    if let Some(mut old) = st.fonts.take() {
        old.drop_res();
    }
    let fw_u = wide(uf);
    let fw_g = wide("Segoe Fluent Icons");
    let d = st.dpr;
    let mk = |h: f32, wt: i32, face: &[u16]| {
        CreateFontW(-(h * d).round().max(9.0) as i32, 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr())
    };
    st.fonts = Some(FontCache {
        key,
        semi: mk(13.0, 600, &fw_u),
        small: mk(11.5, 500, &fw_u),
        tiny: mk(10.5, 500, &fw_u),
        glyph: mk(18.0, 400, &fw_g),
        glyph_sm: mk(12.5, 400, &fw_g),
    });
}

unsafe fn ensure_canvas(st: &mut State) -> bool {
    let need_c = st.canvas.as_ref().is_none_or(|c| c.w != st.w || c.h != st.h);
    if need_c {
        if let Some(mut old) = st.canvas.take() {
            old.drop_res();
        }
        st.canvas = Canvas::new(st.w, st.h);
    }
    let sw = (st.w.max(320)).min(640);
    let sh = (88.0 * st.dpr).ceil() as i32;
    let need_s = st.scratch.as_ref().is_none_or(|c| c.w != sw || c.h != sh);
    if need_s {
        if let Some(mut old) = st.scratch.take() {
            old.drop_res();
        }
        st.scratch = Canvas::new(sw, sh);
    }
    st.canvas.is_some() && st.scratch.is_some()
}

/// Fills a smooth anti-aliased disk directly into premultiplied BGRA.
unsafe fn draw_disk(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, col_rgb: (f32, f32, f32), alpha: f32) {
    if r <= 0.3 || alpha <= 0.008 {
        return;
    }
    let (cr, cg, cb) = col_rgb;
    let cw = canvas.w;
    let ch = canvas.h;
    let l = (cx - r - 1.5).floor().max(0.0) as i32;
    let t = (cy - r - 1.5).floor().max(0.0) as i32;
    let ri = (cx + r + 1.5).ceil().min(cw as f32) as i32;
    let bo = (cy + r + 1.5).ceil().min(ch as f32) as i32;
    let ptr = canvas.bits;
    for y in t..bo {
        let dy = y as f32 + 0.5 - cy;
        let row = (y as usize) * (cw as usize);
        for x in l..ri {
            let dx = x as f32 + 0.5 - cx;
            let d = dx.hypot(dy);
            if d < r + 1.0 {
                let cov = smoothstep_f(r + 0.85, r - 0.85, d) * alpha;
                if cov > 0.008 {
                    let dst = ptr.add(row + x as usize);
                    *dst = blend_over_px(*dst, cr, cg, cb, cov);
                }
            }
        }
    }
}

/// Draws a soft radial glow disk (for active orbs and slider thumbs).
unsafe fn draw_glow(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, col_rgb: (f32, f32, f32), alpha: f32) {
    if r <= 1.0 || alpha <= 0.008 {
        return;
    }
    let (cr, cg, cb) = col_rgb;
    let cw = canvas.w;
    let ch = canvas.h;
    let l = (cx - r).floor().max(0.0) as i32;
    let t = (cy - r).floor().max(0.0) as i32;
    let ri = (cx + r).ceil().min(cw as f32) as i32;
    let bo = (cy + r).ceil().min(ch as f32) as i32;
    let inv_r = 1.0 / r;
    let ptr = canvas.bits;
    for y in t..bo {
        let dy = y as f32 + 0.5 - cy;
        let row = (y as usize) * (cw as usize);
        for x in l..ri {
            let dx = x as f32 + 0.5 - cx;
            let d = dx.hypot(dy);
            if d < r {
                let g = 1.0 - d * inv_r;
                let a = g * g * alpha;
                if a > 0.005 {
                    let dst = ptr.add(row + x as usize);
                    *dst = blend_over_px(*dst, cr, cg, cb, a);
                }
            }
        }
    }
}

/// Draws a crisp anti-aliased rounded pill/capsule with optional subtle border.
unsafe fn draw_pill(
    canvas: &mut Canvas,
    rc: RectF,
    rad: f32,
    fill_rgb: (f32, f32, f32),
    fill_a: f32,
    border_rgb: (f32, f32, f32),
    border_a: f32,
    border_w: f32,
) {
    let cw = canvas.w;
    let ch = canvas.h;
    let l = (rc.l - 2.0).floor().max(0.0) as i32;
    let t = (rc.t - 2.0).floor().max(0.0) as i32;
    let ri = (rc.r + 2.0).ceil().min(cw as f32) as i32;
    let bo = (rc.b + 2.0).ceil().min(ch as f32) as i32;
    let cx = rc.cx();
    let cy = rc.cy();
    let hx = rc.w() * 0.5;
    let hy = rc.h() * 0.5;
    let r = rad.min(hx).min(hy).max(0.5);
    let ptr = canvas.bits;
    for y in t..bo {
        let py = y as f32 + 0.5;
        let row = (y as usize) * (cw as usize);
        let qy = (py - cy).abs() - (hy - r);
        for x in l..ri {
            let px = x as f32 + 0.5;
            let qx = (px - cx).abs() - (hx - r);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            if d > 1.2 {
                continue;
            }
            let dst = ptr.add(row + x as usize);
            let mut out = *dst;
            if fill_a > 0.005 {
                let cov = smoothstep_f(0.85, -0.85, d) * fill_a;
                if cov > 0.005 {
                    out = blend_over_px(out, fill_rgb.0, fill_rgb.1, fill_rgb.2, cov);
                }
            }
            if border_a > 0.005 && border_w > 0.1 {
                let bd = (d + border_w * 0.5).abs() - border_w * 0.5;
                if bd < 1.0 {
                    let bcov = smoothstep_f(0.8, -0.8, bd) * border_a;
                    if bcov > 0.005 {
                        out = blend_over_px(out, border_rgb.0, border_rgb.1, border_rgb.2, bcov);
                    }
                }
            }
            *dst = out;
        }
    }
}

/// Draws a delicate thin glowing line connecting active tile orbs (constellation touch).
unsafe fn draw_line_soft(canvas: &mut Canvas, p0: (f32, f32), p1: (f32, f32), col_rgb: (f32, f32, f32), w: f32, alpha: f32) {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let l2 = dx * dx + dy * dy;
    if l2 < 1.0 {
        return;
    }
    let inv_l2 = 1.0 / l2;
    let cw = canvas.w;
    let ch = canvas.h;
    let pad = w + 2.0;
    let l = (p0.0.min(p1.0) - pad).floor().max(0.0) as i32;
    let t = (p0.1.min(p1.1) - pad).floor().max(0.0) as i32;
    let ri = (p0.0.max(p1.0) + pad).ceil().min(cw as f32) as i32;
    let bo = (p0.1.max(p1.1) + pad).ceil().min(ch as f32) as i32;
    let ptr = canvas.bits;
    for y in t..bo {
        let py = y as f32 + 0.5;
        let row = (y as usize) * (cw as usize);
        for x in l..ri {
            let px = x as f32 + 0.5;
            let u = (((px - p0.0) * dx + (py - p0.1) * dy) * inv_l2).clamp(0.0, 1.0);
            let qx = p0.0 + dx * u - px;
            let qy = p0.1 + dy * u - py;
            let d = qx.hypot(qy);
            if d < w + 1.0 {
                let cov = smoothstep_f(w + 0.7, (w - 0.7).max(0.0), d) * alpha;
                if cov > 0.005 {
                    let dst = ptr.add(row + x as usize);
                    *dst = blend_over_px(*dst, col_rgb.0, col_rgb.1, col_rgb.2, cov);
                }
            }
        }
    }
}

/// Renders the sculpted metaball body with Graph Search's exact 45° Ben-Day dissolving halftone rim.
unsafe fn draw_metaball_body(canvas: &mut Canvas, layout: &Layout, dpr: f32, time_s: f32, open_a: f32, scale: f32) {
    let p = pal();
    let light = style().light();
    let use_st = opt(Opt::GraphNoScreentone) == 0;
    let w_amp = warp_amp();
    let opacity = blob_opacity() * open_a;
    let (cell, dot_col, thresh_outer, thresh_core) = screentone_params(dpr, p.bg, p.text, p.accent, light);
    let inv_cell = 1.0 / cell;
    let dc = COS45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let ((fr, fg, fb), _) = blob_colors(p.bg, p.text, p.accent);
    let (dot_r, dot_g, dot_b) = color_rgb(dot_col);
    let (ar, ag, ab) = color_rgb(p.accent);

    let falloff = (if use_st { 56.0 } else { 36.0 }) * dpr;
    let inv_falloff = 1.0 / falloff.max(8.0);
    let warp_a = 7.4 * dpr * w_amp;
    let warp_b = 2.9 * dpr * w_amp;

    // Scale lobes outward from the center during the liquid bloom intro animation.
    let cx0 = layout.core.cx();
    let cy0 = layout.core.cy();
    let scaled_lobes: Vec<Lobe> = if (scale - 1.0).abs() > 0.002 {
        layout
            .lobes
            .iter()
            .map(|l| Lobe {
                cx: cx0 + (l.cx - cx0) * scale,
                cy: cy0 + (l.cy - cy0) * scale,
                hx: l.hx * scale,
                hy: l.hy * scale,
                rad: l.rad * scale,
                weight: l.weight,
            })
            .collect()
    } else {
        Vec::new()
    };
    let lobes = if scaled_lobes.is_empty() { &layout.lobes } else { &scaled_lobes };

    const STEP: usize = 4;
    let w = canvas.w as usize;
    let h = canvas.h as usize;
    let gw = (w + STEP - 1) / STEP + 1;
    let gh = (h + STEP - 1) / STEP + 1;
    let mut grid = vec![0.0_f32; gw * gh];

    for gy in 0..gh {
        let fy = (gy * STEP) as f32;
        let row = gy * gw;
        for gx in 0..gw {
            let fx = (gx * STEP) as f32;
            let (wx, wy) = if warp_a > 0.01 {
                (
                    fx + (fy * 0.026 + fx * 0.009 + time_s * 1.45).sin() * warp_a
                        + (fy * 0.015 - time_s * 1.00).cos() * warp_b,
                    fy + (fx * 0.024 - fy * 0.011 - time_s * 1.20).cos() * warp_a
                        + (fx * 0.013 + time_s * 0.85).sin() * warp_b,
                )
            } else {
                (fx, fy)
            };
            grid[row + gx] = eval_field(wx, wy, lobes, inv_falloff);
        }
    }

    let eff_outer = if use_st { thresh_outer * 0.92 } else { 0.468 };
    let eff_core = if use_st { thresh_core } else { 0.50 };
    let inv_band = 1.0 / (eff_core - eff_outer).max(0.05);
    let inv_step = 1.0 / STEP as f32;
    let cptr = canvas.bits;

    for ly in 0..h {
        let gy = ly / STEP;
        let ty = (ly - gy * STEP) as f32 * inv_step;
        let grow0 = gy * gw;
        let grow1 = grow0 + gw;
        let fy = ly as f32;
        let mut rx = (-fy * COS45) * inv_cell;
        let mut ry = (fy * COS45) * inv_cell;
        let prow = ly * w;
        for lx in 0..w {
            let gx = lx / STEP;
            let tx = (lx - gx * STEP) as f32 * inv_step;
            let v00 = grid[grow0 + gx];
            let v10 = grid[grow0 + gx + 1];
            let v01 = grid[grow1 + gx];
            let v11 = grid[grow1 + gx + 1];
            let v0 = v00 + (v10 - v00) * tx;
            let v1 = v01 + (v11 - v01) * tx;
            let phi = v0 + (v1 - v0) * ty;

            let cur_rx = rx;
            let cur_ry = ry;
            rx += dc;
            ry += dc;
            if phi <= eff_outer {
                continue;
            }
            let dst = cptr.add(prow + lx);
            if use_st {
                if phi >= eff_core {
                    // Tight crisp warm-accent inner rim just inside the matte ink core (Image 1).
                    let edge_k = ((phi - eff_core) * 7.0).clamp(0.0, 1.0);
                    let rr = ar + (fr - ar) * edge_k;
                    let rg = ag + (fg - ag) * edge_k;
                    let rb = ab + (fb - ab) * edge_k;
                    *dst = blend_over_px(*dst, rr, rg, rb, opacity);
                } else {
                    let t = ((phi - eff_outer) * inv_band).clamp(0.0, 1.0);
                    let r_dot = 0.72 * t.sqrt();
                    let max_d = r_dot + dot_edge;
                    let cx = cur_rx - cur_rx.floor() - 0.5;
                    let cy = cur_ry - cur_ry.floor() - 0.5;
                    let d2 = cx * cx + cy * cy;
                    if d2 >= max_d * max_d {
                        continue;
                    }
                    let dist = d2.sqrt();
                    let cov = smoothstep_f(max_d, r_dot - dot_edge, dist);
                    if cov > 0.008 {
                        *dst = blend_over_px(*dst, dot_r, dot_g, dot_b, cov * opacity * 0.96);
                    }
                }
            } else {
                let cov = smoothstep_f(0.50 - 0.032, 0.50 + 0.032, phi);
                if cov > 0.008 {
                    *dst = blend_over_px(*dst, fr, fg, fb, cov * opacity);
                }
            }
        }
    }
}

unsafe fn render(st: &mut State) {
    ensure_fonts(st);
    if !ensure_canvas(st) {
        return;
    }
    let elapsed = st.open_at.elapsed().as_secs_f32();
    let no_bounce = opt(Opt::GraphNoBounce) != 0;
    let open_t = if no_bounce { 1.0 } else { (elapsed / INTRO_SECS).min(1.0) };
    let body_a = if no_bounce { 1.0 } else { smoothstep_f(0.0, 0.36, open_t) };
    let body_scale = bloom_scale(open_t, no_bounce);
    // Controls fade in slightly after the liquid blob blooms out of the center.
    let open_a = if no_bounce { 1.0 } else { smoothstep_f(0.20, 0.86, open_t) };
    let time_s = elapsed * anim_speed();
    let dpr = st.dpr;
    let p = pal();
    let ar = color_rgb(p.accent);
    let tr = color_rgb(p.text);
    let dr = color_rgb(p.dim);
    let on_acc = color_rgb(on_accent());
    let ink_dark = (14.0, 12.0, 14.0);
    let subtle_ring = (tr.0, tr.1, tr.2);

    let (Some(canvas), Some(scratch), Some(fonts)) =
        (st.canvas.as_mut(), st.scratch.as_mut(), st.fonts.as_ref())
    else {
        return;
    };

    // Clear full premultiplied ARGB canvas to transparent.
    std::ptr::write_bytes(canvas.bits, 0, (canvas.w as usize) * (canvas.h as usize));

    // 1. Sculpted organic metaball body + dissolving 45° halftone accent rim (blooms on open).
    draw_metaball_body(canvas, &st.layout, dpr, time_s, body_a, body_scale);

    // 2. Step 2D repulsion physics & render dynamic random constellation links behind the orbs!
    let w_amp = warp_amp();
    let dt = (elapsed - st.physics.last_t).max(0.0);
    st.physics.last_t = elapsed;
    let hov_id = match st.hover {
        Some(Hit::Tile(id)) | Some(Hit::TileMore(id)) => Some(id),
        _ => None,
    };
    st.physics.step(&st.layout, dt, time_s, dpr, w_amp, hov_id);

    for (e_idx, e) in st.physics.edges.iter().enumerate() {
        if e.a >= st.layout.tile_orbs.len() || e.b >= st.layout.tile_orbs.len() || e.alpha <= 0.02 {
            continue;
        }
        let x0 = st.layout.tile_orbs[e.a].1 + st.physics.bodies[e.a].dx;
        let y0 = st.layout.tile_orbs[e.a].2 + st.physics.bodies[e.a].dy;
        let x1 = st.layout.tile_orbs[e.b].1 + st.physics.bodies[e.b].dx;
        let y1 = st.layout.tile_orbs[e.b].2 + st.physics.bodies[e.b].dy;
        let a_on = st.snap.tiles.get(e.a).is_some_and(|t| t.on);
        let b_on = st.snap.tiles.get(e.b).is_some_and(|t| t.on);
        let (col, lw, la) = match (a_on, b_on) {
            (true, true) => (ar, 1.8 * dpr, 0.42 * e.alpha * open_a),
            (true, false) | (false, true) => (ar, 1.2 * dpr, 0.24 * e.alpha * open_a),
            (false, false) => (tr, 1.0 * dpr, 0.11 * e.alpha * open_a),
        };
        draw_line_soft(canvas, (x0, y0), (x1, y1), col, lw, la);
        // Subtle tiny traveling pulse dot gliding along active-to-active links.
        if a_on && b_on && e.alpha > 0.35 {
            let u = (time_s * 0.48 + e_idx as f32 * 0.37).fract();
            let px = x0 + (x1 - x0) * u;
            let py = y0 + (y1 - y0) * u;
            draw_glow(canvas, px, py, 6.0 * dpr, ar, 0.35 * e.alpha * open_a);
            draw_disk(canvas, px, py, 2.0 * dpr, tr, 0.72 * e.alpha * open_a);
        }
    }

    // 3. Tile orbs + labels + subtle chevron sub-menu triggers (driven directly by physics positions!).
    for (idx, &(id, base_cx, base_cy, base_r, base_hit, base_more)) in st.layout.tile_orbs.iter().enumerate() {
        let Some(tile) = st.snap.tiles.get(idx) else { continue };
        let (dx, dy) = st.physics.bodies.get(idx).map_or((0.0, 0.0), |b| (b.dx, b.dy));
        let cx = base_cx + dx;
        let cy = base_cy + dy;
        let hit = RectF::new(base_hit.l + dx, base_hit.t + dy, base_hit.r + dx, base_hit.b + dy);
        let more = base_more.map(|mr| RectF::new(mr.l + dx, mr.t + dy, mr.r + dx, mr.b + dy));
        let is_hover = st.hover == Some(Hit::Tile(id));
        let is_more_hover = st.hover == Some(Hit::TileMore(id));
        let r = base_r * if is_hover { 1.07 } else { 1.0 };

        if tile.on {
            // Soft outer accent halo + crisp filled accent orb.
            draw_glow(canvas, cx, cy, r * 1.62, ar, (if is_hover { 0.34 } else { 0.24 }) * open_a);
            draw_disk(canvas, cx, cy, r, ar, (if is_hover { 1.0 } else { 0.94 }) * open_a);
            // Pulsing search ring while Wi-Fi radio is ON and connecting / not yet associated.
            if tile.wifi_signal.is_some_and(|q| q < 0) {
                let phase = (elapsed * 1.65) % 1.0;
                let pr = r + (2.0 + phase * 12.0) * dpr;
                let pa = (1.0 - phase) * 0.72 * open_a;
                draw_circle_ring(canvas, cx, cy, pr, 1.5 * dpr, p.accent, pa);
            }
            if is_hover {
                draw_circle_ring(canvas, cx, cy, r + 3.0 * dpr, 1.5 * dpr, p.accent, 0.72 * open_a);
            }
        } else {
            // Dark translucent orb with delicate rim ring.
            draw_disk(canvas, cx, cy, r, ink_dark, (if is_hover { 0.62 } else { 0.42 }) * open_a);
            if is_hover {
                draw_glow(canvas, cx, cy, r * 1.45, ar, 0.16 * open_a);
            }
            draw_circle_ring(
                canvas,
                cx,
                cy,
                r,
                (1.2 * dpr).max(1.0),
                if is_hover { p.accent } else { p.text },
                (if is_hover { 0.62 } else { 0.20 }) * open_a,
            );
        }

        // Centered icon glyph inside the orb.
        let gr = RectF::new(cx - r, cy - r, cx + r, cy + r).to_rect();
        let icon_col = if tile.on { on_acc } else { tr };
        draw_text_alpha(canvas, scratch, fonts.glyph, tile.glyph, gr, icon_col, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

        // Optional chevron sub-menu button next to Wi-Fi / Bluetooth / Hotspot orb.
        if let Some(mr) = more {
            let mcx = mr.cx();
            let mcy = mr.cy();
            draw_disk(
                canvas,
                mcx,
                mcy,
                mr.w() * 0.44,
                if is_more_hover { ar } else { ink_dark },
                (if is_more_hover { 0.45 } else { 0.36 }) * open_a,
            );
            draw_circle_ring(
                canvas,
                mcx,
                mcy,
                mr.w() * 0.44,
                1.0 * dpr,
                if is_more_hover { p.accent } else { p.text },
                (if is_more_hover { 0.72 } else { 0.18 }) * open_a,
            );
            draw_text_alpha(
                canvas,
                scratch,
                fonts.glyph_sm,
                "\u{E76C}",
                mr.to_rect(),
                if is_more_hover { tr } else { dr },
                open_a,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // Crisp label + quiet secondary state line below the orb.
        let lbl_top = cy + base_r + 6.0 * dpr;
        let lbl_rc = RectF::new(hit.l, lbl_top, hit.r, lbl_top + 15.0 * dpr).to_rect();
        draw_text_alpha(
            canvas,
            scratch,
            fonts.small,
            &tile.label,
            lbl_rc,
            if tile.on || is_hover { tr } else { (tr.0 * 0.88, tr.1 * 0.88, tr.2 * 0.88) },
            open_a,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        if !tile.sub.is_empty() {
            let sub_rc = RectF::new(hit.l, lbl_top + 14.0 * dpr, hit.r, lbl_top + 28.0 * dpr).to_rect();
            draw_text_alpha(
                canvas,
                scratch,
                fonts.tiny,
                &tile.sub,
                sub_rc,
                if tile.on { ar } else { dr },
                0.92 * open_a,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
    }

    // 4. Translucent inner capsule around Sliders + Output device.
    let sl_top = st.layout.bright_row.map_or(st.layout.vol_row.0.t, |(ico, _, _)| ico.t) - 10.0 * dpr;
    let sl_bot = st.layout.output_row.b + 8.0 * dpr;
    let sl_plate = RectF::new(
        st.layout.core.l + 14.0 * dpr,
        sl_top,
        st.layout.core.r - 14.0 * dpr,
        sl_bot,
    );
    draw_pill(canvas, sl_plate, 20.0 * dpr, ink_dark, 0.30 * open_a, subtle_ring, 0.08 * open_a, 1.0 * dpr);

    // Helper for drawing a Graph-styled glowing slider.
    let draw_slider = |canvas: &mut Canvas, track: RectF, frac: f32, hovered: bool, dragging: bool| {
        let f = frac.clamp(0.0, 1.0);
        let pad_x = 10.0 * dpr;
        let l = track.l + pad_x;
        let rr = track.r - pad_x;
        let mid_y = track.cy();
        let th = 3.2 * dpr;
        let rail = RectF::new(l, mid_y - th, rr, mid_y + th);
        draw_pill(canvas, rail, th, tr, 0.14 * open_a, tr, 0.0, 0.0);
        let kx = l + (rr - l) * f;
        let fill_rc = RectF::new(l, mid_y - th, kx.max(l + th * 2.0), mid_y + th);
        draw_pill(canvas, fill_rc, th, ar, 0.96 * open_a, ar, 0.0, 0.0);
        let kr = (if dragging { 10.5 } else if hovered { 9.8 } else { 8.6 }) * dpr;
        draw_glow(canvas, kx, mid_y, kr * 2.1, ar, (if dragging { 0.42 } else { 0.24 }) * open_a);
        draw_disk(canvas, kx, mid_y, kr, (245.0, 244.0, 246.0), open_a);
        draw_circle_ring(canvas, kx, mid_y, kr, 1.2 * dpr, p.accent, 0.52 * open_a);
    };

    if let Some((ico, track, pct_rc)) = st.layout.bright_row {
        draw_text_alpha(canvas, scratch, fonts.glyph, "\u{E706}", ico.to_rect(), dr, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        draw_slider(canvas, track, st.snap.bright as f32 / 100.0, st.hover == Some(Hit::BrightSlide), st.drag == 2);
        let s_pct = format!("{}%", st.snap.bright.clamp(0, 100));
        draw_text_alpha(canvas, scratch, fonts.small, &s_pct, pct_rc.to_rect(), tr, 0.90 * open_a, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
    }

    let (mute, vtr, vpct, mixer) = st.layout.vol_row;
    let mute_h = st.hover == Some(Hit::Mute);
    if mute_h {
        draw_disk(canvas, mute.cx(), mute.cy(), 15.0 * dpr, tr, 0.14 * open_a);
    }
    let vglyph = if st.snap.muted || st.snap.vol == 0 { "\u{E74F}" } else { "\u{E767}" };
    let vcol = if st.snap.muted { color_rgb(crate::mute_icon_color()) } else { tr };
    draw_text_alpha(canvas, scratch, fonts.glyph, vglyph, mute.to_rect(), vcol, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    let vf = if st.snap.muted { 0.0 } else { st.snap.vol.max(0) as f32 / 100.0 };
    draw_slider(canvas, vtr, vf, st.hover == Some(Hit::VolSlide), st.drag == 1);
    let vs = format!("{}%", st.snap.vol.clamp(0, 100));
    draw_text_alpha(canvas, scratch, fonts.small, &vs, vpct.to_rect(), tr, 0.90 * open_a, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);

    let mix_h = st.hover == Some(Hit::Mixer);
    if mix_h {
        draw_disk(canvas, mixer.cx(), mixer.cy(), 15.0 * dpr, tr, 0.14 * open_a);
    }
    draw_text_alpha(canvas, scratch, fonts.glyph_sm, "\u{E9E9}", mixer.to_rect(), if mix_h { tr } else { dr }, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

    // Output device row inside sliders plate
    let out_rc = st.layout.output_row;
    let out_h = st.hover == Some(Hit::Outputs);
    draw_pill(
        canvas,
        out_rc,
        out_rc.h() * 0.5,
        if out_h { ar } else { tr },
        (if out_h { 0.22 } else { 0.06 }) * open_a,
        if out_h { ar } else { tr },
        (if out_h { 0.45 } else { 0.0 }) * open_a,
        1.0 * dpr,
    );
    let o_ico = RectF::new(out_rc.l + 6.0 * dpr, out_rc.t, out_rc.l + 32.0 * dpr, out_rc.b).to_rect();
    draw_text_alpha(canvas, scratch, fonts.glyph_sm, "\u{E7F5}", o_ico, if out_h { tr } else { dr }, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    let o_txt = RectF::new(out_rc.l + 34.0 * dpr, out_rc.t, out_rc.r - 28.0 * dpr, out_rc.b).to_rect();
    draw_text_alpha(canvas, scratch, fonts.small, &st.snap.output_name, o_txt, tr, 0.94 * open_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    let o_arr = RectF::new(out_rc.r - 28.0 * dpr, out_rc.t, out_rc.r - 6.0 * dpr, out_rc.b).to_rect();
    draw_text_alpha(canvas, scratch, fonts.glyph_sm, "\u{E76C}", o_arr, if out_h { ar } else { dr }, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

    // 5. Media strip capsule
    let mc = st.layout.media_card;
    draw_pill(canvas, mc, 20.0 * dpr, ink_dark, 0.32 * open_a, subtle_ring, 0.08 * open_a, 1.0 * dpr);
    let txt_r = st.layout.media_btns[0].l - 8.0 * dpr;
    if st.snap.media_present {
        let title = if st.snap.media_title.is_empty() {
            t!("Без названия", "Untitled")
        } else {
            st.snap.media_title.as_str()
        };
        let has_artist = !st.snap.media_artist.is_empty();
        let t_rc = if has_artist {
            RectF::new(mc.l + 14.0 * dpr, mc.t + 10.0 * dpr, txt_r, mc.t + 30.0 * dpr).to_rect()
        } else {
            RectF::new(mc.l + 14.0 * dpr, mc.t, txt_r, mc.b).to_rect()
        };
        draw_text_alpha(canvas, scratch, fonts.semi, title, t_rc, tr, open_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        if has_artist {
            let a_rc = RectF::new(mc.l + 14.0 * dpr, mc.t + 30.0 * dpr, txt_r, mc.t + 49.0 * dpr).to_rect();
            draw_text_alpha(canvas, scratch, fonts.small, &st.snap.media_artist, a_rc, dr, 0.90 * open_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        }
    } else {
        let t_rc = RectF::new(mc.l + 14.0 * dpr, mc.t, txt_r, mc.b).to_rect();
        draw_text_alpha(
            canvas,
            scratch,
            fonts.small,
            t!("Ничего не воспроизводится", "Nothing playing"),
            t_rc,
            dr,
            0.84 * open_a,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }

    for (j, rc) in st.layout.media_btns.iter().enumerate() {
        let hov = st.hover == Some(Hit::Media(j as i32)) && st.snap.media_present;
        if j == 1 && st.snap.media_playing {
            draw_glow(canvas, rc.cx(), rc.cy(), rc.w() * 0.72, ar, 0.22 * open_a);
            draw_disk(canvas, rc.cx(), rc.cy(), rc.w() * 0.46, ar, (if hov { 1.0 } else { 0.88 }) * open_a);
        } else if hov {
            draw_disk(canvas, rc.cx(), rc.cy(), rc.w() * 0.46, tr, 0.16 * open_a);
        }
        let g = match j {
            0 => "\u{E892}",
            2 => "\u{E893}",
            _ if st.snap.media_playing => "\u{E769}",
            _ => "\u{E768}",
        };
        let col = if !st.snap.media_present {
            (dr.0 * 0.65, dr.1 * 0.65, dr.2 * 0.65)
        } else if j == 1 && st.snap.media_playing {
            on_acc
        } else {
            tr
        };
        draw_text_alpha(canvas, scratch, fonts.glyph_sm, g, rc.to_rect(), col, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }

    // 6. Footer: Battery capsule + Settings gear orb
    if st.snap.bat_pct >= 0 {
        let bp = st.layout.battery_pill;
        draw_pill(canvas, bp, bp.h() * 0.5, ink_dark, 0.36 * open_a, subtle_ring, 0.10 * open_a, 1.0 * dpr);
        let b_ico = RectF::new(bp.l + 10.0 * dpr, bp.t, bp.l + 36.0 * dpr, bp.b).to_rect();
        let bglyph = if st.snap.bat_ac { "\u{E83E}" } else { "\u{E83F}" };
        let bcol = color_rgb(crate::battery_icon_color(st.snap.bat_pct, st.snap.bat_ac));
        draw_text_alpha(canvas, scratch, fonts.glyph_sm, bglyph, b_ico, bcol, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        let b_txt = RectF::new(bp.l + 40.0 * dpr, bp.t, bp.r - 12.0 * dpr, bp.b).to_rect();
        draw_text_alpha(canvas, scratch, fonts.semi, &format!("{}%", st.snap.bat_pct), b_txt, tr, open_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    }

    let gear = st.layout.gear_btn;
    let gear_h = st.hover == Some(Hit::Settings);
    if gear_h {
        draw_glow(canvas, gear.cx(), gear.cy(), gear.w() * 0.72, ar, 0.25 * open_a);
    }
    draw_disk(
        canvas,
        gear.cx(),
        gear.cy(),
        gear.w() * 0.5,
        if gear_h { ar } else { ink_dark },
        (if gear_h { 0.42 } else { 0.36 }) * open_a,
    );
    draw_circle_ring(
        canvas,
        gear.cx(),
        gear.cy(),
        gear.w() * 0.5,
        1.2 * dpr,
        if gear_h { p.accent } else { p.text },
        (if gear_h { 0.72 } else { 0.14 }) * open_a,
    );
    draw_text_alpha(canvas, scratch, fonts.glyph, "\u{E713}", gear.to_rect(), tr, open_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

    // 7. Present premultiplied alpha frame via UpdateLayeredWindow.
    let sdc = GetDC(null_mut());
    let mut src_pt = POINT { x: 0, y: 0 };
    let mut dst_pt = POINT { x: st.x, y: st.y };
    let mut sz = SIZE { cx: st.w, cy: st.h };
    let bf = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(st.hwnd, sdc, &mut dst_pt, &mut sz, canvas.dc, &mut src_pt, 0, &bf, ULW_ALPHA);
    ReleaseDC(null_mut(), sdc);
}

fn slider_frac(track: RectF, x: f32, dpr: f32) -> f32 {
    let pad = 10.0 * dpr;
    let l = track.l + pad;
    let r = track.r - pad;
    ((x - l) / (r - l).max(1.0)).clamp(0.0, 1.0)
}

unsafe fn apply_drag(st: &mut State, x: f32) {
    if st.drag == 1 {
        let v = (slider_frac(st.layout.vol_row.1, x, st.dpr) * 100.0).round() as i32;
        st.snap.vol = v;
        if v > 0 {
            st.snap.muted = false;
        }
        fly::quick_set_volume(v);
    } else if st.drag == 2 && let Some((_, tr, _)) = st.layout.bright_row {
        let v = (slider_frac(tr, x, st.dpr) * 100.0).round() as i32;
        st.snap.bright = v;
        fly::quick_set_brightness(v);
    }
}

unsafe extern "system" fn wnd_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            keep_above_screenfx(hw);
            let mut need_refresh = false;
            let mut relax_timer = false;
            STATE.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.closing {
                    return;
                }
                if !st.intro_done && (opt(Opt::GraphNoBounce) != 0 || st.open_at.elapsed().as_secs_f32() >= INTRO_SECS) {
                    st.intro_done = true;
                    if st.drag == 0 {
                        relax_timer = true;
                    }
                }
                st.tick_n = st.tick_n.wrapping_add(1);
                if st.tick_n % POLL_TICKS == 0 && st.drag == 0 {
                    need_refresh = true;
                }
                render(st);
            });
            if relax_timer {
                SetTimer(hw, TIMER_ID, FRAME_MS, None);
            }
            if need_refresh {
                fly::quick_poll_state();
                STATE.with_borrow_mut(|slot| {
                    if let Some(st) = slot.as_mut() && !st.closing {
                        let was_b = st.snap.bright >= 0;
                        let was_t = st.snap.tiles.len();
                        st.snap = fly::quick_snapshot();
                        if (st.snap.bright >= 0) != was_b || st.snap.tiles.len() != was_t {
                            let ids: Vec<u8> = st.snap.tiles.iter().map(|t| t.id).collect();
                            st.layout = build_layout(&ids, st.snap.bright >= 0, st.dpr);
                        }
                    }
                });
            }
            0
        }
        REFRESH_MSG => {
            fly::quick_apply_pending();
            STATE.with_borrow_mut(|slot| {
                if let Some(st) = slot.as_mut() && !st.closing {
                    let was_b = st.snap.bright >= 0;
                    let was_t = st.snap.tiles.len();
                    st.snap = fly::quick_snapshot();
                    if (st.snap.bright >= 0) != was_b || st.snap.tiles.len() != was_t {
                        let ids: Vec<u8> = st.snap.tiles.iter().map(|t| t.id).collect();
                        st.layout = build_layout(&ids, st.snap.bright >= 0, st.dpr);
                    }
                    render(st);
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as f32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
            STATE.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.drag != 0 {
                    apply_drag(st, x);
                    render(st);
                    return;
                }
                let next = hit_test_bodies(&st.layout, &st.physics.bodies, x, y);
                if next != st.hover {
                    st.hover = next;
                    render(st);
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as f32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
            let mut action: Option<Hit> = None;
            let mut close_outside = false;
            STATE.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if let Some(hit) = hit_test_bodies(&st.layout, &st.physics.bodies, x, y) {
                    match hit {
                        Hit::VolSlide => {
                            st.drag = 1;
                            SetCapture(hw);
                            SetTimer(hw, TIMER_ID, DRAG_FRAME_MS, None);
                            apply_drag(st, x);
                            render(st);
                        }
                        Hit::BrightSlide => {
                            st.drag = 2;
                            SetCapture(hw);
                            SetTimer(hw, TIMER_ID, DRAG_FRAME_MS, None);
                            apply_drag(st, x);
                            render(st);
                        }
                        other => action = Some(other),
                    }
                } else {
                    // Close when clicking outside the metaball silhouette core.
                    let inv_falloff = 1.0 / (56.0 * st.dpr).max(8.0);
                    let phi = eval_field(x, y, &st.layout.lobes, inv_falloff);
                    if phi < 0.28 {
                        close_outside = true;
                    }
                }
            });
            if close_outside {
                close();
                return 0;
            }
            if let Some(hit) = action {
                match hit {
                    Hit::Tile(id) => {
                        fly::quick_tile_action(id);
                        fly::quick_refresh_bg(hw, REFRESH_MSG);
                        STATE.with_borrow_mut(|slot| {
                            if let Some(st) = slot.as_mut() && !st.closing {
                                if let Some(idx) = st.layout.tile_orbs.iter().position(|t| t.0 == id) {
                                    st.physics.pulse_from(&st.layout, idx, st.dpr);
                                }
                                st.snap = fly::quick_snapshot();
                                render(st);
                            }
                        });
                    }
                    Hit::TileMore(id) => fly::quick_tile_more(id),
                    Hit::Mute => {
                        fly::quick_toggle_mute();
                        STATE.with_borrow_mut(|slot| {
                            if let Some(st) = slot.as_mut() && !st.closing {
                                st.snap = fly::quick_snapshot();
                                render(st);
                            }
                        });
                    }
                    Hit::Mixer => fly::quick_open_mixer(),
                    Hit::Outputs => fly::quick_open_outputs(),
                    Hit::Media(j) => {
                        fly::quick_media(j);
                        STATE.with_borrow_mut(|slot| {
                            if let Some(st) = slot.as_mut() && !st.closing {
                                st.snap = fly::quick_snapshot();
                                render(st);
                            }
                        });
                    }
                    Hit::Settings => fly::quick_open_settings(),
                    Hit::VolSlide | Hit::BrightSlide => {}
                }
            }
            0
        }
        WM_LBUTTONUP => {
            STATE.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.drag != 0 {
                    st.drag = 0;
                    if GetCapture() == hw {
                        ReleaseCapture();
                    }
                    SetTimer(hw, TIMER_ID, FRAME_MS, None);
                    render(st);
                }
            });
            0
        }
        WM_RBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as f32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
            let hit = STATE.with_borrow(|slot| {
                slot.as_ref().and_then(|st| hit_test_bodies(&st.layout, &st.physics.bodies, x, y))
            });
            match hit {
                Some(Hit::Tile(7)) => fly::quick_night_menu(),
                Some(Hit::Tile(0)) => fly::quick_tile_more(0),
                Some(Hit::Tile(1)) => fly::quick_tile_more(1),
                _ => close(),
            }
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            close();
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) == 0 => {
            let should_close = STATE
                .try_with(|cell| {
                    cell.try_borrow().ok().is_some_and(|s| {
                        s.as_ref().is_some_and(|st| {
                            !st.closing && st.drag == 0 && st.open_at.elapsed().as_millis() >= FOCUS_GRACE_MS
                        })
                    })
                })
                .unwrap_or(false);
            if should_close {
                LAST_DEACT_MS.set(now_ms());
                close();
            }
            0
        }
        WM_KILLFOCUS => {
            let should_close = STATE
                .try_with(|cell| {
                    cell.try_borrow().ok().is_some_and(|s| {
                        s.as_ref().is_some_and(|st| {
                            !st.closing && st.drag == 0 && st.open_at.elapsed().as_millis() >= FOCUS_GRACE_MS
                        })
                    })
                })
                .unwrap_or(false);
            if should_close {
                LAST_DEACT_MS.set(now_ms());
                close();
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hw, TIMER_ID);
            if GetCapture() == hw {
                ReleaseCapture();
            }
            let _ = STATE.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(mut st) = slot.take() {
                        if let Some(mut c) = st.canvas.take() {
                            c.drop_res();
                        }
                        if let Some(mut s) = st.scratch.take() {
                            s.drop_res();
                        }
                        if let Some(mut f) = st.fonts.take() {
                            f.drop_res();
                        }
                    }
                }
            });
            InvalidateRect(crate::BAR.load(Relaxed) as HWND, null(), 0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

fn ensure_class() {
    if REG_ONCE.replace(true) {
        return;
    }
    unsafe {
        let cname = wide(CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cname.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
    }
}

unsafe fn open(anchor: Option<(i32, i32)>, detached: bool) {
    if is_open() {
        close();
    }
    ensure_class();
    let dpr = (sc(100) as f32 / 100.0).max(1.0);
    let snap = fly::quick_snapshot();
    let ids: Vec<u8> = snap.tiles.iter().map(|t| t.id).collect();
    let layout = build_layout(&ids, snap.bright >= 0, dpr);
    let w = layout.win_w.ceil() as i32;
    let h = layout.win_h.ceil() as i32;
    let pad = (PAD_L * dpr).round() as i32;

    let ml = crate::barmon::left();
    let mt = crate::barmon::top();
    let mr = ml + crate::barmon::width();
    let mb = mt + crate::barmon::height();

    // Center on the screen by default (matching Graph Search); anchor below Dynamic Island only when detached.
    let (x, y) = match anchor {
        Some((ax, ay)) => {
            let cx = (ax - pad).clamp(ml - pad + sc(4), mr - w + pad - sc(4));
            let cy = (ay - pad).clamp(mt - pad + sc(4), mb - h + pad - sc(4));
            (cx, cy)
        }
        None => {
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            let (l, t, r, b) = if GetMonitorInfoW(mon, &mut mi) != 0 {
                (mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom)
            } else {
                (ml, mt, mr, mb)
            };
            (l + ((r - l) - w) / 2, t + ((b - t) - h) / 2)
        }
    };

    let cname = wide(CLASS);
    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        cname.as_ptr(),
        wide("Graph Quick Settings").as_ptr(),
        WS_POPUP,
        x,
        y,
        w,
        h,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hw.is_null() {
        return;
    }

    let tile_count = layout.tile_orbs.len();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0xA5A5_55AA_u64, |d| d.as_nanos() as u64);
    let st = State {
        hwnd: hw,
        x,
        y,
        w,
        h,
        dpr,
        detached,
        open_at: Instant::now(),
        canvas: None,
        scratch: None,
        fonts: None,
        snap,
        layout,
        physics: Physics::new(tile_count, seed),
        hover: None,
        drag: 0,
        intro_done: opt(Opt::GraphNoBounce) != 0,
        tick_n: 0,
        closing: false,
    };
    STATE.set(Some(st));
    STATE.with_borrow_mut(|slot| {
        if let Some(st) = slot.as_mut() {
            render(st);
        }
    });
    SetWindowPos(hw, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
    SetForegroundWindow(hw);
    SetTimer(hw, TIMER_ID, if opt(Opt::GraphNoBounce) != 0 { FRAME_MS } else { DRAG_FRAME_MS }, None);
    fly::quick_refresh_bg(hw, REFRESH_MSG);
    InvalidateRect(crate::BAR.load(Relaxed) as HWND, null(), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_controls_stay_inside_canvas_without_overlap() {
        let ids: Vec<u8> = (0..9).collect();
        let l = build_layout(&ids, true, 1.25);
        let pad = PAD_L * 1.25;
        // Every interactive element must sit inside the core with generous halftone dissolve margin.
        for &(_, _, _, _, hit, _) in &l.tile_orbs {
            assert!(hit.l >= pad && hit.r <= l.win_w - pad);
            assert!(hit.t >= pad && hit.b <= l.win_h - pad);
        }
        let (_, btr, _) = l.bright_row.unwrap();
        assert!(btr.l >= pad && btr.r <= l.win_w - pad);
        assert!(l.vol_row.1.l >= pad && l.vol_row.3.r <= l.win_w - pad);
        assert!(l.output_row.t > l.vol_row.1.b);
        assert!(l.media_card.t > l.output_row.b);
        assert!(l.battery_pill.t > l.media_card.b);
        assert!(l.gear_btn.t > l.media_card.b);
        assert!(l.battery_pill.b <= l.win_h - pad);
        assert!(l.gear_btn.b <= l.win_h - pad);
        // Hit-testing centers must resolve cleanly to each control.
        assert_eq!(hit_test(&l, btr.cx(), btr.cy()), Some(Hit::BrightSlide));
        assert_eq!(hit_test(&l, l.vol_row.1.cx(), l.vol_row.1.cy()), Some(Hit::VolSlide));
        assert_eq!(hit_test(&l, l.vol_row.0.cx(), l.vol_row.0.cy()), Some(Hit::Mute));
        assert_eq!(hit_test(&l, l.vol_row.3.cx(), l.vol_row.3.cy()), Some(Hit::Mixer));
        assert_eq!(hit_test(&l, l.output_row.cx(), l.output_row.cy()), Some(Hit::Outputs));
        assert_eq!(hit_test(&l, l.gear_btn.cx(), l.gear_btn.cy()), Some(Hit::Settings));
    }

    #[test]
    fn metaball_field_is_solid_at_core_and_zero_at_border() {
        let ids: Vec<u8> = (0..9).collect();
        let l = build_layout(&ids, true, 1.0);
        let inv_falloff = 1.0 / 56.0;
        let center_phi = eval_field(l.core.cx(), l.core.cy(), &l.lobes, inv_falloff);
        assert!(center_phi >= 0.9, "core should be solidly filled, got {center_phi}");
        // All four outer corners of the canvas must be zero so dissolving dots never clip.
        for (px, py) in [(0.0, 0.0), (l.win_w, 0.0), (0.0, l.win_h), (l.win_w, l.win_h)] {
            let p = eval_field(px, py, &l.lobes, inv_falloff);
            assert!(p < 0.01, "corner ({px}, {py}) should be transparent, got {p}");
        }
    }

    #[test]
    fn bloom_animation_expands_smoothly_to_one() {
        let s0 = bloom_scale(0.0, false);
        let s_mid = bloom_scale(0.65, false);
        let s_end = bloom_scale(1.0, false);
        assert!(s0 < 0.6 && s0 > 0.4, "should start compact, got {s0}");
        assert!(s_mid > 0.95 && s_mid < 1.12, "gentle overshoot near mid-end, got {s_mid}");
        assert!((s_end - 1.0).abs() < 1e-5, "must settle at exactly 1.0, got {s_end}");
        assert!((bloom_scale(0.1, true) - 1.0).abs() < 1e-5, "no_bounce skips bloom");
    }

    #[test]
    fn physics_repulsion_pushes_close_orbs_apart_and_stays_in_bounds() {
        let ids: Vec<u8> = (0..9).collect();
        let l = build_layout(&ids, true, 1.0);
        let mut ph = Physics::new(9, 12345);
        // Push orbs 0 and 1 nearly right on top of each other toward the middle.
        let mid_x = (l.tile_orbs[0].1 + l.tile_orbs[1].1) * 0.5;
        ph.bodies[0].dx = mid_x - 4.0 - l.tile_orbs[0].1;
        ph.bodies[1].dx = mid_x + 4.0 - l.tile_orbs[1].1;
        ph.bodies[0].dy = 0.0;
        ph.bodies[1].dy = 0.0;
        ph.bodies[0].vx = 0.0;
        ph.bodies[1].vx = 0.0;
        let sep0 = (l.tile_orbs[1].1 + ph.bodies[1].dx) - (l.tile_orbs[0].1 + ph.bodies[0].dx);
        for step in 0..35 {
            ph.step(&l, 0.033, step as f32 * 0.033, 1.0, 1.0, None);
        }
        let sep1 = ((l.tile_orbs[1].1 + ph.bodies[1].dx) - (l.tile_orbs[0].1 + ph.bodies[0].dx))
            .hypot((l.tile_orbs[1].2 + ph.bodies[1].dy) - (l.tile_orbs[0].2 + ph.bodies[0].dy));
        assert!(sep1 > sep0 + 6.0, "repulsion should push close orbs apart: {sep0} -> {sep1}");
        for b in &ph.bodies {
            assert!(b.dx.is_finite() && b.dy.is_finite() && b.dx.abs() <= 20.0 && b.dy.abs() <= 14.0);
        }
    }

    #[test]
    fn random_edges_stay_valid_and_distinct() {
        let ph = Physics::new(9, 987654321);
        assert!(ph.edges.len() >= 3 && ph.edges.len() <= 10);
        for (i, e) in ph.edges.iter().enumerate() {
            assert!(e.a < 9 && e.b < 9 && e.a != e.b);
            for f in &ph.edges[i + 1..] {
                assert!(!(e.a == f.a && e.b == f.b), "duplicate edge found");
            }
        }
    }
}
