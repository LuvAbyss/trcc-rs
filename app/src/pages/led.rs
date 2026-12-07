//! LED controller page (`FormLED`): live preview of the device's LEDs, lighting mode, colour,
//! brightness, per-channel settings on PA120/LF10-style devices, and the digit readout options.
//! A 150 ms tick drives `trcc_led::Engine` and pushes each frame to the device worker.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, Context, Entity, IntoElement, Render, Rgba, Window};
use trcc_led::{Clock, Display, Engine, Light, Mode, Readings, Settings};

use crate::devices::LedLink;
use crate::model::{Category, SensorHub};
use crate::theme;
use crate::widgets::{self, button, section_title, stepper, toggle, Slider, Toasts};

const MODES: [(Mode, &str); 6] = [
    (Mode::Static, "Static"),
    (Mode::Breathing, "Breathing"),
    (Mode::ColorCycle, "Colour cycle"),
    (Mode::Rainbow, "Rainbow"),
    (Mode::TempLinked, "Temp linked"),
    (Mode::LoadLinked, "Load linked"),
];

const PREVIEW: (f32, f32) = (560., 420.);

pub struct LedPage {
    hub: Entity<SensorHub>,
    toasts: Entity<Toasts>,
    serial: String,
    engine: Engine,
    display: Display,
    settings: Settings,
    /// Selected channel on styles 2/7.
    channel: usize,
    link: Option<LedLink>,
    rgb: [Entity<Slider>; 3],
    brightness: Entity<Slider>,
    /// Debounced save of the settings file.
    save_at: Option<Instant>,
}

