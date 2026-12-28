// cyber-bg v2: Procedural Primitive Composition Shader
// Composes strict brutalist/editorial geometry eroded by chunk noise, big-scale noise blobs & simulations,
// manga screentones, crisp bitmap ASCII/katakana glyphs, grunge textures, camera optics & real-world coupling.

struct Uniforms {
    // 0: time (s), aspect, res_x, res_y
    time_res: vec4<f32>,
    // 1: cur_x (-1..1), cur_y (-1..1), parallax, cursor_force
    mouse: vec4<f32>,
    // 2: cpu (0..1), ram (0..1), battery (0..1), solar_phase (0..1)
    world: vec4<f32>,
    // 3: seed, frame_layout, frame_scale, frame_thick
    g0: vec4<f32>,
    // 4: frame_chamfer, offset_x, offset_y, frame_erosion
    g1: vec4<f32>,
    // 5: chunk_size (px), grid_density, ticks_amount, clip_mode
    g2: vec4<f32>,
    // 6: sim_mode, blob_scale, blob_threshold, blob_softness
    s0: vec4<f32>,
    // 7: blob_warp, blob_octaves, sim_speed, breath_amp
    s1: vec4<f32>,
    // 8: contour_density, sort_bleed, tone_style, tone_scale
    t0: vec4<f32>,
    // 9: tone_strength, ink_edge, ascii_mode, ascii_cell (px)
    t1: vec4<f32>,
    // 10: ascii_opacity, glyph_set, grunge_amount, grunge_scale
    t2: vec4<f32>,
    // 11: bg_rgb
    col_bg: vec4<f32>,
    // 12: fg_rgb (blob/ink)
    col_fg: vec4<f32>,
    // 13: accent_rgb
    col_ac: vec4<f32>,
    // 14: secondary_rgb
    col_sc: vec4<f32>,
    // 15: hue_shift (rad), saturation, contrast, exposure
    grade: vec4<f32>,
    // 16: invert, barrel_distort, chroma_ab, vignette
    opt0: vec4<f32>,
    // 17: scanlines, grain, glitch_freq, glitch_amount
    opt1: vec4<f32>,
    // 18: glitch_block (px), bloom, idle_drift, show_hud
    opt2: vec4<f32>,
    // 19: world_coupling, cpu_bind, ram_bind, solar_bind
    wb0: vec4<f32>,
    // 20: battery_bind, preset_id, on_ac, sim_phase (monotonic integrated phase — zero jumps/resets!)
    wb1: vec4<f32>,
    // 21: edge_softness (0..1), corner_style (0..5), show_ticks, show_border
    ex0: vec4<f32>,
    // 22: show_frame_fill, show_accent_mark, dyn_shape_type (0..5), dyn_shape_count (1..10)
    ex1: vec4<f32>,
    // 23: dyn_shape_size, dyn_shape_speed, dyn_shape_mode (0..3), dyn_shape_rot
    ex2: vec4<f32>,
    // 24: dyn_shape_thick, dyn_shape_opacity, wave_refract, frame_fill_alpha
    ex3: vec4<f32>,
    // 25: frame_border_rgb
    col_frm: vec4<f32>,
    // 26: frame_fill_rgb
    col_fil: vec4<f32>,
    // 27: marks_rgb
    col_mrk: vec4<f32>,
    // 28: media_slot, media_opacity, media_blend (0 Under, 1 Framed, 2 Multiply, 3 Screen), media_parallax
    med0: vec4<f32>,
    // 29: swap_fx progress (0..1, <0 off), dir (+1/-1), opacity (0..1), height_scale
    chev0: vec4<f32>,
    // 30: swap_fx trails (0..4), style (0 Solid, 1 Tone, 2 Line, 3 Glow), color_mode (0..3), thickness
    chev1: vec4<f32>,
    // 31: mask_enabled, mask_invert, mask_mode (0 Mul, 1 Replace, 2 Cutout), swap_fx anim_kind (0..4)
    mask0: vec4<f32>,
    // 32: swap_fx disp_strength (0.1..2.0), edge_bias (0..1), reserved...
    chev2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp_lin: sampler;
@group(0) @binding(2) var samp_rep: sampler;
@group(0) @binding(3) var tex_noise: texture_2d<f32>;
@group(0) @binding(4) var tex_glyph: texture_2d<f32>;
@group(0) @binding(5) var tex_sim: texture_2d<f32>;
@group(0) @binding(6) var tex_media: texture_2d<f32>;
@group(0) @binding(7) var tex_mask: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let p = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(p[idx], 0.0, 1.0);
    out.uv = vec2<f32>((p[idx].x + 1.0) * 0.5, (1.0 - p[idx].y) * 0.5);
    return out;
}

const PI: f32 = 3.14159265;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

fn h11(n: f32) -> f32 {
    return fract(sin(n * 127.1 + 311.7) * 43758.5453123);
}

fn h21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453123);
}

fn rot2(a: f32) -> mat2x2<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat2x2<f32>(c, -s, s, c);
}

fn barrel(uv: vec2<f32>, k: f32) -> vec2<f32> {
    let p = uv - 0.5;
    let r2 = dot(p, p);
    return p * (1.0 + k * r2) + 0.5;
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_chamfer_box(p: vec2<f32>, b: vec2<f32>, c: f32) -> f32 {
    let q = abs(p) - b;
    let d_rect = max(q.x, q.y);
    let d_diag = (q.x + q.y + c) * 0.70710678;
    return max(d_rect, d_diag);
}

fn sd_ring(p: vec2<f32>, r: f32, w: f32) -> f32 {
    return abs(length(p) - r) - w;
}

fn sd_seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.00001), 0.0, 1.0);
    return length(pa - ba * h);
}

fn nsample(p: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(tex_noise, samp_rep, p, 0.0);
}

fn hue_rotate(c: vec3<f32>, a: f32) -> vec3<f32> {
    let k = vec3<f32>(0.57735);
    let ca = cos(a);
    return c * ca + cross(k, c) * sin(a) + k * dot(k, c) * (1.0 - ca);
}

// ---------- Strict primitive frame geometry engine ----------
struct FrameInfo {
    fill_sdf: f32,   // < 0 inside active framed window(s)
    border_mask: f32,// 0..1 crisp geometric outline
    detail_mask: f32,// 0..1 ticks, crosshairs, secondary marks
    accent_mark: f32,// 0..1 small brutalist registration block / hanko seal
    cut_zone: f32,   // 0..1 chunk-eroded cutout zone (for glitches/ASCII)
};

