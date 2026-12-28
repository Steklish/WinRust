//! Native wgpu DX12 renderer for cyber-bg v3:
//! - Single-pass procedural primitives + screentones + ASCII + optics
//! - Ultra-fast 256x144 Rgba16Float ping-pong GPU simulation solver (0.58 MB VRAM!):
//!   Gray-Scott Reaction-Diffusion (5), 2D Wave Equation PDE (6), Cyclic Cellular Automaton (7).
//! - Prefers AMD Radeon iGPU (keeps dGPU asleep), pauses 0% behind covered windows, polls config.txt atomically.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{atlas, config::{self, Config}, img, telemetry};
use bytemuck::{Pod, Zeroable};
use raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, Win32WindowHandle,
    WindowsDisplayHandle,
};
use std::{
    num::NonZeroIsize,
    path::Path,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use wgpu::util::DeviceExt;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, CreateMutexW, OpenEventW, OpenMutexW, ResetEvent, SetEvent, WaitForSingleObject},
    },
    UI::WindowsAndMessaging::*,
};

const MUTEX_NAME: &str = "Local\\cyber-bg-single";
const STOP_EVENT: &str = "Local\\cyber-bg-stop";
const DESK_RIGHT_EVENT: &str = "Local\\cyber-bg-desk-right";
const DESK_LEFT_EVENT: &str = "Local\\cyber-bg-desk-left";
const LENS_WAKE_EVENT: &str = "Local\\winrust-island-lens-ev";
const SYNCHRONIZE: u32 = 0x0010_0000;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const SIM_W: u32 = 256;
const SIM_H: u32 = 144;

