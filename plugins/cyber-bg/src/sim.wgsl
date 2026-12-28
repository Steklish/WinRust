// cyber-bg v3: Ultra-fast stateful ping-pong GPU simulation solver (256x144 Rgba16Float = 0.58 MB VRAM!).
// Modes (u.p0.x):
//   0 = Gray-Scott Reaction-Diffusion (U in R, V in G, smoothed trail in B)
//   1 = 2D Damped Wave Equation PDE   (h in R, prev_h in G, energy/caustic in B)
//   2 = 16-State Cyclic Cellular Automaton (state/16 in R, flash age in G, boundary in B)

struct SimU {
    // x: mode (0/1/2), y: time (s), z: speed, w: seed
    p0: vec4<f32>,
    // x: cursor_u (0..1), y: cursor_v (0..1), z: cursor_force (-1..1), w: cpu_load (0..1)
    p1: vec4<f32>,
    // x: tex_w, y: tex_h, z: reset_flag (1 = reseed), w: gs_feed (0.014..0.070)
    p2: vec4<f32>,
    // x: gs_kill (0.045..0.070), y: wave_damp (0.9..0.998), z: wave_drop (0..1), w: ca_states (4..16)
    p3: vec4<f32>,
    // x: ca_thresh (1..4), y-w: reserved
    p4: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: SimU;
@group(0) @binding(1) var prev_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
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
    return out;
}

fn h21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453123);
}