fn eval_frame(p_in: vec2<f32>, seed_v: f32, t: f32) -> FrameInfo {
    let aspect = u.time_res.y;
    let lay = u.g0.y;
    let fscale = u.g0.z;
    let fthick = mix(0.0018, 0.011, u.g0.w);
    let fcham = u.g1.x;
    let off = vec2<f32>(u.g1.y, u.g1.z) * 0.45;
    let erosion = u.g1.w;
    let chunk_px = max(u.g2.x, 6.0);
    let ticks = u.g2.z;
    let p = p_in - off;

    var info: FrameInfo;
    info.fill_sdf = 1.0;
    info.border_mask = 0.0;
    info.detail_mask = 0.0;
    info.accent_mark = 0.0;
    info.cut_zone = 0.0;

    // UNIFIED edge softness shared across ALL frame borders, corner marks, ruler ticks & dynamic objects!
    let es = clamp(u.ex0.x, 0.0, 1.0);
    let aa = mix(1.4 / u.time_res.w, 0.016, es * es);
    let half_h = 0.44 * fscale;
    let half_w = half_h * aspect * 0.72;

    if lay < 0.5 {
        // 0: MONOLITH — Marathon brutalist tall monolith + offset slim architectural strips
        let mw = 0.27 * aspect * fscale;
        let mh = half_h;
        let ch = min(mw, mh) * 0.22 * fcham;
        let d_main = sd_chamfer_box(p, vec2<f32>(mw, mh), ch);
        let d_left = sd_chamfer_box(p - vec2<f32>(-mw - 0.072, mh * 0.18), vec2<f32>(0.036, mh * 0.62), ch * 0.3);
        let d_right = sd_chamfer_box(p - vec2<f32>(mw + 0.072, -mh * 0.26), vec2<f32>(0.028, mh * 0.44), ch * 0.3);
        let d_bar = sd_round_box(p - vec2<f32>(mw * 0.52, mh + 0.038), vec2<f32>(mw * 0.32, 0.0055), 0.0);

        info.fill_sdf = min(d_main, min(d_left, d_right));
        info.border_mask = max(
            1.0 - smoothstep(0.0, aa, abs(d_main) - fthick * 0.65),
            max(
                1.0 - smoothstep(0.0, aa, abs(d_left) - fthick * 0.45),
                1.0 - smoothstep(0.0, aa, abs(d_right) - fthick * 0.45),
            ),
        );
        info.accent_mark = 1.0 - smoothstep(0.0, aa, d_bar);
        let split_y = -0.18 * mh + sin(seed_v * 3.1) * 0.06 * mh;
        let inner_line = abs(p.y - split_y);
        if d_main < 0.0 {
            info.detail_mask = max(info.detail_mask, (1.0 - smoothstep(0.0, aa, inner_line - fthick * 0.22)) * 0.65);
        }
    } else if lay < 1.5 {
        // 1: SPLIT PANELS — Editorial manga 2-panel asymmetric spread with crisp clean white gutter
        let left_w = 0.26 * aspect * fscale;
        let right_w = 0.22 * aspect * fscale;
        let ph = 0.41 * fscale;
        let gutter = 0.044;
        let total_w = left_w * 2.0 + gutter + right_w * 2.0;
        let p1_x = -total_w * 0.5 + left_w;
        let p2_x = p1_x + left_w + gutter + right_w;
        let d_p1 = sd_chamfer_box(p - vec2<f32>(p1_x, 0.025), vec2<f32>(left_w, ph), min(left_w, ph) * 0.14 * fcham);
        let d_p2 = sd_chamfer_box(p - vec2<f32>(p2_x, -0.055), vec2<f32>(right_w, ph * 0.76), min(right_w, ph) * 0.14 * fcham);
        // Slim caption strip cleanly below Panel 2
        let strip_h = 0.050;
        let strip_y = -0.055 + ph * 0.76 + 0.032 + strip_h;
        let d_p3 = sd_chamfer_box(p - vec2<f32>(p2_x, strip_y), vec2<f32>(right_w, strip_h), 0.0);
        info.fill_sdf = min(d_p1, min(d_p2, d_p3));
        let b1 = 1.0 - smoothstep(0.0, aa, abs(d_p1) - fthick * 0.90);
        let b2 = 1.0 - smoothstep(0.0, aa, abs(d_p2) - fthick * 0.90);
        let b3 = 1.0 - smoothstep(0.0, aa, abs(d_p3) - fthick * 0.65);
        info.border_mask = max(b1, max(b2, b3));
        // Signature vermilion hanko seal cleanly beside the bottom caption strip
        let seal_pos = vec2<f32>(p2_x + right_w + 0.048, strip_y - 0.015);
        let d_seal = sd_round_box(p - seal_pos, vec2<f32>(0.020, 0.036), 0.002);
        let d_seal_in = sd_round_box(p - seal_pos, vec2<f32>(0.014, 0.030), 0.001);
        info.accent_mark = (1.0 - smoothstep(0.0, aa, d_seal)) * (0.28 + 0.72 * (1.0 - smoothstep(0.0, aa, abs(d_seal_in) - 0.0022)));
    } else if lay < 2.5 {
        // 2: APERTURE — Chamfered optical instrument ring + crisp aligned sight bars
        let rad = 0.39 * fscale;
        let d_circ = length(p) - rad;
        let d_oct = sd_chamfer_box(p, vec2<f32>(rad * 1.04, rad * 1.04), rad * (0.18 + 0.42 * fcham));
        info.fill_sdf = max(d_circ, d_oct);
        let r_out = 1.0 - smoothstep(0.0, aa, abs(info.fill_sdf) - fthick * 0.72);
        let r_mid = 1.0 - smoothstep(0.0, aa, abs(sd_ring(p, rad * 1.11, fthick * 0.25)));
        let r_seg = (1.0 - smoothstep(0.0, aa, abs(sd_ring(p, rad * 1.19, fthick * 0.42))))
            * step(0.18, sin(atan2(p.y, p.x) * 6.0 + t * 0.14 + seed_v));
        info.border_mask = max(r_out, max(r_mid * 0.55, r_seg * 0.78));
        // Aligned horizontal & vertical sight bars
        let d_fl = sd_round_box(vec2<f32>(abs(p.x) - rad * 1.46, p.y), vec2<f32>(0.088, 0.004), 0.0);
        let d_fh = sd_round_box(vec2<f32>(p.x, abs(p.y) - rad * 1.08), vec2<f32>(0.11, 0.0025), 0.0);
        info.detail_mask = max(1.0 - smoothstep(0.0, aa, d_fl), 1.0 - smoothstep(0.0, aa, d_fh));
        // Small precision index notch on the outer ring
        let d_idx = sd_round_box(p - vec2<f32>(rad * 1.19, 0.0), vec2<f32>(0.014, 0.006), 0.0);
        info.accent_mark = 1.0 - smoothstep(0.0, aa, d_idx);
    } else if lay < 3.5 {
        // 3: GRID BLOCKS — Modular Swiss 3x2 panel system
        let cell = vec2<f32>(0.24 * aspect * fscale, 0.38 * fscale);
        let gap = 0.026;
        var d_min = 9.0;
        var b_max = 0.0;
        for (var j = 0; j < 2; j = j + 1) {
            for (var i = 0; i < 3; i = i + 1) {
                let fi = f32(i) - 1.0;
                let fj = f32(j) - 0.5;
                let keep = h11(seed_v * 13.0 + f32(j * 3 + i) * 7.1);
                if keep > 0.22 {
                    let cpos = vec2<f32>(fi * (cell.x * 2.0 + gap), fj * (cell.y * 2.0 + gap));
                    let d = sd_chamfer_box(p - cpos, cell * 0.94, min(cell.x, cell.y) * 0.22 * fcham);
                    d_min = min(d_min, d);
                    b_max = max(b_max, 1.0 - smoothstep(0.0, aa, abs(d) - fthick * 0.72));
                }
            }
        }
        info.fill_sdf = d_min;
        info.border_mask = b_max;
        info.accent_mark = 1.0 - smoothstep(0.0, aa, sd_round_box(p - vec2<f32>(-half_w * 0.9, -half_h * 0.9), vec2<f32>(0.032, 0.007), 0.0));
    } else if lay < 4.5 {
        // 4: FRAMELESS — full bleed with minimal outer hairline frame
        info.fill_sdf = -1.0;
        let d_out = sd_round_box(p, vec2<f32>(0.48 * aspect * fscale, 0.46 * fscale), 0.0);
        info.border_mask = (1.0 - smoothstep(0.0, aa, abs(d_out) - fthick * 0.35)) * 0.45;
    } else if lay < 5.5 {
        // 5: STRATA BAND — Wide cinematic horizontal survey viewport + slim offset rule strips
        let bw = 0.43 * aspect * fscale;
        let bh = 0.25 * fscale;
        let ch = min(bw, bh) * 0.16 * fcham;
        let d_main = sd_chamfer_box(p, vec2<f32>(bw, bh), ch);
        let d_top = sd_round_box(p - vec2<f32>(-bw * 0.24, -bh - 0.056), vec2<f32>(bw * 0.62, 0.022), 0.0);
        let d_bot = sd_round_box(p - vec2<f32>(bw * 0.30, bh + 0.056), vec2<f32>(bw * 0.56, 0.018), 0.0);
        info.fill_sdf = min(d_main, min(d_top, d_bot));
        let b_m = 1.0 - smoothstep(0.0, aa, abs(d_main) - fthick * 0.78);
        let b_t = 1.0 - smoothstep(0.0, aa, abs(d_top) - fthick * 0.42);
        let b_b = 1.0 - smoothstep(0.0, aa, abs(d_bot) - fthick * 0.42);
        info.border_mask = max(b_m, max(b_t * 0.78, b_b * 0.78));
        // Solar coral horizon datum line cutting cleanly across the wide band
        let h_line = abs(p.y + 0.03 * bh) - 0.0028;
        let h_span = step(abs(p.x), bw * 1.06);
        info.accent_mark = (1.0 - smoothstep(0.0, aa, h_line)) * h_span;
        // Latitude notches along top and bottom borders
        let lat_band = smoothstep(0.020, 0.0, abs(abs(p.y) - (bh + 0.020)));
        let lat_tick = step(0.45, abs(fract(p.x * 22.0) - 0.5)) * step(abs(p.x), bw * 0.96);
        info.detail_mask = lat_band * lat_tick * 0.72;
    } else if lay < 6.5 {
        // 6: SWISS POSTER — Off-center Bauhaus circle + tall right index strip + golden-ratio axes
        let rad = 0.37 * fscale;
        let cpos = vec2<f32>(-0.14 * aspect * fscale, 0.0);
        let d_circ = length(p - cpos) - rad;
        let strip_x = 0.30 * aspect * fscale;
        let strip_w = 0.095 * aspect * fscale;
        let strip_h = 0.37 * fscale;
        let d_strip = sd_round_box(p - vec2<f32>(strip_x, 0.0), vec2<f32>(strip_w, strip_h), 0.0);
        info.fill_sdf = min(d_circ, d_strip);
        let b_c = 1.0 - smoothstep(0.0, aa, abs(d_circ) - fthick * 0.85);
        let b_s = 1.0 - smoothstep(0.0, aa, abs(d_strip) - fthick * 0.65);
        info.border_mask = max(b_c, b_s);
        // Outer golden-ratio hairline axes
        let ax_x = (1.0 - smoothstep(0.0, aa, abs(p.x - (cpos.x + rad)) - 0.0014)) * step(abs(p.y), 0.44);
        let ax_y = (1.0 - smoothstep(0.0, aa, abs(p.y - 0.0) - 0.0014)) * step(abs(p.x), 0.46 * aspect);
        info.detail_mask = max(ax_x, ax_y) * 0.52;
        // Bold electric signal registration dot tucked cleanly beside the circle
        let dot_pos = vec2<f32>(cpos.x + rad + 0.056, -rad * 0.82);
        let d_dot = length(p - dot_pos) - 0.028 * fscale;
        info.accent_mark = 1.0 - smoothstep(0.0, aa, d_dot);
    } else if lay < 7.5 {
        // 7: CROSS SLABS — Bold orthogonal brutalist slabs intersecting the full-bleed simulation (ideal for XOR!)
        let vw = 0.145 * aspect * fscale;
        let vh = 0.46 * fscale;
        let hw = 0.46 * aspect * fscale;
        let hh = 0.088 * fscale;
        let d_v = sd_chamfer_box(p - vec2<f32>(-0.18 * aspect * fscale, 0.0), vec2<f32>(vw, vh), 0.04 * fcham);
        let d_h = sd_chamfer_box(p - vec2<f32>(0.05 * aspect * fscale, 0.08 * fscale), vec2<f32>(hw, hh), 0.04 * fcham);
        let d_sq = sd_round_box(p - vec2<f32>(0.34 * aspect * fscale, -0.26 * fscale), vec2<f32>(0.085, 0.085), 0.0);
        info.fill_sdf = min(d_v, min(d_h, d_sq));
        info.border_mask = max(
            1.0 - smoothstep(0.0, aa, abs(d_v) - fthick * 0.65),
            max(1.0 - smoothstep(0.0, aa, abs(d_h) - fthick * 0.65), 1.0 - smoothstep(0.0, aa, abs(d_sq) - fthick * 0.55)),
        );
        info.accent_mark = 1.0 - smoothstep(0.0, aa, sd_round_box(p - vec2<f32>(-0.18 * aspect * fscale, -0.34 * fscale), vec2<f32>(0.045, 0.008), 0.0));
    } else {
        // 8: OFFSET BARS — Asymmetric vertical brutalist strips intersecting wave/automata simulations
        let bw = 0.085 * aspect * fscale;
        let d1 = sd_round_box(p - vec2<f32>(-0.30 * aspect * fscale, 0.0), vec2<f32>(bw * 0.72, 0.44 * fscale), 0.0);
        let d2 = sd_round_box(p - vec2<f32>(-0.02 * aspect * fscale, 0.05 * fscale), vec2<f32>(bw * 1.15, 0.36 * fscale), 0.0);
        let d3 = sd_round_box(p - vec2<f32>(0.29 * aspect * fscale, -0.06 * fscale), vec2<f32>(bw * 0.85, 0.40 * fscale), 0.0);
        info.fill_sdf = min(d1, min(d2, d3));
        info.border_mask = max(
            1.0 - smoothstep(0.0, aa, abs(d1) - fthick * 0.55),
            max(1.0 - smoothstep(0.0, aa, abs(d2) - fthick * 0.65), 1.0 - smoothstep(0.0, aa, abs(d3) - fthick * 0.55)),
        );
        let bar_a = sd_round_box(p - vec2<f32>(-0.02 * aspect * fscale, -0.31 * fscale), vec2<f32>(bw * 1.15, 0.008), 0.0);
        info.accent_mark = 1.0 - smoothstep(0.0, aa, bar_a);
    }

    // ---- Chunked noise erosion biting cleanly into the strict frame geometry ----
    if erosion > 0.01 && (lay < 3.5 || lay > 4.5) {
        let px_pos = p_in * u.time_res.w;
        let cell_id = floor(px_pos / chunk_px);
        let cell_n = h21(cell_id + vec2<f32>(seed_v * 17.3, floor(t * 0.25) * 0.0));
        let large_n = nsample(p_in * 1.45 + vec2<f32>(seed_v * 0.13, t * 0.012)).r;
        // Erode predominantly near the frame boundary for brutalist chunk cutouts
        let edge_band = smoothstep(0.11, 0.0, abs(info.fill_sdf));
        let bite = step(1.0 - erosion * 0.62, cell_n * 0.62 + large_n * 0.48) * edge_band;
        let solid_chunk = step(1.0 - erosion * 0.28, cell_n * 0.8 + (1.0 - large_n) * 0.3) * smoothstep(0.08, 0.005, abs(info.fill_sdf));
        info.cut_zone = max(bite, solid_chunk);
        info.fill_sdf = select(info.fill_sdf, info.fill_sdf + 0.08 * erosion, bite > 0.5);
        info.border_mask = info.border_mask * (1.0 - bite * 0.92);
        // Add crisp outline along eroded rectangular chunk boundaries
        let chunk_uv = fract(px_pos / chunk_px);
        let chunk_edge = max(step(chunk_uv.x, 0.07), max(step(0.93, chunk_uv.x), max(step(chunk_uv.y, 0.07), step(0.93, chunk_uv.y))));
        info.detail_mask = max(info.detail_mask, bite * chunk_edge * 0.72);
    }

    // ---- Corner marks (6 variants, all sharing identical edge_softness!) & consistent ruler ticks ----
    let cstyle = u.ex0.y;
    let show_ticks = u.ex0.z > 0.5;
    if ticks > 0.01 && (cstyle > 0.5 || show_ticks) {
        let cr = 0.015;
        let sw = 0.0014;
        if cstyle > 0.5 {
            let corners = array<vec2<f32>, 4>(
                vec2<f32>(-0.46 * aspect, -0.44),
                vec2<f32>( 0.46 * aspect, -0.44),
                vec2<f32>(-0.46 * aspect,  0.44),
                vec2<f32>( 0.46 * aspect,  0.44),
            );
            let signs = array<vec2<f32>, 4>(
                vec2<f32>( 1.0,  1.0),
                vec2<f32>(-1.0,  1.0),
                vec2<f32>( 1.0, -1.0),
                vec2<f32>(-1.0, -1.0),
            );
            for (var k = 0; k < 4; k = k + 1) {
                let d_vec = p_in - corners[k];
                let dp = abs(d_vec);
                var m = 0.0;
                if cstyle < 1.5 {
                    // 1: Cross (+) — consistent edge_aa on both ends!
                    let hbar = (1.0 - smoothstep(cr - aa * 0.5, cr + aa * 0.5, dp.x)) * (1.0 - smoothstep(sw, sw + aa, dp.y));
                    let vbar = (1.0 - smoothstep(cr - aa * 0.5, cr + aa * 0.5, dp.y)) * (1.0 - smoothstep(sw, sw + aa, dp.x));
                    m = max(hbar, vbar);
                } else if cstyle < 2.5 {
                    // 2: Bracket (editorial L crop mark pointing inward)
                    let lp = d_vec * signs[k];
                    let hb = (1.0 - smoothstep(0.0, aa, abs(lp.y) - sw)) * (1.0 - smoothstep(-aa, 0.0, -lp.x)) * (1.0 - smoothstep(cr * 1.45, cr * 1.45 + aa, lp.x));
                    let vb = (1.0 - smoothstep(0.0, aa, abs(lp.x) - sw)) * (1.0 - smoothstep(-aa, 0.0, -lp.y)) * (1.0 - smoothstep(cr * 1.45, cr * 1.45 + aa, lp.y));
                    m = max(hb, vb);
                } else if cstyle < 3.5 {
                    // 3: Dot (minimalist Swiss dot + delicate micro-ring)
                    let r0 = length(d_vec);
                    let dot_m = 1.0 - smoothstep(0.0035, 0.0035 + aa, r0);
                    let rng = (1.0 - smoothstep(0.001, 0.001 + aa, abs(r0 - 0.011))) * 0.65;
                    m = max(dot_m, rng);
                } else if cstyle < 4.5 {
                    // 4: Target (precision reticle ring + tiny center dot)
                    let r0 = length(d_vec);
                    let rng = 1.0 - smoothstep(sw, sw + aa, abs(r0 - 0.013));
                    let ctr = 1.0 - smoothstep(0.0024, 0.0024 + aa, r0);
                    m = max(rng, ctr);
                } else {
                    // 5: Index (bold Marathon-style solid corner tick block + pip)
                    let lp = d_vec * signs[k];
                    let blk = 1.0 - smoothstep(0.0, aa, sd_round_box(lp - vec2<f32>(0.008, 0.003), vec2<f32>(0.010, 0.0032), 0.0));
                    let pip = 1.0 - smoothstep(0.0, aa, sd_round_box(lp - vec2<f32>(0.0028, 0.013), vec2<f32>(0.0028, 0.0028), 0.0));
                    m = max(blk, pip);
                }
                info.detail_mask = max(info.detail_mask, m * ticks);
            }
        }
        // Consistent vertical ruler ticks along left/right margin (early-out away from edges!)
        if show_ticks {
            let tick_half_w = 0.012;
            let dx_t = abs(abs(p_in.x) - 0.46 * aspect);
            if dx_t < tick_half_w + aa * 0.5 && abs(p_in.y) < 0.35 + aa * 0.5 {
                let tick_x_mask = 1.0 - smoothstep(tick_half_w - aa * 0.5, tick_half_w + aa * 0.5, dx_t);
                let cell_y = abs(fract(p_in.y * 26.0) - 0.5) / 26.0;
                let tick_y_mask = 1.0 - smoothstep(sw * 0.9, sw * 0.9 + aa, 0.0192 - cell_y);
                let y_span = 1.0 - smoothstep(0.35 - aa * 0.5, 0.35 + aa * 0.5, abs(p_in.y));
                info.detail_mask = max(info.detail_mask, tick_x_mask * tick_y_mask * y_span * ticks * 0.78);
            }
        }
    }

    return info;
}