/// Signals the running `cyber-bg` daemon to immediately play the full-screen desktop-swap chevron FX.
pub fn trigger_swap_preview(right: bool) {
    unsafe {
        let ev = OpenEventW(EVENT_MODIFY_STATE, 0, wide(if right { DESK_RIGHT_EVENT } else { DESK_LEFT_EVENT }).as_ptr());
        if !ev.is_null() {
            SetEvent(ev);
            CloseHandle(ev);
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Uniforms {
    time_res: [f32; 4],
    mouse: [f32; 4],
    world: [f32; 4],
    g0: [f32; 4],
    g1: [f32; 4],
    g2: [f32; 4],
    s0: [f32; 4],
    s1: [f32; 4],
    t0: [f32; 4],
    t1: [f32; 4],
    t2: [f32; 4],
    col_bg: [f32; 4],
    col_fg: [f32; 4],
    col_ac: [f32; 4],
    col_sc: [f32; 4],
    grade: [f32; 4],
    opt0: [f32; 4],
    opt1: [f32; 4],
    opt2: [f32; 4],
    wb0: [f32; 4],
    wb1: [f32; 4],
    ex0: [f32; 4], // edge_softness, corner_style, show_ticks, show_border
    ex1: [f32; 4], // show_frame_fill, show_accent_mark, dyn_shape_type, dyn_shape_count
    ex2: [f32; 4], // dyn_shape_size, dyn_shape_speed, dyn_shape_mode, dyn_shape_rot
    ex3: [f32; 4], // dyn_shape_thick, dyn_shape_opacity, wave_refract, frame_fill_alpha
    col_frm: [f32; 4],
    col_fil: [f32; 4],
    col_mrk: [f32; 4],
    med0: [f32; 4],  // media_slot, media_opacity, media_blend, media_parallax
    chev0: [f32; 4], // progress (<0 off), dir (+1/-1), opacity, height_scale
    chev1: [f32; 4], // trails, style, color_mode, thickness
    mask0: [f32; 4], // mask_enabled, mask_invert, mask_mode, swap_fx.anim_kind
    chev2: [f32; 4], // disp_strength (0.1..2.0), edge_bias (0..1), reserved...
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct SimU {
    p0: [f32; 4], // mode, time, speed, seed
    p1: [f32; 4], // cursor_u, cursor_v, cursor_force, cpu
    p2: [f32; 4], // tex_w, tex_h, reset_flag, gs_feed
    p3: [f32; 4], // gs_kill, wave_damp, wave_drop, ca_states
    p4: [f32; 4], // ca_thresh, reserved...
}

fn hex_rgb4(c: u32) -> [f32; 4] {
    [((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0, 1.0]
}

fn pack_uniforms(cfg: &Config, w: telemetry::WorldState, t: f32, sim_phase: f32, cw: u32, ch: u32, mx: f32, my: f32, chev: Option<(f32, f32)>) -> Uniforms {
    let pct = |v: u32| v as f32 / 100.0;
    let ipct = |v: i32| v as f32 / 100.0;
    let b = |x: bool| if x { 1.0 } else { 0.0 };
    let (chev_p, chev_dir) = match chev {
        Some((p, dir)) if cfg.swap_fx.enabled => (p, if cfg.swap_fx.invert_dir { -dir } else { dir }),
        _ => (-1.0, 1.0),
    };
    Uniforms {
        time_res: [t, cw.max(1) as f32 / ch.max(1) as f32, cw.max(1) as f32, ch.max(1) as f32],
        mouse: [mx, my, pct(cfg.parallax), ipct(cfg.cursor_force)],
        world: [w.cpu, w.ram, w.battery, w.solar_phase],
        g0: [cfg.seed as f32, cfg.frame_layout as f32, pct(cfg.frame_scale), pct(cfg.frame_thick)],
        g1: [pct(cfg.frame_chamfer), ipct(cfg.frame_offset_x), ipct(cfg.frame_offset_y), pct(cfg.frame_erosion)],
        g2: [cfg.chunk_size as f32, pct(cfg.grid_density), pct(cfg.ticks_amount), cfg.clip_mode as f32],
        s0: [cfg.sim_mode as f32, pct(cfg.blob_scale), pct(cfg.blob_threshold), pct(cfg.blob_softness)],
        s1: [pct(cfg.blob_warp), cfg.blob_octaves as f32, pct(cfg.sim_speed), pct(cfg.breath_amp)],
        t0: [pct(cfg.contour_density), pct(cfg.sort_bleed), cfg.tone_style as f32, pct(cfg.tone_scale)],
        t1: [pct(cfg.tone_strength), pct(cfg.ink_edge), cfg.ascii_mode as f32, cfg.ascii_cell as f32],
        t2: [pct(cfg.ascii_opacity), cfg.glyph_set as f32, pct(cfg.grunge_amount), pct(cfg.grunge_scale)],
        col_bg: hex_rgb4(cfg.bg_rgb),
        col_fg: hex_rgb4(cfg.fg_rgb),
        col_ac: hex_rgb4(cfg.accent_rgb),
        col_sc: hex_rgb4(cfg.secondary_rgb),
        grade: [(cfg.hue_shift as f32).to_radians(), pct(cfg.saturation), pct(cfg.contrast), pct(cfg.exposure)],
        opt0: [b(cfg.invert), ipct(cfg.barrel_distort), pct(cfg.chroma_ab), pct(cfg.vignette)],
        opt1: [pct(cfg.scanlines), pct(cfg.grain), pct(cfg.glitch_freq), pct(cfg.glitch_amount)],
        opt2: [cfg.glitch_block as f32, pct(cfg.bloom), pct(cfg.idle_drift), b(cfg.show_hud)],
        wb0: [pct(cfg.world_coupling), b(cfg.cpu_bind), b(cfg.ram_bind), b(cfg.solar_bind)],
        wb1: [b(cfg.battery_bind), cfg.preset as f32, b(w.on_ac), sim_phase],
        ex0: [pct(cfg.edge_softness), cfg.corner_style as f32, b(cfg.show_ticks), b(cfg.show_border)],
        ex1: [b(cfg.show_frame_fill), b(cfg.show_accent_mark), cfg.dyn_shape_type as f32, cfg.dyn_shape_count as f32],
        ex2: [pct(cfg.dyn_shape_size), pct(cfg.dyn_shape_speed), cfg.dyn_shape_mode as f32, pct(cfg.dyn_shape_rot)],
        ex3: [pct(cfg.dyn_shape_thick), pct(cfg.dyn_shape_opacity), pct(cfg.wave_refract), pct(cfg.frame_fill_alpha)],
        col_frm: hex_rgb4(cfg.frame_border_rgb),
        col_fil: hex_rgb4(cfg.frame_fill_rgb),
        col_mrk: hex_rgb4(cfg.marks_rgb),
        med0: [cfg.media_slot as f32, pct(cfg.media_opacity), cfg.media_blend as f32, pct(cfg.media_parallax)],
        chev0: [chev_p, chev_dir, pct(cfg.swap_fx.opacity), pct(cfg.swap_fx.scale)],
        chev1: [cfg.swap_fx.trails as f32, cfg.swap_fx.style as f32, cfg.swap_fx.color_mode as f32, pct(cfg.swap_fx.thickness)],
        mask0: [b(cfg.mask_enabled), b(cfg.mask_invert), cfg.mask_mode as f32, cfg.swap_fx.anim_kind as f32],
        chev2: [pct(cfg.swap_fx.disp_strength), pct(cfg.swap_fx.edge_bias), 0.0, 0.0],
    }
}

#[derive(Debug)]
struct WinDisplay;
impl HasDisplayHandle for WinDisplay {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(RawDisplayHandle::Windows(WindowsDisplayHandle::new())) })
    }
}

struct HwndWrap(HWND);
impl HasWindowHandle for HwndWrap {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let nz = NonZeroIsize::new(self.0 as isize).expect("valid HWND");
        let h = Win32WindowHandle::new(nz);
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(RawWindowHandle::Win32(h)) })
    }
}
impl HasDisplayHandle for HwndWrap {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(RawDisplayHandle::Windows(WindowsDisplayHandle::new())) })
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn send_stop() {
    unsafe {
        let ev = OpenEventW(EVENT_MODIFY_STATE, 0, wide(STOP_EVENT).as_ptr());
        if !ev.is_null() {
            SetEvent(ev);
            CloseHandle(ev);
        }
    }
}

pub fn is_running() -> bool {
    unsafe {
        let m = OpenMutexW(SYNCHRONIZE, 0, wide(MUTEX_NAME).as_ptr());
        if m.is_null() {
            return false;
        }
        CloseHandle(m);
        true
    }
}

