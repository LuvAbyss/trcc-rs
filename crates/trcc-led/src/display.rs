//! `FormLED.GetVal`: which readings the digits show per style, the unit icons, and the timed
//! rotation ("LunBo") between up to four readouts.

use crate::gen;
use crate::Engine;

/// Sensor values the digits can show. Temperatures are already in the unit to display.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Readings {
    pub cpu_temp: i32,
    pub cpu_mhz: i32,
    pub cpu_use: i32,
    pub cpu_power: i32,
    pub gpu_temp: i32,
    pub gpu_mhz: i32,
    pub gpu_use: i32,
    pub gpu_power: i32,
    /// Memory temperature in °C (converted here when Fahrenheit is selected).
    pub mem_temp: i32,
    pub mem_clock: i32,
    pub mem_used_mb: f32,
    /// Selected disk: temperature °C, load %, read and write rate.
    pub disk_temp: i32,
    pub disk_use: i32,
    pub disk_read: i32,
    pub disk_write: i32,
}

/// User options of the readout panel (persisted in [`crate::Settings`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayCfg {
    /// `myTempMode`/`myTextMode == 1`
    pub celsius: bool,
    /// `isLunBo`: rotate through the enabled readouts.
    pub rotate: bool,
    /// Seconds per readout while rotating.
    pub rotate_secs: u32,
    /// `LunBo1..4`: enabled readouts.
    pub show: [bool; 4],
    /// `memoryRatio` (DDR multiplier for the clock readout).
    pub memory_ratio: i32,
    pub hour24: bool,
    /// Week starts on Sunday.
    pub week_sun: bool,
}

impl Default for DisplayCfg {
    fn default() -> Self {
        DisplayCfg {
            celsius: true,
            rotate: false,
            rotate_secs: 2,
            show: [true, false, false, false],
            memory_ratio: 2,
            hour24: true,
            week_sun: true,
        }
    }
}

/// Local time for style 9 (`SetMyTimer`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Clock {
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    /// 0 = Sunday.
    pub weekday: i32,
}

/// Rotation state.
#[derive(Debug, Default)]
pub struct Display {
    count: u32,
    now: usize,
}

impl Display {
    /// Rotation: after `6 * secs` ticks move to the next enabled readout of `n`.
    fn step(&mut self, cfg: &DisplayCfg, n: usize) -> usize {
        self.count += 1;
        if self.count >= 6 * cfg.rotate_secs {
            self.count = 0;
            if let Some(i) = (self.now + 1..2 * n).find(|&i| cfg.show[i % n]) {
                self.now = i % n;
            }
        }
        self.now
    }

    /// The readout to show this tick, or `None` when nothing is enabled.
    fn pick(&mut self, cfg: &DisplayCfg, n: usize) -> Option<usize> {
        if cfg.rotate {
            Some(self.step(cfg, n))
        } else {
            (0..n).find(|&i| cfg.show[i])
        }
    }