impl LedPage {
    pub fn new(
        hub: Entity<SensorHub>,
        toasts: Entity<Toasts>,
        serial: String,
        pm: u32,
        cx: &mut Context<Self>,
    ) -> Self {
        let engine = Engine::for_pm(pm);
        let settings = settings_path(&serial)
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| Settings::parse(&b, engine.def.style))
            .unwrap_or_default();
        let rgb = [0, 1, 2].map(|_| cx.new(|_| Slider::new(0., 255.)));
        let brightness = cx.new(|_| Slider::new(0., 100.));
        for s in rgb.iter().chain([&brightness]) {
            cx.observe(s, |this: &mut Self, _, cx| this.sliders_changed(cx))
                .detach();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(trcc_led::TICK).await;
            if this.update(cx, |p, cx| p.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        let mut me = Self {
            hub,
            toasts,
            serial,
            engine,
            display: Display::default(),
            settings,
            channel: 0,
            link: None,
            rgb,
            brightness,
            save_at: None,
        };
        me.load_sliders(cx);
        me
    }

    /// Connect (or disconnect, with `None`) the controller behind this page.
    pub fn attach(&mut self, link: Option<LedLink>, cx: &mut Context<Self>) {
        self.link = link;
        cx.notify();
    }

    fn per_channel(&self) -> bool {
        self.engine.channels() > 0
    }

    /// The light the controls edit: the device light, or the selected channel's.
    fn light(&self) -> Light {
        if self.per_channel() {
            self.settings.channels[self.channel]
        } else {
            self.settings.light
        }
    }

    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Light)) {
        let l = if self.per_channel() {
            &mut self.settings.channels[self.channel]
        } else {
            &mut self.settings.light
        };
        let before = *l;
        f(l);
        if *l != before {
            self.changed(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.save_at = Some(Instant::now() + Duration::from_secs(1));
        cx.notify();
    }

    fn load_sliders(&mut self, cx: &mut Context<Self>) {
        let l = self.light();
        for (s, v) in self.rgb.iter().zip(l.rgb) {
            s.update(cx, |s, cx| {
                s.value = v as f32;
                cx.notify();
            });
        }
        self.brightness.update(cx, |s, cx| {
            s.value = l.brightness as f32;
            cx.notify();
        });
    }

    fn sliders_changed(&mut self, cx: &mut Context<Self>) {
        let rgb = [0, 1, 2].map(|i| self.rgb[i].read(cx).value as u8);
        let b = self.brightness.read(cx).value as u8;
        self.edit(cx, |l| {
            l.rgb = rgb;
            l.brightness = b;
        });
    }

    fn readings(&self, cx: &Context<Self>) -> Readings {
        let hub = self.hub.read(cx);
        let get = |c: Category, label: &str| {
            hub.by_category(c)
                .find(|s| s.label == label)
                .map(|s| s.value)
                .unwrap_or(0.0)
        };
        let f = |t: f64| {
            if self.settings.display.celsius {
                t
            } else {
                t * 9.0 / 5.0 + 32.0
            }
        };
        Readings {
            cpu_temp: f(get(Category::Cpu, "TEMP")) as i32,
            cpu_mhz: get(Category::Cpu, "Clock") as i32,
            cpu_use: get(Category::Cpu, "Usage") as i32,
            cpu_power: get(Category::Cpu, "Power") as i32,
            gpu_temp: f(get(Category::Gpu, "TEMP")) as i32,
            gpu_mhz: get(Category::Gpu, "Clock") as i32,
            gpu_use: get(Category::Gpu, "Usage") as i32,
            gpu_power: get(Category::Gpu, "Power") as i32,
            mem_temp: get(Category::Memory, "TEMP") as i32,
            mem_clock: get(Category::Memory, "Clock") as i32,
            mem_used_mb: hub
                .find("Physical Memory Used")
                .map_or(get(Category::Memory, "Usage") * 655.36, |s| s.value) as f32,
            disk_temp: get(Category::Hdd, "TEMP") as i32,
            disk_use: get(Category::Hdd, "Activity") as i32,
            disk_read: get(Category::Hdd, "Read") as i32,
            disk_write: get(Category::Hdd, "Write") as i32,
        }
    }

    /// `MyTimer_Event`: readout, effect, send.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let r = self.readings(cx);
        let hub = self.hub.read(cx);
        let get = |c: Category, label: &str| {
            hub.by_category(c)
                .find(|s| s.label == label)
                .map(|s| s.value as i32)
                .unwrap_or(0)
        };
        // linked modes follow memory on LC1, the disk on LF11, the CPU elsewhere (°C)
        let (temp, load) = match (self.engine.def.style, self.engine.sub) {
            (4, 0) => (
                get(Category::Memory, "TEMP"),
                get(Category::Memory, "Usage"),
            ),
            (10, 1) => (get(Category::Hdd, "TEMP"), get(Category::Hdd, "Activity")),
            _ => (get(Category::Cpu, "TEMP"), get(Category::Cpu, "Usage")),
        };
        let now = chrono::Local::now();
        use chrono::{Datelike, Timelike};
        let clock = Clock {
            month: now.month() as i32,
            day: now.day() as i32,
            hour: now.hour() as i32,
            minute: now.minute() as i32,
            weekday: now.weekday().num_days_from_sunday() as i32,
        };
        self.display
            .update(&mut self.engine, &r, &self.settings.display, clock);
        let colors = self
            .engine
            .tick(&self.settings.light, &self.settings.channels, temp, load);
        if let Some(link) = &self.link {
            if !link.push(colors) {
                self.link = None;
            }
        }
        if self.save_at.is_some_and(|t| Instant::now() >= t) {
            self.save_at = None;
            self.save(cx);
        }
        cx.notify();
    }

    fn save(&self, cx: &mut Context<Self>) {
        let Some(path) = settings_path(&self.serial) else {
            return;
        };
        let res = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, self.settings.to_bytes(self.engine.def.style)));
        if let Err(e) = res {
            let text = format!("Could not save LED settings: {e}");
            self.toasts.update(cx, |t, cx| t.push(text, cx));
        }
    }

    /// Labels of the selectable readouts for this style (`LunBo1..4`).
    fn readouts(&self) -> &'static [&'static str] {
        match (self.engine.def.style, self.engine.sub) {
            (1 | 8, _) => &["CPU temp", "CPU usage", "GPU temp", "GPU usage"],
            (3 | 5 | 6 | 11, _) => &["CPU", "GPU"],
            (4, 0) => &["Temperature", "Clock", "Used"],
            (10, 1) => &["Temperature", "Activity", "Read", "Write"],
            _ => &[],
        }
    }

    fn render_preview(&self) -> impl IntoElement {
        let def = self.engine.def;
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for p in def.pos {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0] + p[2]);
            y1 = y1.max(p[1] + p[3]);
        }
        let (w, h) = ((x1 - x0).max(1) as f32, (y1 - y0).max(1) as f32);
        let k = (PREVIEW.0 / w).min(PREVIEW.1 / h);
        let (ox, oy) = ((PREVIEW.0 - w * k) / 2., (PREVIEW.1 - h * k) / 2.);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .relative()
                    .w(px(PREVIEW.0 + 40.))
                    .h(px(PREVIEW.1 + 40.))
                    .rounded(theme::RADIUS_CARD)
                    .bg(theme::BG)
                    .border_1()
                    .border_color(theme::BORDER)
                    .children(def.pos.iter().enumerate().map(|(i, p)| {
                        let on = self.engine.on.get(i).copied().unwrap_or(false);
                        let c = self.engine.color.get(i).copied().unwrap_or_default();
                        let fill = if on {
                            led_rgba(c)
                        } else {
                            gpui::rgba(0xFFFFFF14)
                        };
                        let (pw, ph) = ((p[2] as f32 * k).max(2.), (p[3] as f32 * k).max(2.));
                        div()
                            .absolute()
                            .left(px(20. + ox + (p[0] - x0) as f32 * k))
                            .top(px(20. + oy + (p[1] - y0) as f32 * k))
                            .w(px(pw))
                            .h(px(ph))
                            .rounded(px((pw.min(ph) * 0.3).min(6.)))
                            .bg(fill)
                    })),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::TEXT_DIM)
                    .child(format!(
                        "Style {}{} · {} LEDs",
                        def.style,
                        if self.engine.sub > 0 {
                            format!(" sub {}", self.engine.sub)
                        } else {
                            String::new()
                        },
                        def.on.len()
                    )),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let l = self.light();
        let channels = self.engine.channels();
        let disp = self.settings.display;
        let readouts = self.readouts();
        let style = self.engine.def.style;
        let row = || div().flex().items_center().gap_3().text_size(px(13.));
        div()
            .id("led-controls")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .rounded(theme::RADIUS_CARD)
            .border_1()
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .overflow_y_scroll()
            .when(channels > 0, |d| {
                d.child(section_title("Channel"))
                    .child(div().flex().gap_2().children((0..channels).map(|c| {
                        button(("chan", c), format!("Zone {}", c + 1), c == self.channel).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.channel = c;
                                this.load_sliders(cx);
                                cx.notify();
                            }),
                        )
                    })))
            })
            .child(section_title("Lighting mode"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(MODES.iter().map(|&(m, label)| {
                        button(("mode", m.index() as usize), label, l.mode == m).on_click(
                            cx.listener(move |this, _, _, cx| this.edit(cx, |l| l.mode = m)),
                        )
                    })),
            )
            .child(section_title("Colour"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(theme::SWATCHES.iter().map(|&c| {
                        let rgb = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
                        div()
                            .id(("led-sw", c as usize))
                            .size(px(22.))
                            .rounded(px(5.))
                            .bg(widgets::rgb_hex(c))
                            .border_2()
                            .border_color(if l.rgb == rgb {
                                theme::ACCENT
                            } else {
                                theme::BORDER
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(cx, |l| l.rgb = rgb);
                                this.load_sliders(cx);
                            }))
                    })),
            )
            .children(["R", "G", "B"].into_iter().enumerate().map(|(i, name)| {
                row()
                    .child(div().w(px(14.)).text_color(theme::TEXT_DIM).child(name))
                    .child(div().flex_1().child(self.rgb[i].clone()))
                    .child(
                        div()
                            .w(px(32.))
                            .text_color(theme::ACCENT)
                            .child(l.rgb[i].to_string()),
                    )
            }))
            .child(
                row()
                    .child(
                        div()
                            .w(px(80.))
                            .text_color(theme::TEXT_DIM)
                            .child("Brightness"),
                    )
                    .child(div().flex_1().child(self.brightness.clone()))
                    .child(
                        div()
                            .w(px(40.))
                            .text_color(theme::ACCENT)
                            .child(format!("{}%", l.brightness)),
                    ),
            )
            .child(
                row()
                    .child(div().w(px(80.)).text_color(theme::TEXT_DIM).child("Power"))
                    .child(toggle(
                        "led-power",
                        l.on,
                        cx.listener(|this, _, _, cx| this.edit(cx, |l| l.on = !l.on)),
                    )),
            )
            .when(style != 12, |d| {
                d.child(section_title("Readout")).child(
                    row()
                        .child(div().w(px(80.)).text_color(theme::TEXT_DIM).child("Unit"))
                        .child(button("unit-c", "°C", disp.celsius).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.settings.display.celsius = true;
                                this.changed(cx);
                            },
                        )))
                        .child(button("unit-f", "°F", !disp.celsius).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.settings.display.celsius = false;
                                this.changed(cx);
                            },
                        ))),
                )
            })
            .when(!readouts.is_empty(), |d| {
                d.child(
                    row()
                        .child(div().w(px(80.)).text_color(theme::TEXT_DIM).child("Show"))
                        .child(div().flex().flex_wrap().gap_2().children(
                            readouts.iter().enumerate().map(|(i, &label)| {
                                button(("readout", i), label, disp.show[i]).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let d = &mut this.settings.display;
                                        if d.rotate {
                                            d.show[i] = !d.show[i];
                                            if !d.show.iter().any(|&b| b) {
                                                d.show[i] = true;
                                            }
                                        } else {
                                            d.show = [false; 4];
                                            d.show[i] = true;
                                        }
                                        this.changed(cx);
                                    },
                                ))
                            }),
                        )),
                )
                .child(
                    row()
                        .child(div().w(px(80.)).text_color(theme::TEXT_DIM).child("Rotate"))
                        .child(toggle(
                            "led-rotate",
                            disp.rotate,
                            cx.listener(|this, _, _, cx| {
                                this.settings.display.rotate = !this.settings.display.rotate;
                                this.changed(cx);
                            }),
                        ))
                        .when(disp.rotate, |d| {
                            d.child(stepper(
                                "rot",
                                "s",
                                disp.rotate_secs.to_string(),
                                cx.listener(|this, step: &i32, _, cx| {
                                    let s = &mut this.settings.display.rotate_secs;
                                    *s = (*s as i32 + step).clamp(1, 60) as u32;
                                    this.changed(cx);
                                }),
                            ))
                        }),
                )
            })
            .when(style == 9, |d| {
                d.child(
                    row()
                        .child(div().w(px(80.)).text_color(theme::TEXT_DIM).child("Clock"))
                        .child(button("h24", "24 h", disp.hour24).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.settings.display.hour24 = !this.settings.display.hour24;
                                this.changed(cx);
                            },
                        )))
                        .child(
                            button("wsun", "Week starts Sunday", disp.week_sun).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.settings.display.week_sun =
                                        !this.settings.display.week_sun;
                                    this.changed(cx);
                                }),
                            ),
                        ),
                )
            })
    }
}

impl Render for LedPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .gap_5()
            .px_6()
            .py_4()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.render_preview()),
            )
            .child(self.render_controls(cx))
    }
}

/// LED colours are dim at low brightness; lift them a little so the preview stays readable.
fn led_rgba(c: [u8; 3]) -> Rgba {
    let m = c.iter().copied().max().unwrap_or(0).max(1) as f32;
    let lift = (255.0 / m).min(1.6);
    let ch = |v: u8| (v as f32 * lift / 255.0).min(1.0);
    Rgba {
        r: ch(c[0]),
        g: ch(c[1]),
        b: ch(c[2]),
        a: 1.0,
    }
}

/// `%APPDATA%\trcc-rs\led\<serial>.bin`, same byte format as TRCC's `Data\Digital\Setting` files.
fn settings_path(serial: &str) -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    let name: String = serial
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Some(base.join("trcc-rs").join("led").join(format!("{name}.bin")))
}
