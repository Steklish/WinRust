//! Topmost click-through DXGI Desktop Duplication + D3D11 overlay for:
//! - Desktop-switch FX (Displacement Wave, Glitch Slice, Chevrons, Organic Wave, Screentone Wave)
//! - Persistent Dynamic Island push-out lens (pushes everything underneath outward while expanded!)
//!
//! - Uses `WDA_EXCLUDEFROMCAPTURE` so DWM omits the overlay from its own DXGI capture (zero feedback loop).
//! - Places the overlay directly BELOW `topbar_island` in Z-order while the island lens is active so the
//!   island remains sharp and interactive right on top of the displaced desktop.
//! - Releases `IDXGIOutputDuplication` and hides immediately when idle (`0%` idle overhead).
//! - Skips GPU draw/present when the island sits expanded and nothing on screen changed!
#![allow(unsafe_op_in_unsafe_fn)]
use crate::config::Config;
use std::{
    ffi::c_void,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows::{
    core::{Interface, PCSTR},
    Win32::{
        Foundation::{HWND as W_HWND, RECT as W_RECT},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, Fxc::D3DCompile},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Memory::{FILE_MAP_READ, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile},
        SystemInformation::GetTickCount,
    },
    UI::WindowsAndMessaging::*,
};

const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
const DXGI_ERROR_WAIT_TIMEOUT_H: i32 = 0x887A_0027_u32 as i32;
const DXGI_ERROR_ACCESS_LOST_H: i32 = 0x887A_0026_u32 as i32;
const HLSL_SRC: &[u8] = include_bytes!("screen_fx.hlsl");
const LENS_MAP_NAME: &str = "Local\\winrust-island-lens";
const PULSE_MAP_NAME: &str = "Local\\winrust-graph-pulse";
const ISLAND_CLASS: &str = "topbar_island";
const GRAPH_CLASS: &str = "topbar_graph_search";

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GraphPulseEvent {
    pub seq: u32,
    pub cx: f32,
    pub cy: f32,
    pub start_r: f32,
    pub duration_ms: u32,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GraphPulseFrame {
    pub cx: f32,
    pub cy: f32,
    pub progress: f32,
    pub start_r: f32,
}

/// Reads the 24-byte shared-memory pulse event written by `topbar` when Graph Search opens.
pub fn read_graph_pulse() -> Option<GraphPulseEvent> {
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ, 0, wide(PULSE_MAP_NAME).as_ptr());
        if h.is_null() {
            return None;
        }
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 6 * size_of::<u32>());
        let res = if !view.Value.is_null() {
            let slots = std::slice::from_raw_parts(view.Value as *const u32, 6);
            let seq = slots[0];
            let tick = slots[4];
            let dur = slots[5].clamp(250, 1800);
            if seq != 0 && GetTickCount().wrapping_sub(tick) < dur + 200 {
                Some(GraphPulseEvent {
                    seq,
                    cx: (slots[1] as i32) as f32,
                    cy: (slots[2] as i32) as f32,
                    start_r: slots[3].max(16) as f32,
                    duration_ms: dur,
                })
            } else {
                None
            }
        } else {
            None
        };
        if !view.Value.is_null() {
            UnmapViewOfFile(view);
        }
        CloseHandle(h);
        res
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ZLayer {
    Top,
    BelowIsland,
    BelowGraph,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct IslandLens {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub expand: f32,
    pub radius_px: u32,
    pub strength: f32,
}

/// Reads the 36-byte shared-memory slot written by `topbar`'s Dynamic Island (`~20 ns`, zero I/O).
/// Returns `None` when collapsed, disabled, absent, or stale (> 450 ms heartbeat timeout).
pub fn read_island_lens() -> Option<IslandLens> {
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ, 0, wide(LENS_MAP_NAME).as_ptr());
        if h.is_null() {
            return None;
        }
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 9 * size_of::<u32>());
        let res = if !view.Value.is_null() {
            let slots = std::slice::from_raw_parts(view.Value as *const u32, 9);
            let active = slots[0];
            let tick = slots[7];
            let now = GetTickCount();
            let expand = f32::from_bits(slots[5]);
            if active != 0 && now.wrapping_sub(tick) < 450 && expand.is_finite() && expand > 0.005 {
                let left = slots[1] as i32;
                let top = slots[2] as i32;
                let right = slots[3] as i32;
                let bottom = slots[4] as i32;
                let strength_pct = slots[8].clamp(40, 200);
                if right > left && bottom > top {
                    Some(IslandLens {
                        left,
                        top,
                        right,
                        bottom,
                        expand: expand.clamp(0.0, 1.0),
                        radius_px: slots[6],
                        strength: strength_pct as f32 / 100.0,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if !view.Value.is_null() {
            UnmapViewOfFile(view);
        }
        CloseHandle(h);
        res
    }
}

#[repr(C)]
#[derive(Copy, Clone)]
struct Params {
    time_res: [f32; 4], // progress (<0 swap idle), dir, width, height
    fx0: [f32; 4],      // opacity, scale, thickness, trails
    fx1: [f32; 4],      // style, anim_kind, disp_strength, 0
    col_base: [f32; 4],
    col_ac: [f32; 4],
    col_sc: [f32; 4],
    lens0: [f32; 4],    // center_x, center_y, half_w, half_h (px)
    lens1: [f32; 4],    // corner_radius_px, expand (0..1), strength (0.4..2.0), 0
    pulse0: [f32; 4],   // center_x, center_y, progress (0..1, <0 off), start_radius_px
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn hex_rgb4(c: u32) -> [f32; 4] {
    [
        ((c >> 16) & 0xFF) as f32 / 255.0,
        ((c >> 8) & 0xFF) as f32 / 255.0,
        (c & 0xFF) as f32 / 255.0,
        1.0,
    ]
}

fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        (((a >> s) & 255) as f32 * (1.0 - t) + ((b >> s) & 255) as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

fn is_exclusive_fullscreen() -> bool {
    unsafe {
        matches!(SHQueryUserNotificationState(), Ok(st) if st == QUNS_RUNNING_D3D_FULL_SCREEN)
    }
}

unsafe extern "system" fn overlay_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => -1, // HTTRANSPARENT belt-and-suspenders click-through
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn compile_hlsl(entry: &[u8], target: &[u8]) -> Result<ID3DBlob, String> {
    let mut blob: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            HLSL_SRC.as_ptr() as *const c_void,
            HLSL_SRC.len(),
            PCSTR(b"screen_fx.hlsl\0".as_ptr()),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            0,
            0,
            &mut blob,
            Some(&mut err),
        )
    };
    if hr.is_err() {
        let msg = err
            .and_then(|b| unsafe {
                let s = std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
                std::str::from_utf8(s).ok().map(|x| x.trim_end_matches('\0').to_string())
            })
            .unwrap_or_else(|| format!("{hr:?}"));
        return Err(format!("D3DCompile {:?}: {msg}", String::from_utf8_lossy(entry)));
    }
    blob.ok_or_else(|| "D3DCompile returned empty blob".into())
}

struct GpuOverlay {
    hwnd: HWND,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swapchain: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    samp: ID3D11SamplerState,
    sw: u32,
    sh: u32,
    bg_tex: Option<ID3D11Texture2D>,
    bg_srv: Option<ID3D11ShaderResourceView>,
    bg_desc: Option<(u32, u32, DXGI_FORMAT)>,
    dup: Option<IDXGIOutputDuplication>,
    has_frame: bool,
}

impl GpuOverlay {
    fn create(sw: u32, sh: u32) -> Result<Self, String> {
        unsafe {
            let inst = GetModuleHandleW(null());
            let cls = wide("WinRustCyberBgScreenFx");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(overlay_wndproc),
                hInstance: inst,
                lpszClassName: cls.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                cls.as_ptr(),
                wide("cyber-bg-screen-fx").as_ptr(),
                WS_POPUP,
                0,
                0,
                sw as i32,
                sh as i32,
                null_mut(),
                null_mut(),
                inst,
                null(),
            );
            if hwnd.is_null() {
                return Err("Failed to create screen FX overlay HWND".into());
            }
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                crate::log_line("screen_fx warning: SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) failed");
            }

            let levels = [D3D_FEATURE_LEVEL_11_0];
            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
            let device = device.ok_or("D3D11CreateDevice returned None device")?;
            let ctx = ctx.ok_or("D3D11CreateDevice returned None ctx")?;

            let dxgi_dev: IDXGIDevice = device.cast().map_err(|e| format!("cast IDXGIDevice: {e}"))?;
            let adapter: IDXGIAdapter = dxgi_dev.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
            let factory: IDXGIFactory2 = adapter.GetParent().map_err(|e| format!("GetParent IDXGIFactory2: {e}"))?;

            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: sw,
                Height: sh,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };
            let swapchain = factory
                .CreateSwapChainForHwnd(&device, W_HWND(hwnd), &sc_desc, None, None)
                .map_err(|e| format!("CreateSwapChainForHwnd: {e}"))?;
            let _ = factory.MakeWindowAssociation(W_HWND(hwnd), DXGI_MWA_NO_ALT_ENTER);

            let rtv = Self::make_rtv(&device, &swapchain)?;
            let vs_blob = compile_hlsl(b"vs_main\0", b"vs_5_0\0")?;
            let ps_blob = compile_hlsl(b"ps_main\0", b"ps_5_0\0")?;
            let mut vs: Option<ID3D11VertexShader> = None;
            let mut ps: Option<ID3D11PixelShader> = None;
            device
                .CreateVertexShader(
                    std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8, vs_blob.GetBufferSize()),
                    None,
                    Some(&mut vs),
                )
                .map_err(|e| format!("CreateVertexShader: {e}"))?;
            device
                .CreatePixelShader(
                    std::slice::from_raw_parts(ps_blob.GetBufferPointer() as *const u8, ps_blob.GetBufferSize()),
                    None,
                    Some(&mut ps),
                )
                .map_err(|e| format!("CreatePixelShader: {e}"))?;

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Params>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut cb: Option<ID3D11Buffer> = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut cb)).map_err(|e| format!("CreateBuffer: {e}"))?;

            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut samp: Option<ID3D11SamplerState> = None;
            device.CreateSamplerState(&samp_desc, Some(&mut samp)).map_err(|e| format!("CreateSamplerState: {e}"))?;

            Ok(Self {
                hwnd,
                device,
                ctx,
                swapchain,
                rtv: Some(rtv),
                vs: vs.ok_or("no vs")?,
                ps: ps.ok_or("no ps")?,
                cb: cb.ok_or("no cb")?,
                samp: samp.ok_or("no samp")?,
                sw,
                sh,
                bg_tex: None,
                bg_srv: None,
                bg_desc: None,
                dup: None,
                has_frame: false,
            })
        }
    }

    unsafe fn make_rtv(device: &ID3D11Device, swapchain: &IDXGISwapChain1) -> Result<ID3D11RenderTargetView, String> {
        let back: ID3D11Texture2D = swapchain.GetBuffer(0).map_err(|e| format!("GetBuffer(0): {e}"))?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        device
            .CreateRenderTargetView(&back, None, Some(&mut rtv))
            .map_err(|e| format!("CreateRenderTargetView: {e}"))?;
        rtv.ok_or_else(|| "CreateRenderTargetView returned None".into())
    }

    fn ensure_size(&mut self, sw: u32, sh: u32) -> Result<(), String> {
        if self.sw == sw && self.sh == sh {
            return Ok(());
        }
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.rtv = None;
            self.bg_srv = None;
            self.bg_tex = None;
            self.bg_desc = None;
            self.dup = None;
            self.has_frame = false;
            self.swapchain
                .ResizeBuffers(2, sw, sh, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))
                .map_err(|e| format!("ResizeBuffers: {e}"))?;
            self.rtv = Some(Self::make_rtv(&self.device, &self.swapchain)?);
            self.sw = sw;
            self.sh = sh;
        }
        Ok(())
    }

    fn ensure_duplication(&mut self) -> Result<(), String> {
        if self.dup.is_some() {
            return Ok(());
        }
        unsafe {
            let dxgi_dev: IDXGIDevice = self.device.cast().map_err(|e| format!("cast IDXGIDevice: {e}"))?;
            let adapter: IDXGIAdapter = dxgi_dev.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
            let mut chosen: Option<IDXGIOutput1> = None;
            for i in 0..8 {
                let Ok(out) = adapter.EnumOutputs(i) else { break };
                let Ok(desc) = out.GetDesc() else { continue };
                let r: W_RECT = desc.DesktopCoordinates;
                if r.left <= 0 && r.top <= 0 && r.right > 0 && r.bottom > 0 {
                    if let Ok(o1) = out.cast::<IDXGIOutput1>() {
                        chosen = Some(o1);
                        break;
                    }
                }
                if chosen.is_none() {
                    chosen = out.cast::<IDXGIOutput1>().ok();
                }
            }
            let out1 = chosen.ok_or("No IDXGIOutput1 found for Desktop Duplication")?;
            let dup = out1
                .DuplicateOutput(&self.device)
                .map_err(|e| format!("DuplicateOutput: {e}"))?;
            self.dup = Some(dup);
        }
        Ok(())
    }

    fn ensure_bg_tex(&mut self, w: u32, h: u32, fmt: DXGI_FORMAT) -> Result<(), String> {
        if self.bg_desc == Some((w, h, fmt)) && self.bg_tex.is_some() && self.bg_srv.is_some() {
            return Ok(());
        }
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: fmt,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut tex)).map_err(|e| format!("CreateTexture2D bg: {e}"))?;
            let tex = tex.ok_or("bg tex None")?;
            let mut srv: Option<ID3D11ShaderResourceView> = None;
            self.device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))
                .map_err(|e| format!("CreateSRV bg: {e}"))?;
            self.bg_tex = Some(tex);
            self.bg_srv = srv;
            self.bg_desc = Some((w, h, fmt));
        }
        Ok(())
    }

    /// Returns `(has_valid_frame, got_new_desktop_frame)`.
    fn capture_frame(&mut self, timeout_ms: u32) -> (bool, bool) {
        let Some(dup) = self.dup.clone() else { return (false, false) };
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                Ok(()) => {
                    let copied = if let Some(r) = res {
                        match r.cast::<ID3D11Texture2D>() {
                            Ok(src_tex) => {
                                let mut td = D3D11_TEXTURE2D_DESC::default();
                                src_tex.GetDesc(&mut td);
                                if self.ensure_bg_tex(td.Width, td.Height, td.Format).is_ok() {
                                    if let Some(dst) = self.bg_tex.as_ref() {
                                        self.ctx.CopyResource(dst, &src_tex);
                                        self.has_frame = true;
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            }
                            Err(_) => false,
                        }
                    } else {
                        false
                    };
                    let _ = dup.ReleaseFrame();
                    (self.has_frame, copied)
                }
                Err(e) if e.code().0 == DXGI_ERROR_WAIT_TIMEOUT_H => (self.has_frame, false),
                Err(e) if e.code().0 == DXGI_ERROR_ACCESS_LOST_H => {
                    self.dup = None;
                    (false, false)
                }
                Err(_) => (self.has_frame, false),
            }
        }
    }

    /// Places the overlay at `layer`.
    /// When `topbar` runs elevated (High integrity) and `cyber-bg` runs Medium integrity, Windows UIPI
    /// blocks `SetWindowPos(self.hwnd, anchor_hwnd, ...)` (returns 0 / ERROR_ACCESS_DENIED).
    /// In that case we fall back immediately to `HWND_TOPMOST` so the overlay is ALWAYS shown, and
    /// `topbar` keeps its own elevated overlay strictly above `WinRustCyberBgScreenFx`.
    fn place(&self, layer: ZLayer) -> bool {
        unsafe {
            let (insert_after, exact) = match layer {
                ZLayer::BelowGraph => {
                    let gh = FindWindowW(wide(GRAPH_CLASS).as_ptr(), null());
                    if !gh.is_null() && IsWindowVisible(gh) != 0 {
                        (gh, true)
                    } else {
                        (HWND_TOPMOST, false)
                    }
                }
                ZLayer::BelowIsland => {
                    let ih = FindWindowW(wide(ISLAND_CLASS).as_ptr(), null());
                    if !ih.is_null() && IsWindowVisible(ih) != 0 {
                        (ih, true)
                    } else {
                        (HWND_TOPMOST, false)
                    }
                }
                ZLayer::Top => (HWND_TOPMOST, true),
            };
            let swp = SetWindowPos(
                self.hwnd,
                insert_after,
                0,
                0,
                self.sw as i32,
                self.sh as i32,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
            if swp == 0 && insert_after != HWND_TOPMOST {
                let fb = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    self.sw as i32,
                    self.sh as i32,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
                return fb != 0;
            }
            exact && swp != 0
        }
    }

    fn draw_and_present(&self, cfg: &Config, swap: Option<(f32, f32)>, lens: Option<IslandLens>, pulse: Option<GraphPulseFrame>) -> i32 {
        let Some(srv) = self.bg_srv.as_ref() else { return -1 };
        let col_hex = match cfg.swap_fx.color_mode {
            1 => cfg.fg_rgb,
            2 => cfg.secondary_rgb,
            3 => mix_rgb(cfg.accent_rgb, cfg.fg_rgb, 0.45),
            _ => cfg.accent_rgb,
        };
        let (p, dir) = match swap {
            Some((pv, dv)) if cfg.swap_fx.enabled => (pv, if cfg.swap_fx.invert_dir { -dv } else { dv }),
            _ => (-1.0, 1.0),
        };
        let (lens0, lens1) = match lens {
            Some(l) => (
                [
                    (l.left + l.right) as f32 * 0.5,
                    (l.top + l.bottom) as f32 * 0.5,
                    (l.right - l.left).max(2) as f32 * 0.5,
                    (l.bottom - l.top).max(2) as f32 * 0.5,
                ],
                [l.radius_px as f32, l.expand, l.strength, 0.0],
            ),
            None => ([0.0; 4], [0.0; 4]),
        };
        let pulse0 = match pulse {
            Some(pf) => [pf.cx, pf.cy, pf.progress, pf.start_r],
            None => [0.0, 0.0, -1.0, 0.0],
        };
        let params = Params {
            time_res: [p, dir, self.sw as f32, self.sh as f32],
            fx0: [
                cfg.swap_fx.opacity as f32 / 100.0,
                cfg.swap_fx.scale as f32 / 100.0,
                cfg.swap_fx.thickness as f32 / 100.0,
                cfg.swap_fx.trails as f32,
            ],
            fx1: [
                cfg.swap_fx.style as f32,
                cfg.swap_fx.anim_kind as f32,
                cfg.swap_fx.disp_strength as f32 / 100.0,
                cfg.swap_fx.edge_bias as f32 / 100.0,
            ],
            col_base: hex_rgb4(col_hex),
            col_ac: hex_rgb4(cfg.accent_rgb),
            col_sc: hex_rgb4(cfg.secondary_rgb),
            lens0,
            lens1,
            pulse0,
        };
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                std::ptr::copy_nonoverlapping(&params as *const Params as *const u8, mapped.pData as *mut u8, size_of::<Params>());
                self.ctx.Unmap(&self.cb, 0);
            }
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: self.sw as f32, Height: self.sh as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            self.ctx.RSSetViewports(Some(&[vp]));
            self.ctx.OMSetRenderTargets(Some(&[self.rtv.clone()]), None);
            self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.IASetInputLayout(None);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps, None);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            self.ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
            self.ctx.PSSetSamplers(0, Some(&[Some(self.samp.clone())]));
            self.ctx.Draw(3, 0);
            let hr = self.swapchain.Present(1, DXGI_PRESENT(0));
            self.ctx.PSSetShaderResources(0, Some(&[None]));
            hr.0
        }
    }
}