// ---------- Dynamic floating strict shapes (independent of frame!) ----------
struct DynRes {
    fill: f32,
    outline: f32,
};

fn eval_dyn_shapes(p_in: vec2<f32>, t: f32, seed_v: f32, aa: f32) -> DynRes {
    var out: DynRes;
    out.fill = 0.0;
    out.outline = 0.0;
    let stype = u.ex1.z;
    if stype < 0.5 {
        return out;
    }
    let count = i32(clamp(u.ex1.w, 1.0, 10.0));
    let sz_mul = u.ex2.x;
    let spd = u.ex2.y;
    let rot_spd = u.ex2.w;
    let thick = mix(0.0018, 0.010, u.ex3.x);
    let aspect = u.time_res.y;

    for (var i = 0; i < count; i = i + 1) {
        let fi = f32(i);
        let h1 = h11(seed_v * 3.7 + fi * 17.3);
        let h2 = h11(seed_v * 7.1 + fi * 29.9);
        let h3 = h11(seed_v * 11.3 + fi * 43.1);
        let phase = h1 * 6.28318 + t * (0.14 + h2 * 0.22) * spd;
        let ctr = vec2<f32>(
            sin(phase + fi * 1.1) * (0.36 * aspect * (0.5 + 0.5 * h2)),
            cos(phase * 0.78 + fi * 2.3) * (0.34 * (0.45 + 0.55 * h3)),
        );
        let ang = (h3 * 6.28318) + t * (h2 - 0.5) * 0.55 * rot_spd;
        let lp = rot2(ang) * (p_in - ctr);
        let sc = (0.045 + 0.068 * h1) * sz_mul;

        var kind = stype;
        if stype > 4.5 {
            // 5: Mix — curated blend of bars, rings, blocks, chevrons
            kind = 1.0 + f32(i % 4);
        }

        var d = 9.0;
        if kind < 1.5 {
            // 1: Bars (sleek brutalist slab)
            d = sd_round_box(lp, vec2<f32>(sc * 1.75, sc * 0.22), 0.0);
        } else if kind < 2.5 {
            // 2: Rings (thin precision circle)
            d = sd_ring(lp, sc * 0.95, thick * 0.9);
        } else if kind < 3.5 {
            // 3: Blocks (chamfered square)
            d = sd_chamfer_box(lp, vec2<f32>(sc * 0.78, sc * 0.78), sc * 0.24);
        } else {
            // 4: Chevrons (sharp diagonal arrow/L)
            let d1 = sd_seg(lp, vec2<f32>(-sc * 0.75, -sc * 0.55), vec2<f32>(sc * 0.55, 0.0)) - thick * 1.1;
            let d2 = sd_seg(lp, vec2<f32>(-sc * 0.75,  sc * 0.55), vec2<f32>(sc * 0.55, 0.0)) - thick * 1.1;
            d = min(d1, d2);
        }
        out.fill = max(out.fill, 1.0 - smoothstep(-aa * 0.5, aa * 0.5, d));
        out.outline = max(out.outline, 1.0 - smoothstep(0.0, aa, abs(d) - thick * 0.55));
    }
    return out;
}