fn host_workerw() -> Option<HWND> {
    unsafe {
        let (progman, worker) = (wide("Progman"), wide("WorkerW"));
        let p = FindWindowW(progman.as_ptr(), null());
        if p.is_null() {
            return None;
        }
        SendMessageTimeoutW(p, 0x052C, 0xD, 1, SMTO_ABORTIFHUNG, 1000, null_mut());
        let child = FindWindowExW(p, null_mut(), worker.as_ptr(), null());
        if !child.is_null() {
            return Some(child);
        }
        unsafe extern "system" fn find(w: HWND, out: LPARAM) -> i32 {
            let view = wide("SHELLDLL_DefView");
            if FindWindowExW(w, null_mut(), view.as_ptr(), null()).is_null() {
                return 1;
            }
            *(out as *mut HWND) = FindWindowExW(null_mut(), w, wide("WorkerW").as_ptr(), null());
            0
        }
        let mut found: HWND = null_mut();
        EnumWindows(Some(find), &mut found as *mut _ as LPARAM);
        Some(found).filter(|h| !h.is_null())
    }
}

fn primary_covered() -> bool {
    fn shown(w: HWND) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as _, 4);
            IsWindowVisible(w) != 0 && IsIconic(w) == 0 && cloaked == 0
        }
    }
    unsafe extern "system" fn check(w: HWND, out: LPARAM) -> i32 {
        if IsZoomed(w) != 0 && shown(w) {
            let mut r: RECT = std::mem::zeroed();
            let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            if GetWindowRect(w, &mut r) != 0 && r.right > 0 && r.bottom > 0 && r.left < sw && r.top < sh {
                *(out as *mut bool) = true;
                return 0;
            }
        }
        1
    }
    unsafe {
        let mut cov = false;
        EnumWindows(Some(check), &mut cov as *mut _ as LPARAM);
        if cov {
            return true;
        }
        let fg = GetForegroundWindow();
        if !fg.is_null() && shown(fg) {
            let mut cls = [0u16; 40];
            let n = GetClassNameW(fg, cls.as_mut_ptr(), 40).max(0) as usize;
            let name = String::from_utf16_lossy(&cls[..n]);
            if !matches!(name.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "topbar" | "WinRustCyberBgSettings") {
                let mut r: RECT = std::mem::zeroed();
                if GetWindowRect(fg, &mut r) != 0 {
                    let sw = GetSystemMetrics(SM_CXSCREEN);
                    let sh = GetSystemMetrics(SM_CYSCREEN);
                    if r.left <= 2 && r.top <= 2 && r.right >= sw - 2 && r.bottom >= sh - 2 {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn upload_tex(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, im: &img::Image) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: im.w, height: im.h, depth_or_array_layers: 1 };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &im.data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(im.w * 4), rows_per_image: Some(im.h) },
        size,
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

struct SimGpu {
    pipe: wgpu::RenderPipeline,
    views: [wgpu::TextureView; 2],
    bgs: [wgpu::BindGroup; 2],
    ubuf: wgpu::Buffer,
}

struct GpuPipe {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    main_bgl: wgpu::BindGroupLayout,
    samp_lin: wgpu::Sampler,
    samp_rep: wgpu::Sampler,
    v_noise: wgpu::TextureView,
    v_glyph: wgpu::TextureView,
    v_media_blank: wgpu::TextureView,
    v_media_active: Option<wgpu::TextureView>,
    media_slot_loaded: u32,
    v_mask_white: wgpu::TextureView,
    v_mask_active: Option<wgpu::TextureView>,
    mask_key: (bool, u32),
    main_bgs: [wgpu::BindGroup; 2],
    ubuf: wgpu::Buffer,
    // Lazily allocated stateful ping-pong simulation resources (0 bytes for presets 0..4, 8..9!)
    sim: Option<SimGpu>,
    sim_idx: usize,
    sim_key: (u32, u32, u32), // (sim_mode, seed, sim_reset_nonce)
    sim_frame: u32,
}

impl GpuPipe {
    fn rebuild_main_bgs(&mut self) {
        let mview = self.v_media_active.as_ref().unwrap_or(&self.v_media_blank);
        let kview = self.v_mask_active.as_ref().unwrap_or(&self.v_mask_white);
        let (sv0, sv1) = match self.sim.as_ref() {
            Some(s) => (&s.views[0], &s.views[1]),
            None => (&self.v_media_blank, &self.v_media_blank),
        };
        let mk_bg = |lbl: &str, sv: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(lbl),
                layout: &self.main_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.ubuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.samp_lin) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.samp_rep) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.v_noise) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.v_glyph) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(sv) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(mview) },
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(kview) },
                ],
            })
        };
        self.main_bgs = [mk_bg("main-bg-0", sv0), mk_bg("main-bg-1", sv1)];
    }

    fn ensure_sim(&mut self) {
        if self.sim.is_some() {
            return;
        }
        let sim_fmt = wgpu::TextureFormat::Rgba16Float;
        let sim_shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cyber-bg-sim-wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("sim.wgsl").into()),
        });
        let sim_bgl = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cyber-bg-sim-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let sim_pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cyber-bg-sim-pl"),
            bind_group_layouts: &[Some(&sim_bgl)],
            immediate_size: 0,
        });
        let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cyber-bg-sim-pipe"),
            layout: Some(&sim_pl),
            vertex: wgpu::VertexState { module: &sim_shader, entry_point: Some("vs_main"), buffers: &[], compilation_options: Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &sim_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState { format: sim_fmt, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let mk_sim_tex = |lbl: &str| {
            self.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(lbl),
                    size: wgpu::Extent3d { width: SIM_W, height: SIM_H, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: sim_fmt,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let views = [mk_sim_tex("sim-a"), mk_sim_tex("sim-b")];
        let ubuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cyber-bg-sim-u"),
            contents: bytemuck::bytes_of(&SimU::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bgs = [
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sim-bg-0"),
                layout: &sim_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[0]) },
                ],
            }),
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sim-bg-1"),
                layout: &sim_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                ],
            }),
        ];
        self.sim = Some(SimGpu { pipe, views, bgs, ubuf });
        self.sim_idx = 0;
        self.sim_key = (u32::MAX, u32::MAX, u32::MAX);
        self.rebuild_main_bgs();
        crate::log_line("lazy-allocated GPU ping-pong sim pipeline (256x144 Rgba16Float)");
    }

    fn ensure_media(&mut self, slot: u32) {
        if self.media_slot_loaded == slot {
            return;
        }
        self.v_media_active = config::media_path(slot).and_then(|p| match img::load_rgba(&p) {
            Ok(im) => {
                crate::log_line(&format!("loaded media slot={slot} {}x{} from {}", im.w, im.h, p.display()));
                Some(upload_tex(&self.device, &self.queue, "media-tex", &im))
            }
            Err(e) => {
                crate::log_line(&format!("media load failed slot={slot}: {e}"));
                None
            }
        });
        self.rebuild_main_bgs();
        self.queue.submit(std::iter::empty());
        self.media_slot_loaded = slot;
    }

    fn ensure_mask(&mut self, enabled: bool, nonce: u32) {
        let key = (enabled, nonce);
        if self.mask_key == key {
            return;
        }
        self.v_mask_active = if enabled {
            let p = config::mask_path();
            match img::load_rgba(&p) {
                Ok(im) => {
                    crate::log_line(&format!("loaded custom mask {}x{} from {}", im.w, im.h, p.display()));
                    Some(upload_tex(&self.device, &self.queue, "mask-tex", &im))
                }
                Err(e) => {
                    crate::log_line(&format!("mask load failed: {e}"));
                    None
                }
            }
        } else {
            None
        };
        self.rebuild_main_bgs();
        self.queue.submit(std::iter::empty());
        self.mask_key = key;
    }

    fn step_sim(&mut self, cfg: &Config, world: telemetry::WorldState, t: f32, mx: f32, my: f32, warm_override: Option<u32>) {
        if cfg.sim_mode < 5 {
            // Release ping-pong sim GPU memory if the user switched back to procedural/media presets!
            if self.sim.is_some() {
                self.sim = None;
                self.sim_idx = 0;
                self.sim_key = (u32::MAX, u32::MAX, u32::MAX);
                self.rebuild_main_bgs();
            }
            return;
        }
        self.ensure_sim();
        let sim = self.sim.as_ref().unwrap();
        let sim_sub = (cfg.sim_mode - 5).min(2);
        let key = (sim_sub, cfg.seed, cfg.sim_reset_nonce);
        let need_reset = self.sim_key != key;
        if need_reset {
            self.sim_key = key;
        }
        // Skip stepping completely when PDE is frozen (sim_speed == 0, no rain, no cursor force)!
        let frozen = cfg.sim_speed == 0 && (sim_sub != 1 || cfg.wave_drop == 0) && cfg.cursor_force == 0;
        let steps = if let Some(w) = warm_override {
            w
        } else if need_reset {
            match sim_sub {
                0 => 220,
                1 => 70,
                _ => 85,
            }
        } else if frozen {
            0
        } else {
            self.sim_frame = self.sim_frame.wrapping_add(1);
            match sim_sub {
                0 => cfg.sim_substeps.clamp(1, 12),
                1 => cfg.sim_substeps.clamp(1, 6),
                _ => u32::from(self.sim_frame % cfg.ca_cadence.max(1) == 0),
            }
        };
        if steps == 0 && !need_reset {
            return;
        }

        let muv = [(mx * 0.5 + 0.5).clamp(0.0, 1.0), (my * 0.5 + 0.5).clamp(0.0, 1.0)];
        let cpu = if cfg.cpu_bind { world.cpu * cfg.world_coupling as f32 / 100.0 } else { 0.0 };
        let reset_u = SimU {
            p0: [sim_sub as f32, t, cfg.sim_speed as f32 / 100.0, cfg.seed as f32],
            p1: [muv[0], muv[1], cfg.cursor_force as f32 / 100.0, cpu],
            p2: [SIM_W as f32, SIM_H as f32, 1.0, cfg.gs_feed as f32 / 1000.0],
            p3: [cfg.gs_kill as f32 / 1000.0, cfg.wave_damp as f32 / 1000.0, cfg.wave_drop as f32 / 100.0, cfg.ca_states as f32],
            p4: [cfg.ca_thresh as f32, 0.0, 0.0, 0.0],
        };
        let step_u = SimU {
            p0: [sim_sub as f32, t, cfg.sim_speed as f32 / 100.0, cfg.seed as f32],
            p1: [muv[0], muv[1], if warm_override.is_some() { 0.0 } else { cfg.cursor_force as f32 / 100.0 }, cpu],
            p2: [SIM_W as f32, SIM_H as f32, 0.0, cfg.gs_feed as f32 / 1000.0],
            p3: [cfg.gs_kill as f32 / 1000.0, cfg.wave_damp as f32 / 1000.0, cfg.wave_drop as f32 / 100.0, cfg.ca_states as f32],
            p4: [cfg.ca_thresh as f32, 0.0, 0.0, 0.0],
        };
        let encode_step = |enc: &mut wgpu::CommandEncoder, idx: &mut usize| {
            let dst = 1 - *idx;
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &sim.views[dst],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&sim.pipe);
                rp.set_bind_group(0, &sim.bgs[*idx], &[]);
                rp.draw(0..3, 0..1);
            }
            *idx = dst;
        };

        if need_reset {
            self.queue.write_buffer(&sim.ubuf, 0, bytemuck::bytes_of(&reset_u));
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            encode_step(&mut enc, &mut self.sim_idx);
            self.queue.submit(Some(enc.finish()));
        }
        if steps > 0 {
            self.queue.write_buffer(&sim.ubuf, 0, bytemuck::bytes_of(&step_u));
            let mut rem = steps;
            while rem > 0 {
                let batch = rem.min(32);
                let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                for _ in 0..batch {
                    encode_step(&mut enc, &mut self.sim_idx);
                }
                self.queue.submit(Some(enc.finish()));
                rem -= batch;
            }
        }
    }
}