impl Drop for GpuOverlay {
    fn drop(&mut self) {
        self.dup = None;
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

pub struct ScreenFx {
    ov: Option<GpuOverlay>,
    active: bool,
    layer: ZLayer,
    layer_ok: bool,
    last_lens: Option<IslandLens>,
    last_err_log: Option<std::time::Instant>,
}

impl ScreenFx {
    pub fn new() -> Self {
        Self { ov: None, active: false, layer: ZLayer::Top, layer_ok: false, last_lens: None, last_err_log: None }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    fn log_throttled(&mut self, msg: &str) {
        if self.last_err_log.is_none_or(|t| t.elapsed().as_secs() >= 10) {
            self.last_err_log = Some(std::time::Instant::now());
            crate::log_line(msg);
        }
    }

    /// Drives transient desktop-swap FX, persistent Dynamic Island push-out lens, and Graph Search entry
    /// pulse wave through one shared DXGI Desktop Duplication session.
    pub fn sync_frame(
        &mut self,
        cfg: &Config,
        swap: Option<(f32, f32)>,
        lens: Option<IslandLens>,
        pulse: Option<GraphPulseFrame>,
    ) -> bool {
        let want_swap = swap.is_some() && cfg.swap_fx.enabled && cfg.swap_fx.affect_windows;
        let want_lens = lens.is_some();
        let want_pulse = pulse.is_some();
        if (!want_swap && !want_lens && !want_pulse) || is_exclusive_fullscreen() {
            self.end();
            return false;
        }
        let target_layer = if want_pulse {
            ZLayer::BelowGraph
        } else if want_lens {
            ZLayer::BelowIsland
        } else {
            ZLayer::Top
        };
        let swap_arg = if want_swap { swap } else { None };
        let (sw, sh) = unsafe {
            (GetSystemMetrics(SM_CXSCREEN).max(640) as u32, GetSystemMetrics(SM_CYSCREEN).max(360) as u32)
        };
        if self.ov.is_none() {
            match GpuOverlay::create(sw, sh) {
                Ok(ov) => {
                    crate::log_line(&format!("screen_fx overlay ready {}x{} (WDA_EXCLUDEFROMCAPTURE)", sw, sh));
                    self.ov = Some(ov);
                }
                Err(e) => {
                    self.log_throttled(&format!("screen_fx init failed: {e}"));
                    self.end();
                    return false;
                }
            }
        }
        let Some(ov) = self.ov.as_mut() else { return false };
        if let Err(e) = ov.ensure_size(sw, sh) {
            self.log_throttled(&format!("screen_fx resize failed: {e}"));
            self.end();
            return false;
        }
        if let Err(e) = ov.ensure_duplication() {
            self.log_throttled(&format!("screen_fx dup failed: {e}"));
            self.end();
            return false;
        }

        let need_place = !self.active || self.layer != target_layer || !self.layer_ok;
        if !self.active {
            ov.has_frame = false;
            let (has, _) = ov.capture_frame(80);
            if !has {
                std::thread::sleep(std::time::Duration::from_millis(12));
                if !ov.capture_frame(120).0 {
                    // Keep `ov.dup` alive so the next retry immediately grabs the frame without re-initializing DXGI.
                    self.log_throttled("screen_fx initial frame timeout — retrying with warm duplication");
                    return false;
                }
            }
            let _ = ov.draw_and_present(cfg, swap_arg, lens, pulse);
            let ok = ov.place(target_layer);
            self.active = true;
            self.layer = target_layer;
            self.layer_ok = ok;
            self.last_lens = lens;
            return true;
        }

        let (has, got_new) = ov.capture_frame(0);
        if !has {
            self.end();
            return false;
        }
        if need_place {
            self.layer_ok = ov.place(target_layer);
            self.layer = target_layer;
        }
        // Zero-overhead idle while the island stays expanded: only redraw on active animation, new desktop frame, or geometry change!
        let lens_changed = lens != self.last_lens;
        if want_swap || want_pulse || got_new || lens_changed || need_place {
            let _ = ov.draw_and_present(cfg, swap_arg, lens, pulse);
            self.last_lens = lens;
            true
        } else {
            false
        }
    }

    pub fn end(&mut self) {
        if let Some(ov) = self.ov.as_mut() {
            if self.active {
                unsafe { ShowWindow(ov.hwnd, SW_HIDE) };
            }
            ov.dup = None;
            ov.has_frame = false;
        }
        self.active = false;
        self.layer = ZLayer::Top;
        self.layer_ok = false;
        self.last_lens = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_fx_hlsl_compiles_cleanly() {
        let vs = compile_hlsl(b"vs_main\0", b"vs_5_0\0");
        assert!(vs.is_ok(), "vs_main failed: {vs:?}");
        let ps = compile_hlsl(b"ps_main\0", b"ps_5_0\0");
        assert!(ps.is_ok(), "ps_main failed: {ps:?}");
    }
}