    /// Set the digits and icons of `e` for this tick.
    pub fn update(&mut self, e: &mut Engine, r: &Readings, cfg: &DisplayCfg, clock: Clock) {
        let ids = &e.def.ids;
        let on = &mut e.on[..];
        let set = gen::set;
        let celsius = |on: &mut [bool]| {
            set(on, ids.SSD, cfg.celsius);
            set(on, ids.HSD, !cfg.celsius);
        };
        match e.def.style {
            2 => {
                for i in [ids.Cpu1, ids.Cpu2, ids.Gpu1, ids.Gpu2, ids.BFB, ids.BFB1] {
                    set(on, i, true);
                }
                celsius(on);
                set(on, ids.SSD1, cfg.celsius);
                set(on, ids.HSD1, !cfg.celsius);
                gen::numeral_cpu_gpu(ids, on, r.cpu_temp, r.cpu_use, r.gpu_temp, r.gpu_use);
            }
            3 => {
                set(on, ids.WATT, true);
                set(on, ids.BFB, true);
                if let Some(i) = self.pick(cfg, 2) {
                    set(on, ids.Cpu1, i == 0);
                    set(on, ids.Gpu1, i == 1);
                    celsius(on);
                    if i == 0 {
                        gen::numeral_watt_temp_use(ids, on, r.cpu_power, r.cpu_temp, r.cpu_use);
                    } else {
                        gen::numeral_watt_temp_use(ids, on, r.gpu_power, r.gpu_temp, r.gpu_use);
                    }
                }
            }
            4 if e.sub == 0 => match self.pick(cfg, 3) {
                Some(0) if cfg.celsius => gen::numeral_mode(ids, on, 0, r.mem_temp),
                Some(0) => gen::numeral_mode(ids, on, -1, r.mem_temp * 9 / 5 + 32),
                Some(1) => gen::numeral_mode(ids, on, 1, r.mem_clock * cfg.memory_ratio),
                Some(_) => gen::numeral_mode(ids, on, 2, (r.mem_used_mb / 1000.0) as i32),
                None => {}
            },
            10 if e.sub == 1 => match self.pick(cfg, 4) {
                Some(0) if cfg.celsius => gen::numeral_disk(ids, on, 0, r.disk_temp),
                Some(0) => gen::numeral_disk(ids, on, -1, r.disk_temp * 9 / 5 + 32),
                Some(1) => gen::numeral_disk(ids, on, 1, r.disk_use),
                Some(2) => gen::numeral_disk(ids, on, 2, r.disk_read),
                Some(_) => gen::numeral_disk(ids, on, 2, r.disk_write),
                None => {}
            },
            4 | 10 => {}
            5 | 6 | 11 => {
                for i in [ids.WATT, ids.MHz, ids.BFB] {
                    set(on, i, true);
                }
                if let Some(i) = self.pick(cfg, 2) {
                    set(on, ids.Cpu1, i == 0);
                    set(on, ids.Gpu1, i == 1);
                    celsius(on);
                    if i == 0 {
                        gen::numeral_temp_watt_mhz_use(
                            ids,
                            on,
                            r.cpu_temp,
                            r.cpu_power,
                            r.cpu_mhz,
                            r.cpu_use,
                        );
                    } else {
                        gen::numeral_temp_watt_mhz_use(
                            ids,
                            on,
                            r.gpu_temp,
                            r.gpu_power,
                            r.gpu_mhz,
                            r.gpu_use,
                        );
                    }
                }
            }
            7 => {
                set(on, ids.Cpu1, true);
                set(on, ids.Gpu1, true);
                celsius(on);
                set(on, ids.SSD1, cfg.celsius);
                set(on, ids.HSD1, !cfg.celsius);
                gen::numeral_new_cpu_gpu(ids, on, r.cpu_temp, r.gpu_temp);
            }
            8 => {
                if let Some(i) = self.pick(cfg, 4) {
                    set(on, ids.Cpu1, i == 0);
                    set(on, ids.Cpu2, i == 1);
                    set(on, ids.Gpu1, i == 2);
                    set(on, ids.Gpu2, i == 3);
                    let v = [r.cpu_temp, r.cpu_use, r.gpu_temp, r.gpu_use][i];
                    gen::numeral_new(ids, on, v);
                }
            }
            9 => {
                let mut h = clock.hour;
                if !cfg.hour24 {
                    h %= 12;
                    if h == 0 {
                        h = 12;
                    }
                }
                let mut w = clock.weekday;
                if !cfg.week_sun {
                    w = (w + 6) % 7;
                }
                gen::timer(ids, on, clock.month, clock.day, h, clock.minute, w);
            }
            12 => {}
            _ => {
                // style 1: fixed LED numbers (UCScreenLED field defaults)
                set(on, 0, true);
                set(on, 1, true);
                if let Some(i) = self.pick(cfg, 4) {
                    let cpu = i < 2;
                    set(on, 2, cpu);
                    set(on, 3, cpu);
                    set(on, 4, !cpu);
                    set(on, 5, !cpu);
                    let temp = i % 2 == 0;
                    set(on, 6, temp && cfg.celsius);
                    set(on, 7, temp && !cfg.celsius);
                    set(on, 8, !temp);
                    let v = [r.cpu_temp, r.cpu_use, r.gpu_temp, r.gpu_use][i];
                    gen::numeral(ids, on, v);
                }
            }
        }
    }
}