// ---------- Big-scale procedural blob & simulation field ----------
fn eval_blob_field(p_in: vec2<f32>, t: f32, seed_v: f32, cpu: f32, ram: f32, solar: f32, _batt: f32) -> f32 {
    let sim = u.s0.x;
    let bscale = 1.0 / max(u.s0.y, 0.15); // larger blob_scale = bigger shapes
    let oct = i32(clamp(u.s1.y, 1.0, 5.0));
    // Monotonic integrated phase from CPU (never jumps or resets when battery/speed changes!).
    let pt = u.wb1.w;
    let warp = u.s1.x * (1.0 + cpu * 0.45 * u.wb0.x * u.wb0.y);
    let breath = u.s1.w * 0.14 * sin(pt * 0.45 + solar * 6.28318 * u.wb0.w);

    // Subtle cursor magnetic warp (skipped when cursor_force == 0!)
    var q_base = p_in;
    if abs(u.mouse.w) > 0.001 {
        let m = u.mouse.xy * vec2<f32>(u.time_res.y * 0.5, 0.5);
        let dm = p_in - m;
        let dist2 = dot(dm, dm);
        let m_push = exp(-dist2 * 7.5) * u.mouse.w * 0.18;
        q_base = p_in + normalize(dm + vec2<f32>(0.0001)) * m_push;
    }
    var q = q_base * (0.65 * bscale) + vec2<f32>(seed_v * 0.37, seed_v * 0.19);
    // Slow circadian drift angle
    let ang = solar * 6.28318 * u.wb0.w * u.wb0.x * 0.25 + pt * 0.015;
    q = rot2(ang) * q;

    let drift = vec2<f32>(pt * 0.032, -pt * 0.021);
    if sim < 0.5 {
        // 0: INK ADVECT — big domain-warped FBM liquid ink mass (skips warp samples when warp == 0)
        var w_off = vec2<f32>(0.0);
        if warp > 0.005 {
            let w1 = nsample(q * 0.65 + drift).rg - 0.5;
            w_off = (nsample(q * 1.15 - drift * 0.7 + w1 * warp * 0.45).rg - 0.5) * (warp * 0.52);
        }
        var sum = 0.0;
        var amp = 0.55;
        var freq = 1.0;
        var norm = 0.0;
        for (var i = 0; i < oct; i = i + 1) {
            sum = sum + amp * nsample(q * freq + w_off + drift * 0.5 * f32(i + 1)).r;
            norm = norm + amp;
            amp = amp * 0.52;
            freq = freq * 1.92;
        }
        return clamp(sum / norm + breath + (ram - 0.45) * 0.12 * u.wb0.x * u.wb0.z, 0.0, 1.0);
    } else if sim < 1.5 {
        // 1: CONTOUR RINGS — organic ridged wave field (topographic manga ink)
        let w = nsample(q * 0.75 + drift * 0.6).rg - 0.5;
        let a = nsample(q * 0.85 + w * warp * 0.55 + drift * 0.45);
        let b = nsample(q * 1.55 - w * warp * 0.35 - drift * 0.32);
        let ridge = 1.0 - abs(a.r * 2.0 - 1.0);
        let cell = 1.0 - a.g;
        let f = mix(a.r, ridge * 0.65 + cell * 0.35, clamp(0.45 + 0.35 * f32(oct) / 5.0, 0.0, 1.0));
        let wave = 0.5 + 0.5 * sin((f * 3.8 + b.r * 1.4 - pt * 0.25) * PI);
        return clamp(mix(f, wave, 0.55) + breath, 0.0, 1.0);
    } else if sim < 2.5 {
        // 2: CURL FLOW — swirling directional fluid filaments great for ASCII fields
        let n1 = nsample(q * 0.72 + drift * 0.55).r;
        let n2 = nsample(q * 0.72 + vec2<f32>(0.02, 0.0) + drift * 0.55).r;
        let n3 = nsample(q * 0.72 + vec2<f32>(0.0, 0.02) + drift * 0.55).r;
        let curl = vec2<f32>(n3 - n1, -(n2 - n1)) * 18.0 * warp;
        let f1 = nsample(q * 1.05 + curl * 0.28 + drift * 0.8).r;
        let f2 = nsample(q * 2.0 - curl * 0.22 - drift * 0.45).g;
        let val = f1 * 0.65 + f2 * 0.35 + breath;
        return clamp(val + (ram - 0.45) * 0.12 * u.wb0.x * u.wb0.z, 0.0, 1.0);
    } else if sim < 3.5 {
        // 3: METABALL DRIFT — crisp sculptural orbiting liquid shapes distributed across frame
        var acc = 0.0;
        let wn = select(0.0, (nsample(q * 0.85 + drift * 0.65).r - 0.5) * 0.10 * warp, warp > 0.005);
        for (var i = 0; i < 5; i = i + 1) {
            let fi = f32(i);
            let ang_b = pt * (0.14 + fi * 0.045) + fi * 1.2566 + seed_v;
            let ctr = vec2<f32>(
                cos(ang_b) * (0.26 + 0.10 * sin(fi * 2.1 + pt * 0.11)) - 0.10,
                sin(ang_b * 1.25 + fi) * 0.24,
            );
            let d = length(p_in - ctr) + wn;
            let rad = (0.095 + 0.032 * h11(seed_v + fi * 9.3)) * (1.0 + breath * 0.8);
            acc = acc + (rad * rad) / max(d * d + 0.004, 0.004);
        }
        return clamp(acc * 0.22, 0.0, 1.0);
    } else {
        // 4: STRATA WAVE — serene layered horizontal dune / geological sediment bands (infinitely seamless)
        let sx = p_in.x * (0.75 * bscale) + pt * 0.025 + seed_v * 0.31;
        let w1 = (nsample(vec2<f32>(sx * 0.65, p_in.y * 0.45 + seed_v * 0.17)).r - 0.5) * 0.38 * warp;
        let w2 = sin(sx * 2.4 + pt * 0.18 + solar * 6.28318 * u.wb0.w * u.wb0.x) * 0.09;
        let w3 = (nsample(vec2<f32>(sx * 1.4 - pt * 0.015, p_in.y * 1.1)).g - 0.5) * 0.14 * warp;
        let elev = 0.52 - (p_in.y + w1 * 0.42 + w2 + w3) * 1.65;
        let quant = floor(elev * 6.0) / 6.0;
        let stepped = mix(elev, quant, 0.38);
        return clamp(stepped + breath * 0.7 + (ram - 0.45) * 0.08 * u.wb0.x * u.wb0.z, 0.0, 1.0);
    }
}

// ---------- Manga screentones (evaluates ONLY the active style!) ----------
fn eval_screentone(px: vec2<f32>, shade: f32, style: f32, scale: f32) -> f32 {
    if style < 0.5 || shade <= 0.02 {
        return 0.0;
    }
    let cell = max(4.5 / max(scale, 0.2), 2.2);
    if style < 1.5 {
        let r45 = rot2(0.785398);
        let gf = fract(r45 * px / cell) - 0.5;
        let dot_r = sqrt(clamp(shade, 0.0, 1.0)) * 0.62;
        return 1.0 - smoothstep(dot_r - 0.10, dot_r + 0.10, length(gf));
    } else if style < 2.5 {
        let r45 = rot2(0.785398);
        let rm45 = rot2(-0.785398);
        let h1 = 1.0 - smoothstep(0.0, 0.14, abs(fract((r45 * px).y / (cell * 0.92)) - 0.5) - shade * 0.34);
        let h2 = 1.0 - smoothstep(0.0, 0.14, abs(fract((rm45 * px).y / (cell * 0.92)) - 0.5) - max(shade - 0.35, 0.0) * 0.42);
        return max(h1, h2 * step(0.32, shade));
    } else if style < 3.5 {
        return 1.0 - smoothstep(0.0, 0.14, abs(fract(px.y / (cell * 0.85)) - 0.5) - shade * 0.38);
    }
    // 4: Combined manga shading (halftone midtones + crosshatch darks when shade > 0.45)
    let r45 = rot2(0.785398);
    let pr45 = r45 * px;
    let gf = fract(pr45 / cell) - 0.5;
    let dot_r = sqrt(clamp(shade, 0.0, 1.0)) * 0.62;
    let halftone = 1.0 - smoothstep(dot_r - 0.10, dot_r + 0.10, length(gf));
    if shade <= 0.45 {
        return halftone;
    }
    let rm45 = rot2(-0.785398);
    let h1 = 1.0 - smoothstep(0.0, 0.14, abs(fract(pr45.y / (cell * 0.92)) - 0.5) - shade * 0.34);
    let h2 = 1.0 - smoothstep(0.0, 0.14, abs(fract((rm45 * px).y / (cell * 0.92)) - 0.5) - max(shade - 0.35, 0.0) * 0.42);
    let crosshatch = max(h1, h2);
    return mix(halftone, max(halftone, crosshatch * 0.85), smoothstep(0.45, 0.78, shade));
}