fn ld(c: vec2<i32>, sz: vec2<i32>) -> vec4<f32> {
    let w = vec2<i32>((c.x + sz.x) % sz.x, (c.y + sz.y) % sz.y);
    return textureLoad(prev_tex, w, 0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sz = vec2<i32>(i32(u.p2.x), i32(u.p2.y));
    let c = vec2<i32>(i32(in.pos.x), i32(in.pos.y));
    let uv = (vec2<f32>(c) + 0.5) / vec2<f32>(sz);
    let mode = u.p0.x;
    let t = u.p0.y;
    let speed = clamp(u.p0.z, 0.0, 2.0);
    let seed = u.p0.w;
    let muv = u.p1.xy;
    let mforce = abs(u.p1.z);
    let cpu = u.p1.w;
    let reset = u.p2.z > 0.5;
    let gs_f = u.p2.w;
    let gs_k = u.p3.x;
    let wave_damp = u.p3.y;
    let wave_drop = u.p3.z;
    let ca_states = max(u.p3.w, 4.0);
    let ca_thresh = i32(max(u.p4.x, 1.0));

    if mode < 0.5 {
        // ---- 0: GRAY-SCOTT REACTION-DIFFUSION ----
        if reset {
            var v = 0.0;
            // Seed organic cluster blobs across the plane (guaranteed rich Turing mitosis!)
            for (var i = 0; i < 14; i = i + 1) {
                let fi = f32(i);
                let px = h21(vec2<f32>(fi * 1.7 + seed, 3.1));
                let py = h21(vec2<f32>(fi * 2.9, seed + 5.7));
                let r = 0.030 + 0.025 * h21(vec2<f32>(fi, seed * 0.7));
                let d = length((uv - vec2<f32>(px, py)) * vec2<f32>(1.77, 1.0));
                if d < r {
                    v = 0.92;
                }
            }
            return vec4<f32>(1.0 - v * 0.5, v, v, 1.0);
        }
        let me = ld(c, sz);
        // 9-point isotropic Laplacian
        let lap =
            ld(c + vec2<i32>(-1, 0), sz).rg * 0.20 +
            ld(c + vec2<i32>( 1, 0), sz).rg * 0.20 +
            ld(c + vec2<i32>( 0,-1), sz).rg * 0.20 +
            ld(c + vec2<i32>( 0, 1), sz).rg * 0.20 +
            ld(c + vec2<i32>(-1,-1), sz).rg * 0.05 +
            ld(c + vec2<i32>( 1,-1), sz).rg * 0.05 +
            ld(c + vec2<i32>(-1, 1), sz).rg * 0.05 +
            ld(c + vec2<i32>( 1, 1), sz).rg * 0.05 -
            me.rg;

        // Exact user-controlled Gray-Scott feed (f) & kill (k) rates!
        let f = clamp(gs_f, 0.012, 0.075) + cpu * 0.0015;
        let k = clamp(gs_k, 0.042, 0.075);
        let du = 0.21;
        let dv = 0.105;
        let uvv = me.r * me.g * me.g;
        let dt = 0.95;
        var nu = me.r + (du * lap.r - uvv + f * (1.0 - me.r)) * dt;
        var nv = me.g + (dv * lap.g + uvv - (f + k) * me.g) * dt;

        // Cursor brush gently injects chemical V
        let md = length((uv - muv) * vec2<f32>(1.77, 1.0));
        if mforce > 0.05 && md < 0.055 {
            nv = max(nv, 0.55 * mforce);
        }
        // Periodic tiny micro-seed so field never dies
        let drop_p = vec2<f32>(h21(vec2<f32>(floor(t * 0.35), seed)), h21(vec2<f32>(seed, floor(t * 0.35) + 4.0)));
        if fract(t * 0.35) < 0.04 && length((uv - drop_p) * vec2<f32>(1.77, 1.0)) < 0.025 {
            nv = max(nv, 0.85);
        }

        let trail = max(nv, me.b * 0.985);
        return vec4<f32>(clamp(nu, 0.0, 1.0), clamp(nv, 0.0, 1.0), clamp(trail, 0.0, 1.0), 1.0);
    } else if mode < 1.5 {
        // ---- 1: 2D DAMPED WAVE EQUATION PDE ----
        if reset {
            var h = 0.0;
            for (var i = 0; i < 6; i = i + 1) {
                let fi = f32(i);
                let px = h21(vec2<f32>(fi * 3.1 + seed, 1.7));
                let py = h21(vec2<f32>(fi * 1.9, seed + 8.3));
                let d = length((uv - vec2<f32>(px, py)) * vec2<f32>(1.77, 1.0));
                h = h + exp(-d * d * 420.0) * 0.85;
            }
            return vec4<f32>(h, h * 0.85, abs(h), 1.0);
        }
        let me = ld(c, sz);
        let h_cur = me.r;
        let h_prv = me.g;
        let avg = (
            ld(c + vec2<i32>(-1, 0), sz).r +
            ld(c + vec2<i32>( 1, 0), sz).r +
            ld(c + vec2<i32>( 0,-1), sz).r +
            ld(c + vec2<i32>( 0, 1), sz).r
        ) * 0.25;
        let damp = clamp(wave_damp, 0.88, 0.999);
        var h_nxt = (avg * 2.0 - h_prv) * damp;

        // Cursor spawns smooth expanding wave ripples
        let md = length((uv - muv) * vec2<f32>(1.77, 1.0));
        if mforce > 0.05 && md < 0.032 {
            h_nxt = h_nxt + sin(t * 9.0) * 0.14 * mforce * (1.0 - md / 0.032);
        }
        // Ambient raindrops controlled by wave_drop + subtle CPU activity
        let tick = floor(t * (0.8 + speed * 0.9 + cpu * 1.4));
        if wave_drop > 0.02 && h21(vec2<f32>(tick, seed)) > (1.0 - wave_drop * 0.88) {
            let dp = vec2<f32>(h21(vec2<f32>(tick * 1.3, seed + 2.0)), h21(vec2<f32>(seed + 7.0, tick * 2.1)));
            let dd = length((uv - dp) * vec2<f32>(1.77, 1.0));
            if dd < 0.022 {
                h_nxt = h_nxt + (1.0 - dd / 0.022) * 0.48;
            }
        }
        let energy = mix(me.b * 0.96, abs(h_nxt - h_cur) * 6.0 + abs(h_nxt) * 0.55, 0.35);
        return vec4<f32>(clamp(h_nxt, -1.5, 1.5), clamp(h_cur, -1.5, 1.5), clamp(energy, 0.0, 1.5), 1.0);
    } else {
        // ---- 2: 16-STATE CYCLIC CELLULAR AUTOMATON (DEMON SPIRALS) ----
        let n_states = ca_states;
        if reset {
            let st = floor(h21(vec2<f32>(c) + vec2<f32>(seed * 3.7, seed * 7.1)) * n_states);
            return vec4<f32>(st / n_states, 0.0, 0.0, 1.0);
        }
        let me = ld(c, sz);
        let cur_i = i32(round(me.r * n_states)) % i32(n_states);
        let nxt_i = (cur_i + 1) % i32(n_states);
        // Count Moore neighbors in state (cur + 1) mod N
        var hits = 0;
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                if ox == 0 && oy == 0 {
                    continue;
                }
                let ni = i32(round(ld(c + vec2<i32>(ox, oy), sz).r * n_states)) % i32(n_states);
                if ni == nxt_i {
                    hits = hits + 1;
                }
            }
        }
        let thresh = ca_thresh;
        var out_s = cur_i;
        var flash = me.g * 0.86;
        if hits >= thresh {
            out_s = nxt_i;
            flash = 1.0;
        }
        // Cursor seeds a spiral swirl cluster
        let md = length((uv - muv) * vec2<f32>(1.77, 1.0));
        if mforce > 0.05 && md < 0.045 {
            out_s = i32(floor(h21(vec2<f32>(c) + vec2<f32>(t * 17.0, seed)) * n_states));
            flash = 1.0;
        }
        let edge = select(0.0, 1.0, hits > 0);
        return vec4<f32>(f32(out_s) / n_states, flash, edge, 1.0);
    }
}
