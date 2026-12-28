//! Lightweight real-world telemetry sampler (CPU, RAM, battery, local solar clock).
//! Runs once per second with zero external crates via direct kernel32 calls.
#![allow(unsafe_op_in_unsafe_fn)]

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FileTime {
    low: u32,
    high: u32,
}

impl FileTime {
    fn u64(self) -> u64 {
        (self.high as u64) << 32 | self.low as u64
    }
}

#[repr(C)]
#[derive(Copy, Clone)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    fn GetLocalTime(st: *mut SystemTime);
}

#[derive(Copy, Clone, Debug)]
pub struct WorldState {
    pub cpu: f32,         // 0.0..=1.0 smoothed
    pub ram: f32,         // 0.0..=1.0
    pub battery: f32,     // 0.0..=1.0 (1.0 if desktop/unknown)
    pub on_ac: bool,
    pub solar_phase: f32, // 0.0..=1.0 local day cycle (0.5 = solar noon)
    pub hour: u16,
    pub minute: u16,
}

impl Default for WorldState {
    fn default() -> Self {
        Self { cpu: 0.15, ram: 0.45, battery: 1.0, on_ac: true, solar_phase: 0.5, hour: 12, minute: 0 }
    }
}

pub struct Sampler {
    prev_idle: u64,
    prev_total: u64,
    pub state: WorldState,
}

impl Sampler {
    pub fn new() -> Self {
        let mut s = Self { prev_idle: 0, prev_total: 0, state: WorldState::default() };
        s.poll();
        s
    }

    pub fn poll(&mut self) -> WorldState {
        unsafe {
            // CPU delta
            let (mut idle, mut kern, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
            if GetSystemTimes(&mut idle, &mut kern, &mut user) != 0 {
                let i = idle.u64();
                let t = kern.u64().saturating_add(user.u64());
                if self.prev_total > 0 && t > self.prev_total {
                    let di = i.saturating_sub(self.prev_idle) as f32;
                    let dt = (t - self.prev_total) as f32;
                    let raw = (1.0 - di / dt).clamp(0.0, 1.0);
                    self.state.cpu = self.state.cpu * 0.65 + raw * 0.35;
                }
                self.prev_idle = i;
                self.prev_total = t;
            }

            // RAM
            let mut ms = MemoryStatusEx {
                dw_length: size_of::<MemoryStatusEx>() as u32,
                dw_memory_load: 0,
                ull_total_phys: 0,
                ull_avail_phys: 0,
                ull_total_page_file: 0,
                ull_avail_page_file: 0,
                ull_total_virtual: 0,
                ull_avail_virtual: 0,
                ull_avail_extended_virtual: 0,
            };
            if GlobalMemoryStatusEx(&mut ms) != 0 {
                let raw = (ms.dw_memory_load as f32 / 100.0).clamp(0.0, 1.0);
                self.state.ram = self.state.ram * 0.7 + raw * 0.3;
            }

            // Battery
            let mut ps = SystemPowerStatus::default();
            if GetSystemPowerStatus(&mut ps) != 0 {
                self.state.on_ac = ps.ac_line_status != 0;
                self.state.battery = if ps.battery_life_percent <= 100 {
                    ps.battery_life_percent as f32 / 100.0
                } else {
                    1.0
                };
            }

            // Local solar phase
            let mut st = SystemTime::default();
            GetLocalTime(&mut st);
            self.state.hour = st.hour;
            self.state.minute = st.minute;
            let secs = st.hour as f32 * 3600.0 + st.minute as f32 * 60.0 + st.second as f32;
            self.state.solar_phase = (secs / 86400.0).clamp(0.0, 1.0);
        }
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_reads_sane_metrics() {
        let mut s = Sampler::new();
        let w = s.poll();
        assert!((0.0..=1.0).contains(&w.cpu));
        assert!((0.0..=1.0).contains(&w.ram));
        assert!((0.0..=1.0).contains(&w.battery));
        assert!((0.0..=1.0).contains(&w.solar_phase));
        assert!(w.hour < 24 && w.minute < 60);
    }
}
