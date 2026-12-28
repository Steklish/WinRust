// Full-screen desktop-switch FX + persistent Dynamic Island push-out lens shader (HLSL SM 5.0).
// Samples the live DXGI-captured desktop (with WDA_EXCLUDEFROMCAPTURE so zero feedback loop!).

cbuffer Params : register(b0) {
    float4 time_res;   // x: progress (0..1, <0 swap idle), y: dir (+1/-1), z: width, w: height
    float4 fx0;        // x: opacity (0..1), y: scale (0.3..1.4), z: thickness (0.2..1.2), w: trails (0..4)
    float4 fx1;        // x: style (0..3), y: anim_kind (0..4), z: disp_strength (0.1..2.0), w: edge_bias (0..1)
    float4 col_base;   // rgb: resolved FX color
    float4 col_ac;     // rgb: accent color
    float4 col_sc;     // rgb: secondary color
    float4 lens0;      // xy: island center (px), zw: island half-size (px)
    float4 lens1;      // x: corner radius (px), y: expand (0..1), z: push strength (0.4..2.0), w: unused
    float4 pulse0;     // xy: graph pulse center (px), z: progress (0..1, <0 off), w: start radius (px)
};

Texture2D<float4> tex_bg : register(t0);
SamplerState samp_lin : register(s0);

static const float PI = 3.14159265;

struct VsOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VsOut vs_main(uint idx : SV_VertexID) {
    float2 p[3] = {
        float2(-1.0, -3.0),
        float2(-1.0,  1.0),
        float2( 3.0,  1.0)
    };
    VsOut o;
    o.pos = float4(p[idx], 0.0, 1.0);
    o.uv = float2((p[idx].x + 1.0) * 0.5, (1.0 - p[idx].y) * 0.5);
    return o;
}

float h11(float n) {
    return frac(sin(n * 127.1 + 311.7) * 43758.5453123);
}

float2x2 rot2(float a) {
    float c = cos(a);
    float s = sin(a);
    return float2x2(c, -s, s, c);
}

float eval_screentone(float2 px, float density, float scale) {
    float cell = max(11.0 / max(scale, 0.25), 4.0);
    float2 pr = mul(rot2(0.785398), px);
    float2 gf = frac(pr / cell) - 0.5;
    float r = sqrt(saturate(density)) * 0.56;
    return 1.0 - smoothstep(r - 0.12, r + 0.12, length(gf));
}