fn build_pipe(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>, prefer_igpu: bool, format: wgpu::TextureFormat) -> Result<GpuPipe, String> {
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
    let ok = |a: &wgpu::Adapter| surface.map_or(true, |s| a.is_surface_supported(s));
    let target_dt = if prefer_igpu { wgpu::DeviceType::IntegratedGpu } else { wgpu::DeviceType::DiscreteGpu };
    let adapter = adapters
        .iter()
        .find(|a| a.get_info().device_type == target_dt && ok(a))
        .or_else(|| adapters.iter().find(|a| ok(a)))
        .cloned()
        .ok_or("No compatible DX12 GPU adapter found")?;
    let info = adapter.get_info();
    crate::log_line(&format!("chosen adapter: {} ({:?})", info.name, info.device_type));

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cyber-bg"),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|e| format!("request_device: {e}"))?;

    // ---- Main composite pipeline (sim pipeline is allocated lazily only when sim_mode >= 5!) ----
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cyber-bg-wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("cyber-bg-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cyber-bg-pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cyber-bg-pipe"),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), buffers: &[], compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    let samp_lin = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        ..Default::default()
    });
    let samp_rep = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        ..Default::default()
    });

    let noise_im = atlas::build_noise_atlas();
    let glyph_im = atlas::build_glyph_atlas();
    let blank_im = img::Image::new(1, 1);
    let mut white_im = img::Image::new(1, 1);
    white_im.set(0, 0, [255, 255, 255, 255]);
    let v_noise = upload_tex(&device, &queue, "noise-atlas", &noise_im);
    let v_glyph = upload_tex(&device, &queue, "glyph-atlas", &glyph_im);
    let v_media_blank = upload_tex(&device, &queue, "media-blank", &blank_im);
    let v_mask_white = upload_tex(&device, &queue, "mask-white", &white_im);

    let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cyber-bg-u"),
        contents: bytemuck::bytes_of(&Uniforms::zeroed()),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    let mk_main_bg = |lbl: &str| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(lbl),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&samp_lin) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&samp_rep) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&v_noise) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&v_glyph) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&v_media_blank) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&v_media_blank) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&v_mask_white) },
            ],
        })
    };
    let main_bgs = [mk_main_bg("main-bg-0"), mk_main_bg("main-bg-1")];
    queue.submit(std::iter::empty());
    Ok(GpuPipe {
        device,
        queue,
        pipeline,
        main_bgl: bgl,
        samp_lin,
        samp_rep,
        v_noise,
        v_glyph,
        v_media_blank,
        v_media_active: None,
        media_slot_loaded: 0,
        v_mask_white,
        v_mask_active: None,
        mask_key: (false, 0),
        main_bgs,
        ubuf,
        sim: None,
        sim_idx: 0,
        sim_key: (u32::MAX, u32::MAX, u32::MAX),
        sim_frame: 0,
    })
}

