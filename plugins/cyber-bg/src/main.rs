//! cyber-bg v3: Procedural primitive, GPU PDE, and image-media live wallpaper
//! with 10 distinct presets, static baking, real-world telemetry coupling, and live Settings Lab.
//! Modes:
//!   cyber-bg                          — live wallpaper daemon inside WorkerW (iGPU, 0% when covered/static)
//!   cyber-bg --settings               — open tabbed Settings Lab (live auto-apply)
//!   cyber-bg --stop                   — stop running live daemon
//!   cyber-bg --bake [png]             — render & bake current config.txt to PNG (default baked/scene.png)
//!   cyber-bg --snapshot <0..9> <png>  — render headless 1280x720 preview PNG for inspection
#![windows_subsystem = "windows"]

mod atlas;
mod config;
mod img;
mod render;
mod screen_fx;
mod settings_ui;
mod telemetry;

pub fn log_line(msg: &str) {
    let dir = config::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("cyber-bg.log");
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("[{ts}] {msg}\n");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn main() {
    unsafe {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    std::panic::set_hook(Box::new(|info| {
        log_line(&format!("PANIC: {info}"));
    }));

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--stop") {
        render::send_stop();
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--bake") {
        let out = args.get(pos + 1).map(std::path::PathBuf::from).unwrap_or_else(config::baked_png_path);
        let cfg = config::load();
        let (sw, sh) = unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
            (GetSystemMetrics(SM_CXSCREEN).max(640) as u32, GetSystemMetrics(SM_CYSCREEN).max(360) as u32)
        };
        match render::render_snapshot(&cfg, &out, sw, sh, 4.2) {
            Ok(()) => log_line(&format!("bake ok: preset={} -> {}", cfg.preset, out.display())),
            Err(e) => log_line(&format!("bake err: {e}")),
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--snapshot") {
        let preset: u32 = args.get(pos + 1).and_then(|s| s.parse().ok()).unwrap_or(0).min(9);
        let out = args.get(pos + 2).map(std::path::PathBuf::from).unwrap_or_else(|| config::data_dir().join(format!("snap_{preset}.png")));
        let cfg = config::Config::from_preset(preset);
        match render::render_snapshot(&cfg, &out, 1280, 720, 4.2) {
            Ok(()) => log_line(&format!("snapshot ok: preset={preset} -> {}", out.display())),
            Err(e) => log_line(&format!("snapshot err: {e}")),
        }
        return;
    }
    if args.iter().any(|a| a == "--settings") {
        settings_ui::open();
        return;
    }
    match render::run_daemon() {
        Ok(true) => {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).spawn();
            }
        }
        Ok(false) => {}
        Err(e) => log_line(&format!("daemon err: {e}")),
    }
}
