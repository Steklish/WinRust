//! Pure-Rust procedural texture generator:
//! 1) Tileable 512x512 RGBA noise/grunge atlas (R: FBM, G: cellular ridge, B: paper fiber, A: fine grain).
//! 2) Crisp 512x128 (16x4 cells @ 32x32) procedural glyph atlas:
//!    Row 0: Blocks / density ramp
//!    Row 1: Marathon / technical marks
//!    Row 2: Katakana-inspired angular manga symbols
//!    Row 3: Dense ASCII monospace ramp
use crate::img::Image;

#[inline]
fn hash2(x: i32, y: i32, period: i32, seed: u32) -> f32 {
    let px = x.rem_euclid(period) as u32;
    let py = y.rem_euclid(period) as u32;
    let mut h = px.wrapping_mul(374_761_393) ^ py.wrapping_mul(668_265_263) ^ seed.wrapping_mul(1_442_695_041);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65535.0
}

fn value_noise(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2(xi, yi, period, seed);
    let b = hash2(xi + 1, yi, period, seed);
    let c = hash2(xi, yi + 1, period, seed);
    let d = hash2(xi + 1, yi + 1, period, seed);
    (a + (b - a) * sx) + ((c + (d - c) * sx) - (a + (b - a) * sx)) * sy
}

fn fbm_tile(u: f32, v: f32, base_p: i32, oct: usize, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0f32, 0.5f32, 0.0f32, base_p);
    for o in 0..oct {
        sum += amp * value_noise(u * p as f32, v * p as f32, p, seed.wrapping_add(o as u32 * 31));
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm.max(0.001)
}

fn worley_tile(u: f32, v: f32, cells: i32, seed: u32) -> f32 {
    let (gx, gy) = (u * cells as f32, v * cells as f32);
    let (xi, yi) = (gx.floor() as i32, gy.floor() as i32);
    let mut best = 9.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cx = xi + dx;
            let cy = yi + dy;
            let ox = hash2(cx, cy, cells, seed);
            let oy = hash2(cx, cy, cells, seed.wrapping_add(97));
            let ddx = (cx as f32 + ox) - gx;
            let ddy = (cy as f32 + oy) - gy;
            let d = (ddx * ddx + ddy * ddy).sqrt();
            if d < best {
                best = d;
            }
        }
    }
    best.clamp(0.0, 1.0)
}

/// Builds a tileable 512x512 multi-channel procedural noise & paper grunge atlas.
pub fn build_noise_atlas() -> Image {
    let sz = 512u32;
    let mut im = Image::new(sz, sz);
    for y in 0..sz {
        let v = y as f32 / sz as f32;
        for x in 0..sz {
            let u = x as f32 / sz as f32;
            let fbm = fbm_tile(u, v, 6, 5, 11);
            let ridge = 1.0 - (worley_tile(u, v, 10, 53) * 1.15).clamp(0.0, 1.0);
            // Pure white-noise-composed grunge (fine 1px white noise + 2px grit + sparse dust specks — zero blurry blobs or stripes!)
            let wn1 = hash2(x as i32, y as i32, sz as i32, 211);
            let wn2 = hash2((x / 2) as i32, (y / 2) as i32, (sz / 2) as i32, 307);
            let speck_h = hash2(x as i32, y as i32, sz as i32, 619);
            let speck = if speck_h > 0.988 {
                0.42 // bright micro-dust fleck
            } else if speck_h < 0.014 {
                -0.44 // dark grit fleck
            } else {
                0.0
            };
            let grunge = (0.5 + (wn1 - 0.5) * 0.62 + (wn2 - 0.5) * 0.34 + speck).clamp(0.0, 1.0);
            let grain = hash2(x as i32, y as i32, sz as i32, 991);
            let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u8;
            im.set(x, y, [q(fbm), q(ridge), q(grunge), q(grain)]);
        }
    }
    im
}

struct Cell<'a> {
    im: &'a mut Image,
    ox: u32,
    oy: u32,
    s: f32,
}