// ---------- Glyph atlas sampler ----------
fn sample_glyph(px: vec2<f32>, cell_px: f32, row: f32, level: f32) -> f32 {
    let cs = max(cell_px, 6.0);
    let cell_uv = fract(px / cs);
    let col = clamp(floor(level * 15.99), 0.0, 15.0);
    let atlas_uv = vec2<f32>((col + clamp(cell_uv.x, 0.04, 0.96)) / 16.0, (row + clamp(cell_uv.y, 0.04, 0.96)) / 4.0);
    return textureSampleLevel(tex_glyph, samp_lin, atlas_uv, 0.0).r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = u.time_res.x;
    let aspect = u.time_res.y;
    let res = u.time_res.zw;
    let seed_v = u.g0.x;

    // Real-world signals modulated by master coupling
    let wc = u.wb0.x;
    let cpu = u.world.x * u.wb0.y * wc;
    let ram = u.world.y * u.wb0.z * wc;
    let batt = u.world.z;
    let solar = u.world.w;

    // 1. Camera optics (skip barrel distortion entirely when value is 0!)
    var uv0 = in.uv;
    if abs(u.opt0.y) > 0.001 {
        let k_lens = u.opt0.y * 0.42;
        uv0 = barrel((in.uv - 0.5) * (1.0 - max(k_lens, 0.0) * 0.22) + 0.5, k_lens);
    }

    // 1b. Wallpaper Displacement Wave swap FX (anim_kind == 4): bends the underlying scene UV!
    var disp_env = 0.0;
    var disp_crest = 0.0;
    if u.mask0.w > 3.5 && u.chev0.x >= 0.0 && u.chev0.x < 1.0 {
        let dp = clamp(u.chev0.x, 0.0, 1.0);
        let ddir = select(-1.0, 1.0, u.chev0.y >= 0.0);
        let dstr = clamp(u.chev2.x, 0.1, 2.0);
        let dscale = clamp(u.chev0.w, 0.35, 1.4);
        let dthick = clamp(u.chev1.w, 0.2, 1.2);
        let dfade = smoothstep(0.0, 0.14, dp) * (1.0 - smoothstep(0.76, 1.0, dp));
        let front_u = mix(-0.18, 1.18, select(1.0 - dp, dp, ddir > 0.0));
        let bend = sin(in.uv.y * PI) * 0.065 * ddir + sin(in.uv.y * 13.0 + dp * 9.0 * ddir) * 0.012;
        let dist = in.uv.x - (front_u + bend);
        let width = (0.048 + 0.082 * dthick) * (0.72 + 0.28 * dscale);
        let norm_d = dist / max(width, 0.01);
        let gauss = exp(-norm_d * norm_d * 0.5);
        // Optional trailing ripple echoes controlled by trails (0..4)
        var ripple = sin(norm_d * 2.9) * gauss;
        let trails_n = min(u32(u.chev1.x), 4u);
        for (var i = 0u; i < 4u; i = i + 1u) {
            if i < trails_n {
                let fi = f32(i) + 1.0;
                let td = (in.uv.x - (front_u + bend - ddir * fi * width * 1.45)) / max(width * 0.72, 0.01);
                let tg = exp(-td * td * 0.5) * (0.48 / (fi * 0.85 + 0.5));
                ripple = ripple + sin(td * 2.6) * tg;
                disp_env = max(disp_env, tg * dfade);
            }
        }
        let eb = clamp(u.chev2.y, 0.0, 1.0);
        let dx_c = abs(in.uv.x - 0.5) * 2.0;
        let dy_c = abs(in.uv.y - 0.5) * 2.0;
        let ex = dx_c * dx_c;
        let ey = dy_c * dy_c;
        let ew_raw = 1.12 * max(ex, ey) + 0.42 * (ex * ey);
        let edge_w = mix(1.0, ew_raw, eb);
        let amp = 0.068 * dstr * (0.68 + 0.32 * dscale) * dfade * edge_w;
        let disp_x = (ripple * 0.78 - norm_d * gauss * 0.32) * amp * ddir;
        let disp_y = (cos(in.uv.y * 9.5 + dp * 7.0 * ddir) * gauss + sin(norm_d * 2.1) * gauss * 0.4) * amp * 0.42;
        uv0 = clamp(uv0 + vec2<f32>(disp_x, disp_y), vec2<f32>(0.0), vec2<f32>(1.0));
        let ew_env = mix(1.0, mix(0.24, 1.15, clamp(ew_raw, 0.0, 1.0)), eb);
        disp_env = max(disp_env, gauss * dfade) * ew_env;
        disp_crest = exp(-norm_d * norm_d * 4.5) * dfade * ew_env;
    }
    let px = uv0 * res;

    // 2. Stepped glitch slices (skipped completely when amount or freq is 0!)
    let gfreq = clamp(u.opt1.z + cpu * 0.28, 0.0, 1.0);
    let gamt = u.opt1.w;
    var g_env = 0.0;
    var glitch_dx = 0.0;
    if gamt > 0.005 && gfreq > 0.005 {
        let gblk = max(u.opt2.x, 6.0);
        let g_period = mix(11.0, 2.2, gfreq);
        let g_ev = floor(t / g_period);
        let g_loc = t - g_ev * g_period;
        let g_dur = 0.26;
        let g_fire = step(h11(g_ev + seed_v), gfreq * 0.72) * step(g_loc, g_dur);
        if g_fire > 0.5 {
            g_env = sin(clamp(g_loc / g_dur, 0.0, 1.0) * PI);
            let row_b = floor(px.y / gblk);
            let row_h = h11(row_b * 13.7 + g_ev * 29.1 + seed_v);
            let slice_on = step(0.76, row_h);
            glitch_dx = (row_h - 0.88) * 0.26 * g_env * slice_on * gamt;
        }
    }

    // Parallax offset
    let par = u.mouse.z * 0.018;
    let uv_base = uv0 + vec2<f32>(glitch_dx, 0.0);
    let p_frame = (uv_base - 0.5) * vec2<f32>(aspect, 1.0) - u.mouse.xy * par * 0.65;
    let p_blob = (uv_base - 0.5) * vec2<f32>(aspect, 1.0) - u.mouse.xy * par * 1.15;

    // 3. Evaluate strict geometric frame + eroded chunks
    let fr = eval_frame(p_frame, seed_v, t);
    let clip_mode = u.g2.w;
    let is_combine_xor = clip_mode > 2.5 && clip_mode < 3.5;
    let is_combine_lens = clip_mode > 3.5;
    var inside_geo = 1.0 - smoothstep(-0.002, 0.003, fr.fill_sdf);
    var frame_mask = select(
        select(1.0, 1.0 - smoothstep(-0.01, 0.09, fr.fill_sdf), clip_mode < 1.5),
        inside_geo,
        clip_mode < 0.5,
    );
    // Optional custom user mask image (`mask.png`) layered with Frame geometry
    if u.mask0.x > 0.5 {
        let m_uv = clamp(uv_base, vec2<f32>(0.001), vec2<f32>(0.999));
        let ms = textureSampleLevel(tex_mask, samp_lin, m_uv, 0.0);
        let luma_m = dot(ms.rgb, LUMA);
        var m_val = mix(1.0, luma_m, ms.a);
        if u.mask0.y > 0.5 {
            m_val = 1.0 - m_val;
        }
        let m_soft = mix(0.02, 0.36, clamp(u.ex0.x, 0.0, 1.0));
        m_val = smoothstep(0.5 - m_soft, 0.5 + m_soft, m_val);
        let m_mode = u.mask0.z;
        if m_mode < 0.5 {
            frame_mask = frame_mask * m_val;
            inside_geo = inside_geo * m_val;
        } else if m_mode < 1.5 {
            frame_mask = m_val;
            inside_geo = m_val;
        } else {
            frame_mask = frame_mask * (1.0 - m_val);
            inside_geo = inside_geo * (1.0 - m_val);
        }
    }

    // 4. Evaluate field: skip entirely outside frame_mask when Hard Clip & no full-grid ASCII!
    let sim_id = u.s0.x;
    let sort_amt = u.t0.y;
    let ascii_mode = u.t1.z;
    let ascii_op = u.t2.x;
    let need_field = sim_id >= 4.5 || clip_mode >= 0.5 || frame_mask > 0.001 || (ascii_mode > 3.5 && ascii_op > 0.01);
    var raw_field = 0.0;
    var sim_extra = 0.0;
    var wave_n = vec2<f32>(0.0);
    if need_field {
        if sim_id >= 4.5 {
            let suv = clamp(uv_base, vec2<f32>(0.002), vec2<f32>(0.998));
            let sc = textureSampleLevel(tex_sim, samp_lin, suv, 0.0);
            if sim_id < 5.5 {
                raw_field = clamp(sc.g * 2.1, 0.0, 1.0);
                sim_extra = sc.b;
            } else if sim_id < 6.5 {
                let eps = vec2<f32>(1.0 / 256.0, 1.0 / 144.0);
                let hx = textureSampleLevel(tex_sim, samp_lin, suv + vec2<f32>(eps.x, 0.0), 0.0).r
                    - textureSampleLevel(tex_sim, samp_lin, suv - vec2<f32>(eps.x, 0.0), 0.0).r;
                let hy = textureSampleLevel(tex_sim, samp_lin, suv + vec2<f32>(0.0, eps.y), 0.0).r
                    - textureSampleLevel(tex_sim, samp_lin, suv - vec2<f32>(0.0, eps.y), 0.0).r;
                wave_n = vec2<f32>(hx, hy);
                let caustic = clamp(length(wave_n) * 4.5 + sc.b * 0.75, 0.0, 1.0);
                raw_field = clamp(0.5 + sc.r * 0.9 + caustic * 0.35, 0.0, 1.0);
                sim_extra = caustic;
            } else {
                raw_field = clamp(sc.r, 0.0, 1.0);
                sim_extra = sc.g;
            }
        } else {
            var p_eval = p_blob;
            if sort_amt > 0.01 {
                let col_idx = floor(px.x / 3.0);
                let col_h = h11(col_idx + seed_v * 3.1);
                let bleed_gate = max(fr.cut_zone, step(0.84, col_h) * smoothstep(0.14, 0.0, abs(fr.fill_sdf)));
                let drag_y = (col_h - 0.35) * 0.16 * sort_amt * bleed_gate * (0.65 + 0.35 * sin(t * 0.35 + col_h * 9.0));
                p_eval.y = p_eval.y - drag_y;
            }
            raw_field = eval_blob_field(p_eval, t, seed_v, cpu, ram, solar, batt);
        }
    }
    let thresh = u.s0.z;
    let soft = max(u.s0.w * 0.32, 0.008);
    let blob_raw = select(0.0, smoothstep(thresh - soft, thresh + soft, raw_field), need_field);
    let blob = blob_raw * frame_mask;

    // Contours / topographic isoline rings inside field
    let c_dens = u.t0.x;
    var contour = 0.0;
    if c_dens > 0.01 && frame_mask > 0.001 {
        let freq_c = mix(4.0, 26.0, c_dens);
        let ring = abs(fract(raw_field * freq_c) - 0.5);
        contour = (1.0 - smoothstep(0.02, 0.09, ring)) * frame_mask;
    }

    // 5. Ink edge pooling / dry-brush roughness (skips noise lookup when ink_edge == 0 or outside frame!)
    let ink_amt = u.t1.y;
    var edge_band = 0.0;
    var edge_rough = 0.0;
    if ink_amt > 0.005 && frame_mask > 0.001 {
        edge_band = (1.0 - smoothstep(0.0, soft * 1.4 + 0.032, abs(raw_field - thresh))) * frame_mask;
        if edge_band > 0.005 {
            let grunge_uv = (uv0 * res) / (420.0 * max(u.t2.w, 0.25));
            let gr = nsample(grunge_uv + vec2<f32>(seed_v * 0.07, seed_v * 0.11));
            edge_rough = edge_band * smoothstep(0.28, 0.85, gr.b * 0.75 + gr.g * 0.25) * ink_amt;
        }
    }

    // 6. Paper / background composition (+ optional image media canvas!)
    let bg_base = u.col_bg.rgb;
    let fg_col = u.col_fg.rgb;
    let ac_col = u.col_ac.rgb;
    let sc_col = u.col_sc.rgb;
    var col = bg_base;

    let m_slot = u.med0.x;
    let m_op = u.med0.y;
    let m_blend = u.med0.z;
    let m_par = u.med0.w * 0.014;
    if m_slot > 0.5 && m_op > 0.005 {
        let m_zoom = 1.0 + 0.045 * u.med0.w;
        let muv = clamp((uv_base - 0.5) / m_zoom + 0.5 - u.mouse.xy * m_par, vec2<f32>(0.001), vec2<f32>(0.999));
        let mc = textureSampleLevel(tex_media, samp_lin, muv, 0.0).rgb;
        if m_blend < 0.5 {
            // 0: Under (full-bleed atmospheric artwork canvas!)
            col = mix(col, mc, m_op);
        } else if m_blend < 1.5 {
            // 1: Framed (artwork strictly revealed inside the geometric frame!)
            col = mix(col, mc, m_op * inside_geo);
        } else if m_blend < 2.5 {
            // 2: Multiply (silkscreen/print multiply)
            col = mix(col, col * mc, m_op);
        } else {
            // 3: Screen (luminous projection over dark background)
            col = mix(col, 1.0 - (1.0 - col) * (1.0 - mc), m_op);
        }
    }

    // Subtle hairline architectural grid
    let gdens = u.g2.y;
    if gdens > 0.01 {
        let gpx = mix(120.0, 28.0, gdens);
        // Marginal subtle frame grid without stretching at barrel corners
        let side_edge = smoothstep(0.0, 0.025, min(min(uv0.x, 1.0 - uv0.x), min(uv0.y, 1.0 - uv0.y)));
        let gv = abs(fract(px / gpx) - 0.5);
        let gline = 1.0 - smoothstep(0.47, 0.50, max(gv.x, gv.y));
        col = mix(col, mix(bg_base, sc_col, 0.14), (1.0 - gline) * gdens * 0.55 * side_edge);
    }

    // Slight tonal elevation inside the active frame window (independent color & opacity!)
    if u.ex1.x > 0.5 && u.ex3.w > 0.005 {
        col = mix(col, u.col_fil.rgb, frame_mask * u.ex3.w);
    }

    // 7. Manga screentones (skipped completely when style == Off or strength == 0!)
    let tone_strength = u.t1.x;
    if u.t0.z >= 0.5 && tone_strength > 0.005 && frame_mask > 0.001 {
        let tone_val = clamp((raw_field - (thresh - 0.22)) / 0.52, 0.0, 1.0) * frame_mask;
        let tone_pat = eval_screentone(px, tone_val * (1.0 - blob * 0.45), u.t0.z, u.t0.w);
        col = mix(col, mix(fg_col, sc_col, 0.35), tone_pat * tone_strength * 0.75);
    }

    // Vertical pixel-sort streak highlight (restrained accent sheen on vertical pulls)
    if sort_amt > 0.01 {
        let col_idx = floor(px.x / 3.0);
        let col_h = h11(col_idx + seed_v * 3.1);
        let streak = step(0.86, col_h) * smoothstep(0.16, 0.0, abs(fr.fill_sdf)) * raw_field;
        col = mix(col, ac_col, streak * sort_amt * 0.28 * (0.5 + 0.5 * sin(px.y * 0.02 - t * 1.4)));
    }

    // Solid blob fill + crisp ink edge pooling
    col = mix(col, fg_col, blob);
    col = mix(col, mix(fg_col, ac_col, 0.24), edge_rough * 0.85);
    // Crisp accent contour isoline highlight
    col = mix(col, ac_col, contour * (0.35 + 0.45 * smoothstep(0.4, 0.9, raw_field)) * c_dens * 0.65);

    // Special optical caustics / spiral wavefront accent when GPU ping-pong sim is active
    if sim_id >= 5.5 && sim_id < 6.5 {
        // Wave PDE refracts a sharp geometric grid + casts bright liquid caustics!
        let rpx = px + wave_n * (190.0 * u.ex3.z);
        let wg = abs(fract(rpx / 54.0) - 0.5);
        let wgrid = (1.0 - smoothstep(0.47, 0.50, max(wg.x, wg.y)));
        col = mix(col, mix(fg_col, ac_col, 0.45), (1.0 - wgrid) * 0.34 * (0.35 + 0.65 * inside_geo));
        col = col + ac_col * pow(sim_extra, 2.0) * (0.35 + 0.65 * inside_geo) * 0.65;
        col = col + fg_col * pow(sim_extra, 3.0) * 0.25;
    } else if sim_id >= 6.5 {
        // Cyclic CA advancing wavefront glint
        col = mix(col, ac_col, sim_extra * 0.52);
    } else if sim_id >= 4.5 {
        // Gray-Scott subtle Turing trail accent
        col = mix(col, sc_col, max(0.0, sim_extra - raw_field * 0.5) * 0.22);
    }

    // 8. Sharp accent rim along exact blob threshold contour (skipped when ink_amt < 0.05!)
    var rim_line = 0.0;
    if ink_amt >= 0.05 && frame_mask > 0.001 {
        rim_line = (1.0 - smoothstep(0.0, 0.016 + 0.01 * soft, abs(raw_field - thresh))) * frame_mask;
        col = mix(col, ac_col, rim_line * (0.28 + 0.45 * u.opt2.y));
    }

    // Combined geometry modes: XOR polarity inversion OR Split Lens!
    if is_combine_xor {
        let inv_c = vec3<f32>(1.0) - col;
        col = mix(col, mix(inv_c, ac_col, rim_line * 0.45), inside_geo * 0.94);
    } else if is_combine_lens {
        let lens_c = clamp((col - 0.5) * 1.18 + 0.50 + ac_col * 0.06, vec3<f32>(0.0), vec3<f32>(1.0));
        col = mix(mix(bg_base, col, 0.62), lens_c, inside_geo);
    }

    // 9. ASCII / Katakana / Technical Glyph Matrix Overlay
    if ascii_mode > 0.5 && ascii_op > 0.01 {
        let cell_px = u.t1.w;
        var a_mask = 0.0;
        var level = raw_field;
        if ascii_mode < 1.5 {
            // Inside blobs
            a_mask = blob;
        } else if ascii_mode < 2.5 {
            // Eroded frame cuts & sparse border margins
            a_mask = max(fr.cut_zone, fr.border_mask * 0.4 + edge_band * 0.65);
            level = clamp(h21(floor(px / cell_px) + vec2<f32>(seed_v, floor(t * 0.4))), 0.12, 0.95);
        } else if ascii_mode < 3.5 {
            // Edge trace along contours & frame
            a_mask = max(edge_band, contour * 0.85);
            level = clamp(0.35 + raw_field * 0.6, 0.0, 1.0);
        } else {
            // Full grid simulation field (VECTOR vibe — clean negative space outside aperture!)
            a_mask = 0.06 + 0.94 * max(frame_mask, fr.border_mask * 0.75);
            let mapped = clamp((raw_field - 0.24) / 0.68, 0.0, 1.0);
            level = pow(mapped, 1.40);
        }
        let glyph = sample_glyph(px, cell_px, u.t2.y, level);
        let g_col = select(sc_col, ac_col, raw_field > 0.58 || fr.cut_zone > 0.5);
        col = mix(col, g_col, glyph * a_mask * ascii_op * 0.92);
    }

    // 10. Strict geometric borders, corner marks, ticks & signature accent mark (independent colors!)
    let es_g = clamp(u.ex0.x, 0.0, 1.0);
    let aa_g = mix(1.4 / u.time_res.w, 0.016, es_g * es_g);
    col = mix(col, u.col_mrk.rgb, fr.detail_mask * 0.85);
    if u.ex0.w > 0.5 {
        col = mix(col, u.col_frm.rgb, fr.border_mask * 0.96);
    }
    if u.ex1.y > 0.5 {
        col = mix(col, ac_col, fr.accent_mark * 0.95);
    }

    // 10b. Dynamic floating strict shapes (skipped completely when Off or opacity == 0!)
    let dyn_op = u.ex3.y;
    let dyn_mode = u.ex2.z;
    if dyn_op > 0.01 && u.ex1.z > 0.5 {
        let dyn_s = eval_dyn_shapes(p_frame, t, seed_v, aa_g);
        if dyn_mode < 0.5 {
            col = mix(col, fg_col, dyn_s.fill * dyn_op);
        } else if dyn_mode < 1.5 {
            col = mix(col, sc_col, dyn_s.outline * dyn_op);
        } else if dyn_mode < 2.5 {
            col = mix(col, vec3<f32>(1.0) - col, dyn_s.fill * dyn_op);
            col = mix(col, ac_col, dyn_s.outline * dyn_op * 0.55);
        } else {
            col = mix(col, ac_col, max(dyn_s.fill * 0.85, dyn_s.outline) * dyn_op);
        }
    }

    // 11. Crisp white-noise grunge (exact texel-locked white noise + grit — zero bilinear smudge or blotches!)
    let grunge_amt = u.t2.z;
    if grunge_amt > 0.01 {
        let g_step = max(1.0, round(u.t2.w * 1.4));
        let gp = (vec2<i32>(floor((in.pos.xy + vec2<f32>(seed_v * 37.0, seed_v * 73.0)) / g_step))) & vec2<i32>(511);
        let gp_fine = (vec2<i32>(in.pos.xy) + vec2<i32>(i32(seed_v * 19.0), i32(seed_v * 53.0))) & vec2<i32>(511);
        let wn_c = textureLoad(tex_noise, gp, 0).b - 0.5;
        let wn_f = textureLoad(tex_noise, gp_fine, 0).a - 0.5;
        // High-contrast photocopy / risograph white-noise grit
        let grit = wn_c * 0.14 + wn_f * 0.06;
        let dust = (step(0.478, wn_c) - step(0.478, -wn_c)) * 0.10;
        col = col + vec3<f32>((grit + dust) * grunge_amt);
    }

    // 12. Subtle corner real-world telemetry micro-bars (optional HUD)
    if u.opt2.w > 0.5 {
        let h_px = vec2<f32>(uv0.x * res.x, (1.0 - uv0.y) * res.y);
        let bar_x0 = 42.0;
        let bar_w = 128.0;
        let bx = (h_px.x - bar_x0) / bar_w;
        if bx >= 0.0 && bx <= 1.0 {
            let b_cpu = step(abs(h_px.y - 46.0), 1.5) * step(bx, u.world.x);
            let b_ram = step(abs(h_px.y - 38.0), 1.5) * step(bx, u.world.y);
            let b_sol = step(abs(h_px.y - 30.0), 1.5) * step(bx, u.world.w);
            let track = step(abs(h_px.y - 46.0), 1.0) + step(abs(h_px.y - 38.0), 1.0) + step(abs(h_px.y - 30.0), 1.0);
            col = mix(col, sc_col, clamp(track, 0.0, 1.0) * 0.22);
            col = mix(col, ac_col, clamp(b_cpu + b_ram + b_sol * 0.7, 0.0, 1.0) * 0.82);
        }
    }

    // 13. Soft phosphor / accent bloom approximation
    let bloom = u.opt2.y;
    if bloom > 0.01 {
        let ac_sim = max(0.0, dot(col, ac_col) / max(dot(ac_col, ac_col), 0.05));
        let glow_env = pow(clamp(raw_field, 0.0, 1.0), 2.8) * frame_mask;
        col = col + ac_col * (glow_env * 0.14 + max(0.0, ac_sim - 0.65) * 0.12) * bloom;
    }

    // 14. Chromatic aberration & Vignette (skipped cleanly when disabled!)
    let ca_opt = u.opt0.z;
    let vig_opt = u.opt0.w;
    if ca_opt > 0.005 || vig_opt > 0.005 {
        let edge_d = length((uv0 - 0.5) * 1.45);
        if ca_opt > 0.005 {
            let ca = (0.0022 * edge_d * edge_d + g_env * 0.006) * ca_opt;
            if ca > 0.0002 {
                let luma_c = dot(col, LUMA);
                let shift_mask = smoothstep(0.04, 0.26, abs(fr.border_mask) + abs(edge_band) + abs(contour) + abs(glitch_dx) * 8.0);
                let fr_col = vec3<f32>(ac_col.r, col.g, sc_col.b);
                col = mix(col, mix(col, fr_col, 0.45) + vec3<f32>(ca * 14.0 * luma_c, 0.0, -ca * 10.0 * luma_c), shift_mask * clamp(ca * 32.0, 0.0, 0.75));
            }
        }
        if vig_opt > 0.005 {
            let v_str = clamp(vig_opt, 0.0, 2.0);
            let edge_fade = smoothstep(0.01, 0.04, min(uv0.x, 1.0 - uv0.x));
            let inner_r = mix(0.45, 0.14, clamp(v_str - 1.0, 0.0, 1.0));
            let outer_r = mix(1.25, 0.88, clamp(v_str * 0.5, 0.0, 1.0));
            let fall = smoothstep(inner_r, outer_r, edge_d);
            let darken = clamp(fall * mix(0.0, 0.96, clamp(v_str * 0.5, 0.0, 1.0)) * (1.0 + 0.35 * max(v_str - 1.0, 0.0)), 0.0, 0.98);
            let vig = (1.0 - darken) * (0.85 + 0.15 * edge_fade);
            col = col * vig;
        }
    }

    // 15. Scanlines & 24fps Film Grain (skipped when 0!)
    let scan = u.opt1.x;
    if scan > 0.01 {
        let sl = 0.5 + 0.5 * sin(in.pos.y * 1.5708);
        col = col * (1.0 - sl * scan * 0.28);
    }
    let grain_amt = u.opt1.y;
    if grain_amt > 0.01 {
        let gstep = floor(t * 24.0);
        let goff = vec2<f32>(h11(gstep) * 251.0, h11(gstep + 4.3) * 251.0);
        let gn = nsample((in.pos.xy + goff) / 512.0).a - 0.5;
        col = col + vec3<f32>(gn * 0.055 * grain_amt);
    }

    // Clean mask for any pixel that fell outside distorted lens frame
    if abs(u.opt0.y) > 0.001 {
        let in_lens = step(0.0, uv0.x) * step(uv0.x, 1.0) * step(0.0, uv0.y) * step(uv0.y, 1.0);
        col = mix(bg_base * 0.6, col, in_lens);
    }

    // 15b. Full-screen desktop-switch FX — 4 distinct styles (0 cost when idle!)
    if u.chev0.x >= 0.0 && u.chev0.x < 1.0 && u.chev0.z > 0.004 {
        let cp = clamp(u.chev0.x, 0.0, 1.0);
        let cdir = select(-1.0, 1.0, u.chev0.y >= 0.0);
        let cop = u.chev0.z;
        let ch_scale = u.chev0.w;
        let c_trails = u.chev1.x;
        let c_style = u.chev1.y;
        let c_cmode = u.chev1.z;
        let c_thick = u.chev1.w;
        let c_anim = u.mask0.w;

        let base_col = select(
            select(
                select(ac_col, fg_col, c_cmode > 0.5 && c_cmode < 1.5),
                sc_col,
                c_cmode > 1.5 && c_cmode < 2.5,
            ),
            mix(ac_col, fg_col, 0.45),
            c_cmode > 2.5,
        );

        let asp = u.time_res.y;
        let p_c = vec2<f32>((in.uv.x - 0.5) * asp, in.uv.y - 0.5);
        let fade_io = smoothstep(0.0, 0.16, cp) * (1.0 - smoothstep(0.76, 1.0, cp));
        var fx_cov = 0.0;

        if c_anim < 0.5 {
            // 0: Kinetic Stacked Chevrons
            let hh = 0.5 * ch_scale;
            let tip = hh * 0.82;
            let head_w = hh * 0.72 * c_thick;
            let tail_w = hh * 0.28 * c_thick;
            let gap = hh * 0.22;
            let step_c = tail_w + gap;

            let slide = cp * (1.22 - 0.22 * cp);
            let span = asp + head_w + tip + step_c * c_trails + hh * 0.55;
            let x0 = select(0.5 * asp + head_w + tip * 0.4, -0.5 * asp - head_w - tip * 0.4, cdir > 0.0);
            let head_back = x0 + cdir * (slide * span);
            let fade_out = select(1.0, clamp((1.0 - cp) / 0.22, 0.0, 1.0), cp > 0.78);
            let aa = 2.0 / max(u.time_res.w, 1.0);

            let lx_h = (p_c.x - head_back) * cdir;
            let ly_h = abs(p_c.y);
            let sx_h = tip * max(1.0 - ly_h / max(hh, 0.001), 0.0);
            let sd_h = max(abs(lx_h - sx_h - head_w * 0.5) - head_w * 0.5, ly_h - hh);
            let head_a = select(1.0, clamp(cp / 0.08, 0.2, 1.0), cp < 0.08) * select(1.0, clamp((1.0 - cp) / 0.14, 0.0, 1.0), cp > 0.86);
            let mask_h = select(
                select(
                    1.0 - smoothstep(0.0, aa * 1.5, sd_h),
                    1.0 - smoothstep(0.003, 0.009, abs(sd_h)),
                    c_style > 1.5 && c_style < 2.5,
                ),
                clamp(1.0 - smoothstep(0.0, aa * 1.5, sd_h) + exp(-max(sd_h, 0.0) * 18.0) * 0.55, 0.0, 1.0),
                c_style > 2.5,
            );
            fx_cov = max(fx_cov, mask_h * head_a);

            for (var i = 0; i < 4; i = i + 1) {
                let fi = f32(i);
                if fi < c_trails {
                    let reveal_t = 0.08 + fi * 0.11;
                    let ta = clamp((cp - reveal_t) / 0.11, 0.0, 1.0) * (0.86 - fi * 0.18) * fade_out;
                    if ta > 0.005 {
                        let xb = head_back - cdir * (step_c * (fi + 1.0));
                        let lx_t = (p_c.x - xb) * cdir;
                        let sd_t = max(abs(lx_t - sx_h - tail_w * 0.5) - tail_w * 0.5, ly_h - hh);
                        let mt = select(
                            select(
                                1.0 - smoothstep(0.0, aa * 1.5, sd_t),
                                1.0 - smoothstep(0.002, 0.007, abs(sd_t)),
                                c_style > 1.5 && c_style < 2.5,
                            ),
                            clamp(1.0 - smoothstep(0.0, aa * 1.5, sd_t) + exp(-max(sd_t, 0.0) * 20.0) * 0.42, 0.0, 1.0),
                            c_style > 2.5,
                        );
                        fx_cov = max(fx_cov, mt * ta);
                    }
                }
            }
            if c_style > 0.5 && c_style < 1.5 && fx_cov > 0.005 {
                let dot_p = eval_screentone(in.pos.xy, 0.72, 1.0, 1.15);
                fx_cov = fx_cov * (0.28 + 0.72 * dot_p);
            }
        } else if c_anim < 1.5 {
            // 1: Organic Liquid Wave — viscous domain-warped metaball surge sweeping across
            let sx = mix(-0.72, 0.72, cp) * cdir * asp;
            let warp1 = sin(p_c.y * 5.6 + cp * 6.5 * cdir) * 0.11 * ch_scale;
            let warp2 = cos(p_c.y * 11.4 - cp * 9.0 * cdir + p_c.x * 2.2) * 0.045 * ch_scale;
            let band_w = (0.14 + 0.24 * c_thick) * ch_scale * (0.7 + 0.3 * sin(cp * PI));
            let d_wave = abs(p_c.x - sx - warp1 - warp2) - band_w * 0.5;
            let main_b = select(
                1.0 - smoothstep(-0.02, 0.02, d_wave),
                1.0 - smoothstep(0.004, 0.016, abs(d_wave)),
                c_style > 1.5 && c_style < 2.5,
            );
            fx_cov = max(fx_cov, main_b * fade_io);
            // Trailing viscous droplets / secondary lobes
            let cnt = min(u32(c_trails), 4u);
            for (var i = 0u; i < 4u; i = i + 1u) {
                if i < cnt {
                    let fi = f32(i) + 1.0;
                    let tx = sx - cdir * (band_w * 0.65 + fi * 0.13);
                    let ty = sin(fi * 2.1 + cp * 4.5) * 0.26 * ch_scale;
                    let rad = (0.11 - fi * 0.015) * ch_scale * (0.65 + 0.35 * c_thick);
                    let db = length(p_c - vec2<f32>(tx, ty)) + sin(atan2(p_c.y - ty, p_c.x - tx) * 4.0 + cp * 7.0) * 0.018 - rad;
                    fx_cov = max(fx_cov, (1.0 - smoothstep(-0.015, 0.015, db)) * fade_io * (0.85 - fi * 0.16));
                }
            }
            if c_style > 0.5 && c_style < 1.5 && fx_cov > 0.005 {
                let dot_p = eval_screentone(in.pos.xy, clamp(fx_cov * 0.9, 0.0, 1.0), 1.0, 1.25);
                fx_cov = fx_cov * (0.25 + 0.75 * dot_p);
            }
        } else if c_anim < 2.5 {
            // 2: Dense Screentone Wave — rolling crest of bold 45° Ben-Day dots sweeping across
            let center_u = mix(-0.28, 1.28, select(1.0 - cp, cp, cdir > 0.0));
            let bend = sin(in.uv.y * PI) * 0.08 * cdir;
            let dist = abs((in.uv.x + bend) - center_u);
            let width = 0.22 + 0.28 * c_thick;
            let env = pow(clamp(1.0 - dist / max(width, 0.05), 0.0, 1.0), 1.25) * fade_io;
            if env > 0.01 {
                let cell = max(10.0 - 4.5 * c_thick, 4.0);
                let pr = rot2(0.785398) * in.pos.xy;
                let gf = fract(pr / cell) - 0.5;
                let r_dot = sqrt(clamp(env * 1.15, 0.0, 1.0)) * 0.66;
                let dot = 1.0 - smoothstep(r_dot - 0.09, r_dot + 0.09, length(gf));
                let core = smoothstep(0.68, 0.96, env) * 0.35;
                fx_cov = clamp(max(dot * smoothstep(0.02, 0.14, env), core), 0.0, 1.0);
            }
        } else if c_anim < 3.5 {
            // 3: Glitch Scan / Slice Wipe
            let sx = mix(-0.62, 0.62, cp) * cdir * asp;
            let row_h = max(0.028, 0.075 - c_thick * 0.032);
            let row_id = floor((p_c.y + 0.5) / row_h);
            let rh = h11(row_id * 17.3 + floor(cp * 8.0) * 5.7);
            let shift = (rh - 0.5) * 0.34 * ch_scale * (1.0 - cp * 0.4);
            let bw = (0.045 + 0.16 * rh * c_thick) * ch_scale;
            let band = 1.0 - smoothstep(0.0, 0.01, abs(p_c.x - sx - shift) - bw * 0.5);
            let scan_line = (1.0 - smoothstep(0.0, 0.008, abs(p_c.x - sx))) * 0.95;
            let gate = step(0.28, rh);
            fx_cov = max(band * gate, scan_line) * fade_io;
        } else {
            // 4: Displacement Wave crest highlight + subtle liquid sheen (UV already bent in step 1b!)
            // Strictly proportional to `cop` so 0% Crest opacity gives pure invisible refraction.
            let fringe = disp_crest * (0.55 * cop);
            let ca_tint = vec3<f32>(ac_col.r * 1.15, mix(base_col.g, 1.0, 0.4), sc_col.b * 1.2);
            col = col + mix(base_col, ca_tint, 0.5) * (fringe * 0.65);
            if c_style > 0.5 && c_style < 1.5 && disp_env > 0.02 {
                let dot_p = eval_screentone(in.pos.xy, clamp(disp_env * 0.85, 0.0, 1.0), 1.0, 1.2);
                fx_cov = disp_env * dot_p * 0.65;
            } else if c_style > 1.5 && c_style < 2.5 {
                fx_cov = smoothstep(0.32, 0.72, disp_crest) * 0.85;
            } else if c_style > 2.5 {
                fx_cov = (disp_crest * 0.95 + disp_env * 0.25);
            } else {
                fx_cov = disp_crest * 0.55;
            }
            // Faint specular refraction sheen across the wave envelope
            col = mix(col, col + base_col * 0.25, disp_env * 0.22 * cop);
        }

        let fx_col = select(base_col, mix(base_col, vec3<f32>(1.0), 0.18), c_style > 2.5);
        col = mix(col, fx_col, clamp(fx_cov * cop, 0.0, 1.0));
    }

    // 16. Color grading (skips identity operations!)
    col = max(col, vec3<f32>(0.0));
    if abs(u.grade.x) > 0.001 {
        col = max(hue_rotate(col, u.grade.x), vec3<f32>(0.0));
    }
    if abs(u.grade.y - 1.0) > 0.001 {
        let l_g = dot(col, LUMA);
        col = mix(vec3<f32>(l_g), col, u.grade.y);
    }
    if abs(u.grade.z - 1.0) > 0.001 || abs(u.grade.w - 1.0) > 0.001 {
        col = ((col - 0.5) * u.grade.z + 0.5) * u.grade.w;
    }
    if u.opt0.x > 0.5 {
        col = vec3<f32>(1.0) - clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