pub fn render_snapshot(cfg: &Config, out_png: &Path, w: u32, h: u32, t: f32) -> Result<(), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: wgpu::InstanceFlags::empty(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut gpu = build_pipe(&instance, None, cfg.prefer_igpu, format)?;
    let world = telemetry::WorldState { cpu: 0.28, ram: 0.48, battery: 0.92, on_ac: true, solar_phase: 0.72, hour: 18, minute: 0 };
    gpu.ensure_media(cfg.media_slot);

    // Warm-start real ping-pong GPU simulation richly for snapshots
    gpu.ensure_mask(cfg.mask_enabled, cfg.mask_nonce);
    if cfg.sim_mode >= 5 {
        let warm = match cfg.sim_mode {
            5 => 420, // lush Turing coral/labyrinth pattern
            6 => 95,  // overlapping interfering wave ripples & caustics
            _ => 110, // mature self-organized Demon spirals
        };
        gpu.step_sim(cfg, world, t, 0.15, -0.10, Some(warm));
    }

    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("snap-tex"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let bpr = (w * 4).div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("snap-buf"),
        size: bpr as u64 * h as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let u = pack_uniforms(cfg, world, t, t, w, h, 0.15, -0.10, None);
    gpu.queue.write_buffer(&gpu.ubuf, 0, bytemuck::bytes_of(&u));

    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    {
        let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(&gpu.pipeline);
        rpass.set_bind_group(0, &gpu.main_bgs[gpu.sim_idx], &[]);
        rpass.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    gpu.queue.submit(Some(enc.finish()));

    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().map_err(|e| format!("map recv: {e}"))?.map_err(|e| format!("map err: {e}"))?;
    let data = slice.get_mapped_range().map_err(|e| format!("map range: {e}"))?;
    let mut out = img::Image::new(w, h);
    for y in 0..h as usize {
        let src = &data[y * bpr as usize..y * bpr as usize + w as usize * 4];
        let dst = &mut out.data[y * w as usize * 4..(y + 1) * w as usize * 4];
        dst.copy_from_slice(src);
    }
    drop(data);
    buf.unmap();
    img::save_png(out_png, &out)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub fn run_daemon() -> Result<bool, String> {
    let (mutex, stop_ev) = unsafe {
        let mutex = CreateMutexW(null(), 0, wide(MUTEX_NAME).as_ptr());
        if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            return Ok(false);
        }
        let ev = CreateEventW(null(), 1, 0, wide(STOP_EVENT).as_ptr());
        if !ev.is_null() {
            ResetEvent(ev);
        }
        (mutex, ev)
    };
    let res = run_inner(stop_ev);
    unsafe {
        if !stop_ev.is_null() {
            CloseHandle(stop_ev);
        }
        CloseHandle(mutex);
    }
    res
}

fn stop_requested(ev: HANDLE) -> bool {
    !ev.is_null() && unsafe { WaitForSingleObject(ev, 0) } == WAIT_OBJECT_0
}

fn run_inner(stop_ev: HANDLE) -> Result<bool, String> {
    winrust_common::eco::disable_throttling();
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(uPeriod: u32) -> u32;
    }
    unsafe { timeBeginPeriod(1) };
    let mut cfg = config::load();
    let mut sampler = telemetry::Sampler::new();
    let mut world = sampler.state;

    let mut parent = None;
    for _ in 0..20 {
        parent = host_workerw();
        if parent.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let parent = parent.ok_or("No WorkerW desktop host found")?;
    crate::log_line(&format!("attached to WorkerW={:p}", parent));

    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN).max(640), GetSystemMetrics(SM_CYSCREEN).max(360)) };
    let hwnd = unsafe {
        let inst = GetModuleHandleW(null());
        let cls = wide("WinRustCyberBg");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: cls.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let mut pr: RECT = std::mem::zeroed();
        GetClientRect(parent, &mut pr);
        let hw = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            cls.as_ptr(),
            wide("cyber-bg").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0, 0, (pr.right - pr.left).max(sw), (pr.bottom - pr.top).max(sh),
            parent, null_mut(), inst, null(),
        );
        if hw.is_null() {
            return Err("Failed to create WorkerW child window".into());
        }
        hw
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: if cfg!(debug_assertions) { wgpu::InstanceFlags::default() } else { wgpu::InstanceFlags::empty() },
        ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(WinDisplay))
    });
    let surface = unsafe {
        let target = wgpu::SurfaceTargetUnsafe::from_window(&HwndWrap(hwnd)).map_err(|e| format!("surface target: {e}"))?;
        instance.create_surface_unsafe(target).map_err(|e| format!("surface: {e}"))?
    };

    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
    let fmt_adapter = adapters
        .iter()
        .find(|a| a.get_info().device_type == if cfg.prefer_igpu { wgpu::DeviceType::IntegratedGpu } else { wgpu::DeviceType::DiscreteGpu } && a.is_surface_supported(&surface))
        .or_else(|| adapters.iter().find(|a| a.is_surface_supported(&surface)))
        .ok_or("No compatible DX12 GPU adapter found")?;
    let caps = surface.get_capabilities(fmt_adapter);
    let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0]);

    let mut gpu = build_pipe(&instance, Some(&surface), cfg.prefer_igpu, format)?;
    let mut surf_cfg = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: wgpu::SurfaceColorSpace::default(),
        width: sw as u32,
        height: sh as u32,
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: caps.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 1,
    };
    surface.configure(&gpu.device, &surf_cfg);
    crate::log_line(&format!("daemon running {}x{} format={:?} preset={} fps={}", sw, sh, format, cfg.preset, cfg.target_fps));

    let read_cfg = || std::fs::read_to_string(config::config_path()).unwrap_or_default();
    let mut last_cfg_text = read_cfg();
    let gpu_pref = cfg.prefer_igpu;

    let start = Instant::now();
    let mut last_frame = Instant::now();
    let mut sim_phase: f64 = 0.0; // monotonic integrated blob phase (never jumps when speed/battery changes!)
    let mut world_smooth = world;
    let mut last_poll = Instant::now() - Duration::from_secs(1);
    let mut last_world = Instant::now() - Duration::from_secs(2);
    let mut covered = false;
    let mut static_baked = false;
    let mut last_size = (sw as u32, sh as u32);
    let (mut mx, mut my) = (0.0f32, 0.0f32);
    let mut last_raw_pt = (0i32, 0i32);
    let mut last_move = Instant::now();
    let mut restart = false;

    let (desk_r_ev, desk_l_ev, lens_ev) = unsafe {
        let er = CreateEventW(null(), 0 /* auto-reset */, 0, wide(DESK_RIGHT_EVENT).as_ptr());
        let el = CreateEventW(null(), 0 /* auto-reset */, 0, wide(DESK_LEFT_EVENT).as_ptr());
        let ev = CreateEventW(null(), 0 /* auto-reset */, 0, wide(LENS_WAKE_EVENT).as_ptr());
        (er, el, ev)
    };
    let sleep_wake = |ms: u32| unsafe {
        if !lens_ev.is_null() {
            WaitForSingleObject(lens_ev, ms);
        } else {
            std::thread::sleep(Duration::from_millis(ms as u64));
        }
    };
    let mut swap_fx: Option<(Instant, f32)> = None;
    let mut graph_pulse: Option<(Instant, crate::screen_fx::GraphPulseEvent)> = None;
    let mut last_pulse_seq: u32 = 0;
    let mut screen_fx = crate::screen_fx::ScreenFx::new();

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if stop_requested(stop_ev) || unsafe { IsWindow(hwnd) } == 0 {
            break;
        }
        // Zero-latency auto-reset event check for desktop-switch FX (~50 ns, works even when static_baked).
        let swap_trig = if !desk_r_ev.is_null() && unsafe { WaitForSingleObject(desk_r_ev, 0) } == WAIT_OBJECT_0 {
            Some(1.0f32)
        } else if !desk_l_ev.is_null() && unsafe { WaitForSingleObject(desk_l_ev, 0) } == WAIT_OBJECT_0 {
            Some(-1.0f32)
        } else {
            None
        };
        if let Some(dir) = swap_trig {
            // Re-read config.txt immediately so rapid UI toggles + Preview never see stale settings.
            let text = read_cfg();
            if text != last_cfg_text {
                last_cfg_text = text;
                cfg = config::Config::parse(&last_cfg_text);
                static_baked = false;
            }
            if cfg.swap_fx.enabled {
                swap_fx = Some((Instant::now(), dir));
                static_baked = false;
            }
        }
        let active_chev: Option<(f32, f32)> = swap_fx.and_then(|(st, dir)| {
            let dur = (cfg.swap_fx.duration_ms.max(250)) as f32 / 1000.0;
            let p = st.elapsed().as_secs_f32() / dur;
            if p >= 1.0 {
                swap_fx = None;
                static_baked = false;
                None
            } else {
                Some((p, dir))
            }
        });
        let island_lens = crate::screen_fx::read_island_lens();
        if let Some(ev) = crate::screen_fx::read_graph_pulse() {
            if ev.seq != last_pulse_seq {
                last_pulse_seq = ev.seq;
                graph_pulse = Some((Instant::now(), ev));
            }
        }
        let active_pulse = graph_pulse.and_then(|(st, ev)| {
            let p = st.elapsed().as_secs_f32() / (ev.duration_ms.max(250) as f32 / 1000.0);
            if p >= 1.0 {
                graph_pulse = None;
                None
            } else {
                Some(crate::screen_fx::GraphPulseFrame { cx: ev.cx, cy: ev.cy, progress: p, start_r: ev.start_r })
            }
        });
        let want_screen_swap = active_chev.is_some() && cfg.swap_fx.enabled && cfg.swap_fx.affect_windows;

        let is_static = cfg.is_fully_static();
        let poll_every = Duration::from_millis(if covered || (is_static && static_baked) { 450 } else { 100 });
        if last_poll.elapsed() >= poll_every {
            last_poll = Instant::now();
            let text = read_cfg();
            if text != last_cfg_text {
                last_cfg_text = text;
                cfg = config::Config::parse(&last_cfg_text);
                static_baked = false;
                if cfg.prefer_igpu != gpu_pref {
                    restart = true;
                    break;
                }
            }
            covered = cfg.pause_covered && primary_covered();
        }
        // Only poll system telemetry when a world binding or corner HUD is actually enabled!
        if cfg.needs_world() && last_world.elapsed() >= Duration::from_secs(1) {
            last_world = Instant::now();
            world = sampler.poll();
        }
        // Single DX11 + DXGI overlay drives swap FX, Dynamic Island push-out lens, and Graph Search entry pulse.
        if want_screen_swap || island_lens.is_some() || active_pulse.is_some() {
            let presented = screen_fx.sync_frame(&cfg, active_chev, island_lens, active_pulse);
            if screen_fx.is_active() {
                if !presented {
                    sleep_wake(16);
                }
                continue;
            }
            if active_pulse.is_some() {
                // Retry quickly instead of falling through to covered sleep(120) if DXGI needs another tick.
                sleep_wake(8);
                continue;
            }
        } else if screen_fx.is_active() {
            screen_fx.end();
        }
        if covered {
            sleep_wake(120);
            continue;
        }

        let mut cr: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(hwnd, &mut cr) };
        let (cw, ch) = ((cr.right - cr.left).max(1) as u32, (cr.bottom - cr.top).max(1) as u32);
        if (cw, ch) != last_size {
            last_size = (cw, ch);
            surf_cfg.width = cw;
            surf_cfg.height = ch;
            surface.configure(&gpu.device, &surf_cfg);
            static_baked = false;
        }

        // Static scene already rendered & baked once: sleep at 0% CPU and 0% GPU until config/resize/swap FX/island lens!
        if active_chev.is_none() && cfg.is_fully_static() && static_baked {
            sleep_wake(60);
            continue;
        }

        let target_dt = Duration::from_secs_f64(1.0 / cfg.target_fps.max(15) as f64);
        let since = last_frame.elapsed();
        if active_chev.is_none() && !cfg.is_fully_static() && since < target_dt {
            sleep_wake((target_dt - since).min(Duration::from_millis(16)).as_millis() as u32);
            continue;
        }
        let dt = since.as_secs_f32().min(0.05);
        last_frame = Instant::now();

        // Smooth telemetry every frame so CPU/RAM/battery changes never step or pop the field.
        let wk = 1.0 - (-1.6 * dt).exp();
        world_smooth.cpu += (world.cpu - world_smooth.cpu) * wk;
        world_smooth.ram += (world.ram - world_smooth.ram) * wk;
        world_smooth.battery += (world.battery - world_smooth.battery) * wk;
        world_smooth.solar_phase = world.solar_phase;
        world_smooth.on_ac = world.on_ac;

        // Monotonic phase accumulator: changing speed or battery level smoothly alters velocity
        // instead of multiplying total elapsed time (which caused sudden jumps/resets!).
        let wc = cfg.world_coupling as f32 / 100.0;
        let batt_mul = if cfg.battery_bind { 1.0 + ((0.72 + world_smooth.battery * 0.55) - 1.0) * wc } else { 1.0 };
        sim_phase += (dt as f64) * (cfg.sim_speed as f64 / 100.0) * (batt_mul as f64);

        let t = start.elapsed().as_secs_f32();
        if cfg.needs_cursor() {
            let mut pt: POINT = unsafe { std::mem::zeroed() };
            unsafe { GetCursorPos(&mut pt) };
            if (pt.x, pt.y) != last_raw_pt {
                last_raw_pt = (pt.x, pt.y);
                last_move = Instant::now();
            }
            let drift_amp = cfg.idle_drift as f32 / 100.0;
            let (tx, ty) = if last_move.elapsed() > Duration::from_millis(3000) {
                ((t * 0.22).sin() * 0.35 * drift_amp, (t * 0.17).cos() * 0.25 * drift_amp)
            } else {
                (((pt.x as f32 / cw.max(1) as f32) * 2.0 - 1.0).clamp(-1.0, 1.0), ((pt.y as f32 / ch.max(1) as f32) * 2.0 - 1.0).clamp(-1.0, 1.0))
            };
            let k = 1.0 - (-3.4 * dt).exp();
            mx += (tx - mx) * k;
            my += (ty - my) * k;
        } else {
            mx = 0.0;
            my = 0.0;
        }

        // Lazy-load media image only when changed (0 KB overhead for presets 01..08!)
        gpu.ensure_media(cfg.media_slot);
        // Lazy-load custom frame mask only when enabled & changed (0 KB overhead when off!)
        gpu.ensure_mask(cfg.mask_enabled, cfg.mask_nonce);
        // Lazy-allocate & step GPU simulation only when sim_mode >= 5 (0 bytes for procedural/media presets!)
        gpu.step_sim(&cfg, world_smooth, t, mx, my, None);

        let u = pack_uniforms(&cfg, world_smooth, t, sim_phase as f32, cw, ch, mx, my, active_chev);
        gpu.queue.write_buffer(&gpu.ubuf, 0, bytemuck::bytes_of(&u));

        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&gpu.device, &surf_cfg);
                std::thread::sleep(Duration::from_millis(32));
                continue;
            }
            _ => {
                std::thread::sleep(Duration::from_millis(32));
                continue;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&gpu.pipeline);
            rpass.set_bind_group(0, &gpu.main_bgs[gpu.sim_idx], &[]);
            rpass.draw(0..3, 0..1);
        }
        gpu.queue.submit(Some(enc.finish()));
        gpu.queue.present(frame);
        if active_chev.is_none() && cfg.is_fully_static() {
            static_baked = true;
            crate::log_line(&format!("static scene baked once (0% idle): preset={} {}x{}", cfg.preset, cw, ch));
        }
    }

    screen_fx.end();
    drop(screen_fx);
    unsafe {
        if !desk_r_ev.is_null() { CloseHandle(desk_r_ev); }
        if !desk_l_ev.is_null() { CloseHandle(desk_l_ev); }
        if !lens_ev.is_null() { CloseHandle(lens_ev); }
    }
    drop(gpu);
    drop(surface);
    unsafe { DestroyWindow(hwnd) };
    crate::log_line(if restart { "restarting for GPU preference change" } else { "daemon stopped" });
    Ok(restart)
}