impl<'a> Cell<'a> {
    fn put(&mut self, x: f32, y: f32, a: f32) {
        let (xi, yi) = (x.floor() as i32, y.floor() as i32);
        let sz = self.s as i32;
        if xi < 0 || yi < 0 || xi >= sz || yi >= sz {
            return;
        }
        let p = self.im.get(self.ox + xi as u32, self.oy + yi as u32);
        let v = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        let m = p[0].max(v);
        self.im.set(self.ox + xi as u32, self.oy + yi as u32, [m, m, m, 255]);
    }

    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, v: f32) {
        let s = self.s;
        for y in 0..s as i32 {
            let fy = (y as f32 + 0.5) / s;
            if fy >= y0 && fy <= y1 {
                for x in 0..s as i32 {
                    let fx = (x as f32 + 0.5) / s;
                    if fx >= x0 && fx <= x1 {
                        self.put(x as f32, y as f32, v);
                    }
                }
            }
        }
    }

    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32) {
        let s = self.s;
        let (ax, ay, bx, by) = (x0 * s, y0 * s, x1 * s, y1 * s);
        let (vx, vy) = (bx - ax, by - ay);
        let len2 = (vx * vx + vy * vy).max(0.001);
        let hw = w * s * 0.5;
        for y in 0..s as i32 {
            let py = y as f32 + 0.5;
            for x in 0..s as i32 {
                let px = x as f32 + 0.5;
                let t = (((px - ax) * vx + (py - ay) * vy) / len2).clamp(0.0, 1.0);
                let (cx, cy) = (ax + t * vx, ay + t * vy);
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let a = ((hw + 0.65 - d) / 1.3).clamp(0.0, 1.0);
                if a > 0.01 {
                    self.put(x as f32, y as f32, a);
                }
            }
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, stroke: f32) {
        let s = self.s;
        let (ccx, ccy, cr, hw) = (cx * s, cy * s, r * s, stroke * s * 0.5);
        for y in 0..s as i32 {
            let py = y as f32 + 0.5;
            for x in 0..s as i32 {
                let px = x as f32 + 0.5;
                let d = ((px - ccx).powi(2) + (py - ccy).powi(2)).sqrt();
                let a = if stroke <= 0.0 {
                    ((cr + 0.65 - d) / 1.3).clamp(0.0, 1.0)
                } else {
                    ((hw + 0.65 - (d - cr).abs()) / 1.3).clamp(0.0, 1.0)
                };
                if a > 0.01 {
                    self.put(x as f32, y as f32, a);
                }
            }
        }
    }

    fn dither(&mut self, density: f32) {
        let s = self.s as i32;
        for y in 2..(s - 2) {
            for x in 2..(s - 2) {
                let pat = ((x & 3) * 4 + (y & 3)) as f32 / 16.0;
                // Ordered Bayer-like distribution
                let bx = [0u8, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
                let thresh = bx[((y & 3) * 4 + (x & 3)) as usize] as f32 / 16.0;
                if density > thresh || (density > 0.96 && pat >= 0.0) {
                    self.put(x as f32, y as f32, 1.0);
                }
            }
        }
    }
}

/// Builds a crisp 512x128 procedural glyph atlas (16 columns x 4 rows, 32x32 px per cell).
pub fn build_glyph_atlas() -> Image {
    let cs = 32u32;
    let mut im = Image::new(cs * 16, cs * 4);

    // Row 0: Block & density ramp (0..15)
    for col in 0..16u32 {
        let mut c = Cell { im: &mut im, ox: col * cs, oy: 0, s: cs as f32 };
        match col {
            0 => {}
            1 => c.circle(0.5, 0.5, 0.07, 0.0),
            2 => c.circle(0.5, 0.5, 0.12, 0.0),
            3 => c.dither(0.14),
            4 => c.dither(0.24),
            5 => c.dither(0.36),
            6 => c.dither(0.50),
            7 => c.rect(0.14, 0.62, 0.86, 0.88, 1.0),
            8 => c.rect(0.14, 0.44, 0.86, 0.88, 1.0),
            9 => c.dither(0.66),
            10 => {
                c.rect(0.12, 0.12, 0.48, 0.48, 1.0);
                c.rect(0.52, 0.52, 0.88, 0.88, 1.0);
            }
            11 => c.rect(0.14, 0.14, 0.52, 0.86, 1.0),
            12 => c.dither(0.82),
            13 => c.rect(0.14, 0.14, 0.86, 0.86, 0.90),
            14 => c.rect(0.10, 0.10, 0.90, 0.90, 1.0),
            _ => c.rect(0.05, 0.05, 0.95, 0.95, 1.0),
        }
    }

    // Row 1: Marathon / industrial technical marks
    for col in 0..16u32 {
        let mut c = Cell { im: &mut im, ox: col * cs, oy: cs, s: cs as f32 };
        match col {
            0 => {}
            1 => c.circle(0.5, 0.5, 0.06, 0.0),
            2 => {
                c.line(0.25, 0.5, 0.75, 0.5, 0.09);
            }
            3 => {
                c.line(0.5, 0.22, 0.5, 0.78, 0.09);
            }
            4 => {
                c.line(0.22, 0.5, 0.78, 0.5, 0.09);
                c.line(0.5, 0.22, 0.5, 0.78, 0.09);
            }
            5 => {
                c.line(0.24, 0.24, 0.76, 0.76, 0.09);
                c.line(0.76, 0.24, 0.24, 0.76, 0.09);
            }
            6 => {
                c.line(0.22, 0.22, 0.78, 0.22, 0.09);
                c.line(0.22, 0.22, 0.22, 0.78, 0.09);
            }
            7 => {
                c.line(0.78, 0.78, 0.22, 0.78, 0.09);
                c.line(0.78, 0.78, 0.78, 0.22, 0.09);
            }
            8 => {
                c.line(0.22, 0.78, 0.78, 0.22, 0.09);
            }
            9 => {
                c.line(0.20, 0.34, 0.80, 0.34, 0.08);
                c.line(0.20, 0.50, 0.80, 0.50, 0.08);
                c.line(0.20, 0.66, 0.80, 0.66, 0.08);
            }
            10 => c.circle(0.5, 0.5, 0.30, 0.09),
            11 => {
                c.circle(0.5, 0.5, 0.34, 0.08);
                c.circle(0.5, 0.5, 0.12, 0.0);
            }
            12 => {
                c.line(0.5, 0.16, 0.84, 0.5, 0.09);
                c.line(0.84, 0.5, 0.5, 0.84, 0.09);
                c.line(0.5, 0.84, 0.16, 0.5, 0.09);
                c.line(0.16, 0.5, 0.5, 0.16, 0.09);
            }
            13 => {
                c.line(0.14, 0.5, 0.86, 0.5, 0.08);
                c.line(0.5, 0.14, 0.5, 0.86, 0.08);
                c.circle(0.5, 0.5, 0.22, 0.07);
            }
            14 => {
                c.rect(0.16, 0.16, 0.84, 0.84, 1.0);
                c.rect(0.32, 0.32, 0.68, 0.68, 0.0);
                // carve inner window
                let ox = c.ox;
                let oy = c.oy;
                for y in 11..21u32 {
                    for x in 11..21u32 {
                        c.im.set(ox + x, oy + y, [0, 0, 0, 255]);
                    }
                }
            }
            _ => c.rect(0.16, 0.16, 0.84, 0.84, 1.0),
        }
    }

    // Row 2: Katakana / brutalist angular manga glyph marks
    for col in 0..16u32 {
        let mut c = Cell { im: &mut im, ox: col * cs, oy: cs * 2, s: cs as f32 };
        let t = 0.11;
        match col {
            0 => {}
            1 => c.line(0.5, 0.42, 0.5, 0.58, 0.12),
            2 => { // ニ
                c.line(0.24, 0.32, 0.76, 0.32, t);
                c.line(0.18, 0.68, 0.82, 0.68, t);
            }
            3 => { // ハ
                c.line(0.38, 0.24, 0.20, 0.78, t);
                c.line(0.62, 0.24, 0.80, 0.78, t);
            }
            4 => { // コ
                c.line(0.22, 0.24, 0.78, 0.24, t);
                c.line(0.78, 0.24, 0.78, 0.78, t);
                c.line(0.22, 0.78, 0.78, 0.78, t);
            }
            5 => { // ト
                c.line(0.38, 0.16, 0.38, 0.84, t);
                c.line(0.38, 0.46, 0.76, 0.62, t);
            }
            6 => { // リ
                c.line(0.30, 0.20, 0.30, 0.58, t);
                c.line(0.70, 0.18, 0.70, 0.56, t);
                c.line(0.70, 0.56, 0.46, 0.84, t);
            }
            7 => { // ロ
                c.line(0.22, 0.22, 0.78, 0.22, t);
                c.line(0.78, 0.22, 0.78, 0.78, t);
                c.line(0.78, 0.78, 0.22, 0.78, t);
                c.line(0.22, 0.78, 0.22, 0.22, t);
            }
            8 => { // ン
                c.line(0.22, 0.24, 0.40, 0.40, t);
                c.line(0.22, 0.78, 0.80, 0.34, t);
            }
            9 => { // ソ
                c.line(0.24, 0.22, 0.36, 0.44, t);
                c.line(0.78, 0.20, 0.38, 0.82, t);
            }
            10 => { // ゴ (inspired bold mark!)
                c.line(0.20, 0.26, 0.72, 0.26, 0.12);
                c.line(0.72, 0.26, 0.72, 0.76, 0.12);
                c.line(0.20, 0.76, 0.72, 0.76, 0.12);
                c.line(0.84, 0.14, 0.90, 0.26, 0.08);
            }
            11 => { // ド (bold!)
                c.line(0.32, 0.16, 0.32, 0.84, 0.13);
                c.line(0.32, 0.46, 0.74, 0.62, 0.13);
                c.line(0.72, 0.16, 0.80, 0.28, 0.08);
                c.line(0.84, 0.24, 0.92, 0.36, 0.08);
            }
            12 => { // キ
                c.line(0.20, 0.34, 0.80, 0.28, t);
                c.line(0.16, 0.60, 0.84, 0.54, t);
                c.line(0.46, 0.14, 0.56, 0.86, t);
            }
            13 => { // メ
                c.line(0.74, 0.18, 0.22, 0.82, 0.12);
                c.line(0.28, 0.34, 0.74, 0.72, 0.12);
            }
            14 => { // ワ
                c.line(0.22, 0.22, 0.22, 0.52, 0.12);
                c.line(0.22, 0.22, 0.78, 0.22, 0.12);
                c.line(0.78, 0.22, 0.78, 0.54, 0.12);
                c.line(0.78, 0.54, 0.42, 0.84, 0.12);
            }
            _ => { // Bold seal block
                c.rect(0.14, 0.14, 0.86, 0.86, 1.0);
                let (ox, oy) = (c.ox, c.oy);
                for y in 9..23u32 {
                    for x in 14..18u32 {
                        c.im.set(ox + x, oy + y, [0, 0, 0, 255]);
                    }
                }
                for y in 14..18u32 {
                    for x in 9..23u32 {
                        c.im.set(ox + x, oy + y, [0, 0, 0, 255]);
                    }
                }
            }
        }
    }

    // Row 3: Dense ASCII density ramp (space . : - = + * / x % H # @ ▓ █)
    for col in 0..16u32 {
        let mut c = Cell { im: &mut im, ox: col * cs, oy: cs * 3, s: cs as f32 };
        match col {
            0 => {}
            1 => c.circle(0.5, 0.72, 0.07, 0.0),
            2 => {
                c.circle(0.5, 0.32, 0.07, 0.0);
                c.circle(0.5, 0.70, 0.07, 0.0);
            }
            3 => c.line(0.24, 0.50, 0.76, 0.50, 0.10),
            4 => {
                c.line(0.22, 0.38, 0.78, 0.38, 0.09);
                c.line(0.22, 0.62, 0.78, 0.62, 0.09);
            }
            5 => {
                c.line(0.20, 0.50, 0.80, 0.50, 0.10);
                c.line(0.50, 0.20, 0.50, 0.80, 0.10);
            }
            6 => {
                c.line(0.22, 0.50, 0.78, 0.50, 0.08);
                c.line(0.50, 0.22, 0.50, 0.78, 0.08);
                c.line(0.28, 0.28, 0.72, 0.72, 0.07);
                c.line(0.72, 0.28, 0.28, 0.72, 0.07);
            }
            7 => c.line(0.22, 0.80, 0.78, 0.20, 0.11),
            8 => {
                c.line(0.22, 0.22, 0.78, 0.78, 0.11);
                c.line(0.78, 0.22, 0.22, 0.78, 0.11);
            }
            9 => {
                c.line(0.22, 0.78, 0.78, 0.22, 0.10);
                c.circle(0.28, 0.28, 0.10, 0.07);
                c.circle(0.72, 0.72, 0.10, 0.07);
            }
            10 => {
                c.line(0.24, 0.18, 0.24, 0.82, 0.11);
                c.line(0.76, 0.18, 0.76, 0.82, 0.11);
                c.line(0.24, 0.50, 0.76, 0.50, 0.11);
            }
            11 => { // #
                c.line(0.36, 0.16, 0.30, 0.84, 0.10);
                c.line(0.70, 0.16, 0.64, 0.84, 0.10);
                c.line(0.16, 0.36, 0.84, 0.36, 0.10);
                c.line(0.16, 0.64, 0.84, 0.64, 0.10);
            }
            12 => { // @-like bold concentric
                c.circle(0.5, 0.5, 0.35, 0.10);
                c.circle(0.5, 0.5, 0.15, 0.09);
            }
            13 => c.dither(0.68),
            14 => c.dither(0.86),
            _ => c.rect(0.08, 0.08, 0.92, 0.92, 1.0),
        }
    }

    im
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_atlases_have_expected_dims_and_signal() {
        let n = build_noise_atlas();
        assert_eq!((n.w, n.h), (512, 512));
        let (mut mn, mut mx) = (255u8, 0u8);
        for px in n.data.chunks_exact(4) {
            mn = mn.min(px[0]);
            mx = mx.max(px[0]);
        }
        assert!(mx - mn > 120, "FBM channel should span wide range");

        let g = build_glyph_atlas();
        assert_eq!((g.w, g.h), (512, 128));
        // Solid full block in bottom-right cell should have lit center pixel
        assert!(g.get(15 * 32 + 16, 3 * 32 + 16)[0] > 200);
    }
}