float4 ps_main(VsOut inp) : SV_TARGET {
    float cp = time_res.x;
    float cdir = (time_res.y >= 0.0) ? 1.0 : -1.0;
    float res_x = max(time_res.z, 1.0);
    float res_y = max(time_res.w, 1.0);
    float asp = res_x / res_y;

    float cop = saturate(fx0.x);
    float ch_scale = fx0.y;
    float c_thick = fx0.z;
    float c_trails = fx0.w;

    float c_style = fx1.x;
    float c_anim = fx1.y;
    float dstr = clamp(fx1.z, 0.1, 2.0);

    float2 sample_uv = inp.uv;
    float fx_cov = 0.0;
    float3 add_glow = float3(0.0, 0.0, 0.0);
    float chroma_dx = 0.0;
    float2 chroma_dir = float2(1.0, 0.0);

    // 1. Persistent Dynamic Island frozen pulse wave (expands out with the island and holds frozen until minimized!)
    if (lens1.y > 0.004) {
        float l_exp = saturate(lens1.y);
        float l_str = clamp(lens1.z, 0.4, 2.0);
        float2 p_px = sample_uv * float2(res_x, res_y);
        float2 qc = p_px - lens0.xy;
        float r_c = min(lens1.x, min(lens0.z, lens0.w));
        float2 b = max(lens0.zw - r_c, 0.0);
        float2 q = abs(qc) - b;
        float sd = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r_c;
        // Ring travels outward from the island edge to `r_hold` and freezes right there while expanded!
        float r_hold = (62.0 + 44.0 * l_str) * l_exp;
        float band_w = 36.0 + 22.0 * l_str;
        float field_r = r_hold + band_w * 3.2;
        if (sd < field_r) {
            float d_out = max(sd, 0.0);
            float norm_l = (d_out - r_hold) / max(band_w, 1.0);
            float gauss_l = exp(-norm_l * norm_l * 0.5);
            float env_l = smoothstep(0.0, 0.22, l_exp) * gauss_l;
            float2 g_out = (length(max(q, 0.0)) > 0.001)
                ? normalize(max(q, 0.0))
                : ((q.x > q.y) ? float2(1.0, 0.0) : float2(0.0, 1.0));
            float2 n_dir = g_out * float2((qc.x < 0.0) ? -1.0 : 1.0, (qc.y < 0.0) ? -1.0 : 1.0);
            // Frozen circular/rounded-box pulse crest pushing outward with gentle inner compression!
            float wave_px = sin(norm_l * 2.55) * env_l * (34.0 * l_str * l_exp);
            float2 displaced = p_px - n_dir * wave_px;
            sample_uv = clamp(displaced / float2(res_x, res_y), float2(0.0, 0.0), float2(1.0, 1.0));
            float crest_l = exp(-norm_l * norm_l * 3.8) * l_exp;
            add_glow += lerp(col_base.rgb, float3(1.0, 1.0, 1.0), 0.25) * (crest_l * 0.12);
            float rim_cd = crest_l * 0.0024 * l_str;
            if (rim_cd > chroma_dx) {
                chroma_dx = rim_cd;
                chroma_dir = n_dir;
            }
        }
    }

    // 2. Single expanding radial pulse wave from underneath the Graph Search seed blob
    if (pulse0.z >= 0.0 && pulse0.z < 1.0) {
        float pp = saturate(pulse0.z);
        float ease = 1.0 - pow(1.0 - pp, 2.4);
        float max_r = length(float2(res_x, res_y)) * 0.62;
        float r_wave = lerp(pulse0.w * 0.72, max_r, ease);
        float2 pv = sample_uv * float2(res_x, res_y) - pulse0.xy;
        float dist_p = length(pv);
        float band_w = 56.0 + 48.0 * ease;
        float norm_p = (dist_p - r_wave) / max(band_w, 1.0);
        float gauss_p = exp(-norm_p * norm_p * 0.5);
        float env_p = smoothstep(0.0, 0.09, pp) * (1.0 - smoothstep(0.55, 1.0, pp));
        float2 r_dir = (dist_p > 0.5) ? (pv / dist_p) : float2(1.0, 0.0);
        float wave_px = sin(norm_p * 2.5) * gauss_p * (34.0 * env_p);
        sample_uv = clamp(sample_uv - r_dir * (wave_px / float2(res_x, res_y)), float2(0.0, 0.0), float2(1.0, 1.0));
        float crest_p = exp(-norm_p * norm_p * 3.8) * env_p;
        add_glow += lerp(col_base.rgb, float3(1.0, 1.0, 1.0), 0.25) * (crest_p * 0.14);
        float p_cd = crest_p * 0.0028;
        if (p_cd > chroma_dx) {
            chroma_dx = p_cd;
            chroma_dir = r_dir;
        }
    }

    // 3. Transient Desktop-Switch FX (skipped completely when cp < 0!)
    if (cp >= 0.0 && cp < 1.0) {
        float cp_c = saturate(cp);
        float fade_io = smoothstep(0.0, 0.16, cp_c) * (1.0 - smoothstep(0.76, 1.0, cp_c));
        float2 p_c = float2((inp.uv.x - 0.5) * asp, inp.uv.y - 0.5);

        if (c_anim < 0.5 && cop > 0.001) {
            // 0: Stacked Chevrons
            float hh = 0.5 * ch_scale;
            float tip = hh * 0.82;
            float head_w = hh * 0.72 * c_thick;
            float tail_w = hh * 0.28 * c_thick;
            float gap = hh * 0.22;
            float step_c = tail_w + gap;

            float slide = cp_c * (1.22 - 0.22 * cp_c);
            float span = asp + head_w + tip + step_c * c_trails + hh * 0.55;
            float x0 = (cdir > 0.0) ? (-0.5 * asp - head_w - tip * 0.4) : (0.5 * asp + head_w + tip * 0.4);
            float head_back = x0 + cdir * (slide * span);
            float fade_out = (cp_c > 0.78) ? saturate((1.0 - cp_c) / 0.22) : 1.0;
            float aa = 2.0 / res_y;

            float lx_h = (p_c.x - head_back) * cdir;
            float ly_h = abs(p_c.y);
            float sx_h = tip * max(1.0 - ly_h / max(hh, 0.001), 0.0);
            float sd_h = max(abs(lx_h - sx_h - head_w * 0.5) - head_w * 0.5, ly_h - hh);
            float head_a = ((cp_c < 0.08) ? clamp(cp_c / 0.08, 0.2, 1.0) : 1.0)
                         * ((cp_c > 0.86) ? saturate((1.0 - cp_c) / 0.14) : 1.0);
            float mask_h = (c_style > 2.5)
                ? saturate(1.0 - smoothstep(0.0, aa * 1.5, sd_h) + exp(-max(sd_h, 0.0) * 18.0) * 0.55)
                : ((c_style > 1.5)
                    ? (1.0 - smoothstep(0.003, 0.009, abs(sd_h)))
                    : (1.0 - smoothstep(0.0, aa * 1.5, sd_h)));
            fx_cov = max(fx_cov, mask_h * head_a);

            [unroll]
            for (int i = 0; i < 4; i++) {
                float fi = (float)i;
                if (fi < c_trails) {
                    float rev = 0.08 + fi * 0.11;
                    float ta = saturate((cp_c - rev) / 0.11) * (0.86 - fi * 0.18) * fade_out;
                    if (ta > 0.005) {
                        float xb = head_back - cdir * (step_c * (fi + 1.0));
                        float lx_t = (p_c.x - xb) * cdir;
                        float sd_t = max(abs(lx_t - sx_h - tail_w * 0.5) - tail_w * 0.5, ly_h - hh);
                        float mt = (c_style > 2.5)
                            ? saturate(1.0 - smoothstep(0.0, aa * 1.5, sd_t) + exp(-max(sd_t, 0.0) * 20.0) * 0.42)
                            : ((c_style > 1.5)
                                ? (1.0 - smoothstep(0.002, 0.007, abs(sd_t)))
                                : (1.0 - smoothstep(0.0, aa * 1.5, sd_t)));
                        fx_cov = max(fx_cov, mt * ta);
                    }
                }
            }
            if (c_style > 0.5 && c_style < 1.5 && fx_cov > 0.005) {
                fx_cov *= (0.28 + 0.72 * eval_screentone(inp.pos.xy, 0.72, 1.15));
            }
        } else if (c_anim < 1.5 && cop > 0.001) {
            // 1: Organic Liquid Wave
            float sx = lerp(-0.72, 0.72, cp_c) * cdir * asp;
            float warp1 = sin(p_c.y * 5.6 + cp_c * 6.5 * cdir) * 0.11 * ch_scale;
            float warp2 = cos(p_c.y * 11.4 - cp_c * 9.0 * cdir + p_c.x * 2.2) * 0.045 * ch_scale;
            float band_w = (0.14 + 0.24 * c_thick) * ch_scale * (0.7 + 0.3 * sin(cp_c * PI));
            float d_wave = abs(p_c.x - sx - warp1 - warp2) - band_w * 0.5;
            float main_b = (c_style > 1.5 && c_style < 2.5)
                ? (1.0 - smoothstep(0.004, 0.016, abs(d_wave)))
                : (1.0 - smoothstep(-0.02, 0.02, d_wave));
            fx_cov = max(fx_cov, main_b * fade_io);

            uint cnt = min((uint)c_trails, 4u);
            [unroll]
            for (uint i = 0u; i < 4u; i++) {
                if (i < cnt) {
                    float fi = (float)i + 1.0;
                    float tx = sx - cdir * (band_w * 0.65 + fi * 0.13);
                    float ty = sin(fi * 2.1 + cp_c * 4.5) * 0.26 * ch_scale;
                    float rad = (0.11 - fi * 0.015) * ch_scale * (0.65 + 0.35 * c_thick);
                    float ang = atan2(p_c.y - ty, p_c.x - tx);
                    float db = length(p_c - float2(tx, ty)) + sin(ang * 4.0 + cp_c * 7.0) * 0.018 - rad;
                    fx_cov = max(fx_cov, (1.0 - smoothstep(-0.015, 0.015, db)) * fade_io * (0.85 - fi * 0.16));
                }
            }
            if (c_style > 0.5 && c_style < 1.5 && fx_cov > 0.005) {
                fx_cov *= (0.25 + 0.75 * eval_screentone(inp.pos.xy, saturate(fx_cov * 0.9), 1.25));
            }
        } else if (c_anim < 2.5 && cop > 0.001) {
            // 2: Dense Screentone Wave
            float center_u = lerp(-0.28, 1.28, (cdir > 0.0) ? cp_c : (1.0 - cp_c));
            float bend = sin(inp.uv.y * PI) * 0.08 * cdir;
            float dist = abs((inp.uv.x + bend) - center_u);
            float width = 0.22 + 0.28 * c_thick;
            float env = pow(saturate(1.0 - dist / max(width, 0.05)), 1.25) * fade_io;
            if (env > 0.01) {
                float cell = max(10.0 - 4.5 * c_thick, 4.0);
                float2 pr = mul(rot2(0.785398), inp.pos.xy);
                float2 gf = frac(pr / cell) - 0.5;
                float r_dot = sqrt(saturate(env * 1.15)) * 0.66;
                float dot_m = 1.0 - smoothstep(r_dot - 0.09, r_dot + 0.09, length(gf));
                float core = smoothstep(0.68, 0.96, env) * 0.35;
                fx_cov = saturate(max(dot_m * smoothstep(0.02, 0.14, env), core));
            }
        } else if (c_anim >= 2.5 && c_anim < 3.5) {
            // 3: Glitch Slice — tears ACTUAL window pixels along horizontal strips!
            float sx = lerp(-0.62, 0.62, cp_c) * cdir * asp;
            float row_h = max(0.028, 0.075 - c_thick * 0.032);
            float row_id = floor((p_c.y + 0.5) / row_h);
            float rh = h11(row_id * 17.3 + floor(cp_c * 8.0) * 5.7);
            float shift = (rh - 0.5) * 0.34 * ch_scale * (1.0 - cp_c * 0.4);
            float bw = (0.045 + 0.16 * rh * c_thick) * ch_scale;
            float band = 1.0 - smoothstep(0.0, 0.01, abs(p_c.x - sx - shift) - bw * 0.5);
            float scan_line = (1.0 - smoothstep(0.0, 0.008, abs(p_c.x - sx))) * 0.95;
            float gate = step(0.28, rh);
            float tear_m = band * gate * fade_io;
            sample_uv.x = saturate(sample_uv.x + (rh - 0.5) * 0.09 * dstr * tear_m * cdir);
            if (0.008 * dstr * tear_m * cop > chroma_dx) {
                chroma_dx = 0.008 * dstr * tear_m * cop;
                chroma_dir = float2(1.0, 0.0);
            }
            fx_cov = max(band * gate, scan_line) * fade_io;
        } else if (c_anim >= 3.5) {
            // 4: Displacement Wave — calm in center (both H & V), strong near edges!
            float dfade = smoothstep(0.0, 0.14, cp_c) * (1.0 - smoothstep(0.76, 1.0, cp_c));
            float front_u = lerp(-0.18, 1.18, (cdir > 0.0) ? cp_c : (1.0 - cp_c));
            float bend = sin(inp.uv.y * PI) * 0.065 * cdir + sin(inp.uv.y * 13.0 + cp_c * 9.0 * cdir) * 0.012;
            float dist = inp.uv.x - (front_u + bend);
            float width = (0.048 + 0.082 * c_thick) * (0.72 + 0.28 * ch_scale);
            float norm_d = dist / max(width, 0.01);
            float gauss = exp(-norm_d * norm_d * 0.5);

            float disp_env = gauss * dfade;
            float ripple = sin(norm_d * 2.9) * gauss;
            uint trails_n = min((uint)c_trails, 4u);
            [unroll]
            for (uint i = 0u; i < 4u; i++) {
                if (i < trails_n) {
                    float fi = (float)i + 1.0;
                    float td = (inp.uv.x - (front_u + bend - cdir * fi * width * 1.45)) / max(width * 0.72, 0.01);
                    float tg = exp(-td * td * 0.5) * (0.48 / (fi * 0.85 + 0.5));
                    ripple += sin(td * 2.6) * tg;
                    disp_env = max(disp_env, tg * dfade);
                }
            }
            // Edge-weighted amplitude controlled by fx1.w (0 = uniform, 0.84 = calm center/strong edges, 1 = frozen center)
            float eb = saturate(fx1.w);
            float dx_c = abs(inp.uv.x - 0.5) * 2.0;
            float dy_c = abs(inp.uv.y - 0.5) * 2.0;
            float ex = dx_c * dx_c;
            float ey = dy_c * dy_c;
            float ew_raw = 1.12 * max(ex, ey) + 0.42 * (ex * ey);
            float edge_w = lerp(1.0, ew_raw, eb);

            float amp = 0.068 * dstr * (0.68 + 0.32 * ch_scale) * dfade * edge_w;
            float disp_x = (ripple * 0.78 - norm_d * gauss * 0.32) * amp * cdir;
            float disp_y = (cos(inp.uv.y * 9.5 + cp_c * 7.0 * cdir) * gauss + sin(norm_d * 2.1) * gauss * 0.4) * amp * 0.42;
            sample_uv = clamp(sample_uv + float2(disp_x, disp_y), float2(0.0, 0.0), float2(1.0, 1.0));

            float ew_env = lerp(1.0, lerp(0.24, 1.15, saturate(ew_raw)), eb);
            disp_env *= ew_env;
            float disp_crest = exp(-norm_d * norm_d * 4.5) * dfade * ew_env;
            // Strictly proportional to `cop` so 0% Crest opacity gives pure invisible refraction!
            float cd = disp_crest * 0.0045 * dstr * cop;
            if (cd > chroma_dx) {
                chroma_dx = cd;
                chroma_dir = float2(1.0, 0.0);
            }
            float3 ca_tint = float3(col_ac.r * 1.15, lerp(col_base.g, 1.0, 0.4), col_sc.b * 1.2);
            add_glow = lerp(col_base.rgb, ca_tint, 0.5) * (disp_crest * 0.55 * cop);

            if (c_style > 0.5 && c_style < 1.5 && disp_env > 0.02) {
                fx_cov = disp_env * eval_screentone(inp.pos.xy, saturate(disp_env * 0.85), 1.2) * 0.65;
            } else if (c_style > 1.5 && c_style < 2.5) {
                fx_cov = smoothstep(0.32, 0.72, disp_crest) * 0.85;
            } else if (c_style > 2.5) {
                fx_cov = disp_crest * 0.95 + disp_env * 0.25;
            } else {
                fx_cov = disp_crest * 0.55;
            }
            add_glow += col_base.rgb * (disp_env * 0.16 * cop);
        }
    }

    float3 col;
    if (chroma_dx > 0.0002) {
        float2 off = chroma_dir * chroma_dx;
        float2 uv_r = saturate(sample_uv + off);
        float2 uv_b = saturate(sample_uv - off);
        col.r = tex_bg.Sample(samp_lin, uv_r).r;
        col.g = tex_bg.Sample(samp_lin, sample_uv).g;
        col.b = tex_bg.Sample(samp_lin, uv_b).b;
    } else {
        col = tex_bg.Sample(samp_lin, sample_uv).rgb;
    }

    col += add_glow;
    float3 fx_col = (c_style > 2.5) ? lerp(col_base.rgb, float3(1.0, 1.0, 1.0), 0.18) : col_base.rgb;
    col = lerp(col, fx_col, saturate(fx_cov * cop));
    return float4(saturate(col), 1.0);
}
