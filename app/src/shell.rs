//! Window chrome, device-first: a glass top bar (tabs + one chip per connected device + window
//! controls), a Home grid of device cards with a live sensor glance, a device header with a back
//! button, animated page switching, shortcut overlay and toasts.

use gpui::{
    actions, div, linear_color_stop, linear_gradient, prelude::*, px, AnimationExt as _,
    AnyElement, AnyView, App, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, Render,
    SharedString, Window, WindowControlArea,
};

use std::collections::HashMap;

use crate::devices::{Devices, Entry, Kind};
use crate::model::{Category, SensorHub};
use crate::pages::{dashboard::DashboardPage, lcd::LcdPage, led::LedPage, InfoPage};
use crate::theme;
use crate::widgets::{Toasts, Tooltip};

actions!(
    trcc,
    [
        NextPage,
        PrevPage,
        ToggleHelp,
        SaveTheme,
        CloseOverlay,
        Quit
    ]
);

enum PageView {
    Home,
    Dashboard(Entity<DashboardPage>),
    Lcd(Entity<LcdPage>),
    Led(Entity<LedPage>),
    Info(Entity<InfoPage>),
}

impl PageView {
    fn view(&self) -> Option<AnyView> {
        Some(match self {
            PageView::Home => return None,
            PageView::Dashboard(e) => e.clone().into(),
            PageView::Lcd(e) => e.clone().into(),
            PageView::Led(e) => e.clone().into(),
            PageView::Info(e) => e.clone().into(),
        })
    }
}

struct Page {
    /// "home", "system", "about", or the device serial.
    key: String,
    label: SharedString,
    view: PageView,
    /// Set for device pages.
    device: Option<Entry>,
}

const HOME: usize = 0;
const SENSORS: usize = 1;

pub struct Shell {
    hub: Entity<SensorHub>,
    devices: Entity<Devices>,
    /// Device pages kept across unplug/replug, by serial.
    cache: HashMap<String, PageView>,
    pages: Vec<Page>,
    active: usize,
    /// Bumped on every page switch so the enter animation restarts.
    generation: usize,
    help: bool,
    toasts: Entity<Toasts>,
    focus: FocusHandle,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = cx.new(SensorHub::new);
        cx.observe(&hub, |this, _, cx| {
            if this.active == HOME {
                cx.notify();
            }
        })
        .detach();
        let toasts = cx.new(|_| Toasts::default());
        let pages = vec![
            Page { key: "home".into(), label: "Home".into(), view: PageView::Home, device: None },
            Page {
                key: "system".into(),
                label: "Sensors".into(),
                view: PageView::Dashboard(cx.new(|cx| DashboardPage::new(hub.clone(), toasts.clone(), cx))),
                device: None,
            },
            Page {
                key: "about".into(),
                label: "About".into(),
                view: PageView::Info(cx.new(|_| InfoPage {
                    title: "TRCC Control Center".into(),
                    lines: vec![
                        format!("Version {} · native Rust rewrite", env!("CARGO_PKG_VERSION")).into(),
                        "Devices appear on Home as soon as they are plugged in; click a card to configure it.".into(),
                        "Drop an image on an LCD preview to use it as the background.".into(),
                        "Press F1 for keyboard shortcuts.".into(),
                        "Closing the window keeps TRCC running in the tray.".into(),
                    ],
                    autostart: Some((crate::autostart::enabled(), None)),
                })),
                device: None,
            },
        ];
        let focus = cx.focus_handle();
        window.focus(&focus);
        let devices = cx.new(Devices::new);
        cx.observe(&devices, |this, _, cx| this.sync_devices(cx))
            .detach();
        let mut me = Self {
            hub,
            devices,
            cache: HashMap::new(),
            pages,
            active: HOME,
            generation: 0,
            help: false,
            toasts,
            focus,
        };
        me.sync_devices(cx);
        // Dev aid: TRCC_PAGE=<n> opens page n on launch.
        if let Some(n) = std::env::var("TRCC_PAGE")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&n: &usize| n < me.pages.len())
        {
            me.active = n;
        }
        me
    }

    /// Rebuild the device pages (between Sensors and About) from the device manager.
    fn sync_devices(&mut self, cx: &mut Context<Self>) {
        let active_key = self.pages[self.active].key.clone();
        let entries = self.devices.read(cx).list.clone();
        if let Some(name) = self.devices.update(cx, |d, _| d.last_removed.take()) {
            self.toasts
                .update(cx, |t, cx| t.push(format!("{name} disconnected"), cx));
        }
        let about = self.pages.pop().expect("about page");
        let mut old = std::mem::take(&mut self.pages).into_iter();
        let mut pages: Vec<Page> = old.by_ref().take(2).collect();
        for p in old {
            self.cache.insert(p.key, p.view);
        }
        for e in entries {
            let view = match self.cache.remove(&e.serial) {
                Some(v) => v,
                None => {
                    self.toasts
                        .update(cx, |t, cx| t.push(format!("{} connected", e.name), cx));
                    self.page_for(&e.name, &e.serial, &e.kind, cx)
                }
            };
            match (&view, &e.kind) {
                (PageView::Lcd(page), Kind::Lcd { link, .. }) => {
                    let link = link.clone();
                    page.update(cx, |p, cx| p.attach(link, cx));
                }
                (PageView::Led(page), Kind::Led { link, .. }) => {
                    let link = link.clone();
                    page.update(cx, |p, cx| p.attach(link, cx));
                }
                _ => {}
            }
            pages.push(Page {
                key: e.serial.clone(),
                label: e.name.clone(),
                view,
                device: Some(e),
            });
        }
        pages.push(about);
        self.pages = pages;
        let active = self
            .pages
            .iter()
            .position(|p| p.key == active_key)
            .unwrap_or(HOME);
        if active != self.active || active_key != self.pages[active].key {
            self.active = active;
            self.generation += 1;
        }
        cx.notify();
    }

    fn page_for(
        &mut self,
        name: &SharedString,
        serial: &str,
        kind: &Kind,
        cx: &mut Context<Self>,
    ) -> PageView {
        let (hub, toasts) = (self.hub.clone(), self.toasts.clone());
        match kind {
            Kind::Lcd { panel, .. } => {
                let (w, h) = (panel.width, panel.height);
                let dir = panel.default_direction();
                PageView::Lcd(cx.new(|cx| {
                    let mut p = LcdPage::new(hub, toasts, w, h, cx);
                    p.set_angle(dir);
                    p
                }))
            }
            Kind::Led { pm, .. } => {
                let (pm, serial) = (*pm, serial.to_owned());
                PageView::Led(cx.new(|cx| LedPage::new(hub, toasts, serial, pm, cx)))
            }
            Kind::Secondary => PageView::Info(cx.new(|_| InfoPage {
                title: name.clone(),
                lines: vec!["Secondary screen (0418:5304) detected. The original drove it through TRCCLCDAPP.exe; not ported yet.".into()],
                autostart: None,
            })),
        }
    }

    fn go(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.pages.len() && i != self.active {
            self.active = i;
            self.generation += 1;
            cx.notify();
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.secondary() {
            if let Ok(n) = k.key.parse::<usize>() {
                if (1..=9).contains(&n) {
                    self.go(n - 1, cx);
                    cx.stop_propagation();
                }
            }
        }
    }

    fn render_topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let last = self.pages.len() - 1;
        let tab = |i: usize, p: &Page, cx: &mut Context<Self>| {
            let active = i == self.active;
            let device = p.device.as_ref();
            let tip: SharedString = format!("{}  (Ctrl+{})", p.label, i + 1).into();
            div()
                .id(("tab", i))
                .h(px(32.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_full()
                .text_size(px(13.))
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(theme::SURFACE_HOVER).text_color(theme::TEXT)
                })
                .when(!active, |d| {
                    d.text_color(theme::TEXT_DIM)
                        .hover(|s| s.bg(theme::SURFACE_DARK).text_color(theme::TEXT))
                })
                .when_some(device, |d, e| d.child(status_dot(e)))
                .child(
                    div()
                        .max_w(px(220.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(p.label.clone()),
                )
                .tooltip(move |_, cx| Tooltip::view(tip.clone(), cx))
                .on_click(cx.listener(move |this, _, _, cx| this.go(i, cx)))
        };
        let devices: Vec<AnyElement> = self.pages[2..last]
            .iter()
            .enumerate()
            .map(|(k, p)| tab(k + 2, p, cx).into_any_element())
            .collect();
        let has_devices = !devices.is_empty();
        div()
            .id("topbar")
            .h(px(56.))
            .flex_none()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(theme::BORDER)
            .window_control_area(WindowControlArea::Drag)
            .on_click(|e, w, _| {
                if e.click_count() == 2 {
                    w.zoom_window();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pr_4()
                    .child(div().size(px(22.)).rounded(px(7.)).bg(linear_gradient(
                        135.,
                        linear_color_stop(theme::ACCENT, 0.),
                        linear_color_stop(theme::PURPLE, 1.),
                    )))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("TRCC"),
                    ),
            )
            .child(tab(HOME, &self.pages[HOME], cx))
            .child(tab(SENSORS, &self.pages[SENSORS], cx))
            .when(has_devices, |d| {
                d.child(div().w(px(1.)).h(px(20.)).mx_2().bg(theme::BORDER_STRONG))
            })
            .children(devices)
            .child(div().flex_1())
            .child(window_btn(
                "about",
                "ⓘ",
                "About",
                self.active == last,
                cx.listener(move |this, _, _, cx| this.go(last, cx)),
            ))
            .child(window_btn(
                "help",
                "?",
                "Shortcuts (F1)",
                self.help,
                cx.listener(|this, _, _, cx| {
                    this.help = !this.help;
                    cx.notify();
                }),
            ))
            .child(div().w(px(8.)))
            .child(window_btn("min", "—", "Minimize", false, |_, w, _| {
                w.minimize_window()
            }))
            .child(window_btn(
                "max",
                if window.is_maximized() { "❐" } else { "☐" },
                "Maximize",
                false,
                |_, w, _| w.zoom_window(),
            ))
            .child(window_btn("close", "✕", "Close to tray", false, |_, _, _| {
                crate::tray::hide()
            }))
    }

    /// Back button, device name, kind and link state above a device page.
    fn render_device_header(&self, e: &Entry, cx: &mut Context<Self>) -> impl IntoElement {
        let (live, kind) = device_meta(e);
        div()
            .flex_none()
            .px_6()
            .pt_5()
            .pb_1()
            .flex()
            .items_center()
            .gap_4()
            .child(
                div()
                    .id("back")
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme::SURFACE_DARK)
                    .text_size(px(16.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::SURFACE_HOVER))
                    .tooltip(|_, cx| Tooltip::view("Back to Home  (Ctrl+1)", cx))
                    .on_click(cx.listener(|this, _, _, cx| this.go(HOME, cx)))
                    .child("←"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(e.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::TEXT_DIM)
                            .child(kind),
                    ),
            )
            .child(div().flex_1())
            .child(live_pill(live))
    }

    fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let pick =
            |c: Category, label: &str| hub.by_category(c).find(|s| s.label == label).cloned();
        let glance = [
            ("CPU temperature", pick(Category::Cpu, "TEMP"), theme::CPU),
            ("CPU load", pick(Category::Cpu, "Usage"), theme::CPU),
            ("GPU temperature", pick(Category::Gpu, "TEMP"), theme::GPU),
            ("GPU load", pick(Category::Gpu, "Usage"), theme::GPU),
        ];
        let last = self.pages.len() - 1;
        let devices: Vec<AnyElement> = self.pages[2..last]
            .iter()
            .enumerate()
            .filter_map(|(k, p)| {
                p.device
                    .as_ref()
                    .map(|e| device_card(k + 2, e, cx).into_any_element())
            })
            .collect();
        let n = devices.len();
        div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .flex()
                    .gap_4()
                    .children(glance.into_iter().map(|(label, s, color)| {
                        let (value, unit, level) = s.map_or(("–".to_string(), "", 0.0), |s| {
                            (format!("{}", s.value.round() as i64), s.unit, s.level())
                        });
                        div()
                            .flex_1()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .rounded(theme::RADIUS_CARD)
                            .bg(theme::SURFACE)
                            .border_1()
                            .border_color(theme::BORDER)
                            .child(div().text_size(px(12.)).text_color(theme::TEXT_DIM).child(label))
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap_1()
                                    .child(div().text_size(px(30.)).font_weight(gpui::FontWeight::SEMIBOLD).child(value))
                                    .child(div().text_size(px(14.)).text_color(theme::TEXT_DIM).child(unit)),
                            )
                            .child(
                                div()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(theme::BG)
                                    .child(div().h_full().rounded_full().bg(color).w(gpui::relative(level))),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_3()
                    .child(div().text_size(px(20.)).font_weight(gpui::FontWeight::SEMIBOLD).child("Devices"))
                    .child(div().text_size(px(13.)).text_color(theme::TEXT_DIM).child(match n {
                        0 => "none connected".to_string(),
                        1 => "1 connected".to_string(),
                        n => format!("{n} connected"),
                    })),
            )
            .when(n == 0, |d| {
                d.child(
                    div()
                        .h(px(240.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .rounded(theme::RADIUS_CARD)
                        .border_2()
                        .border_dashed()
                        .border_color(theme::BORDER_STRONG)
                        .child(div().text_size(px(34.)).text_color(theme::TEXT_FAINT).child("⌁"))
                        .child(div().text_size(px(15.)).child("No device connected"))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme::TEXT_DIM)
                                .child("Plug in a Thermalright LCD or LED cooler. It shows up here automatically."),
                        ),
                )
            })
            .child(div().flex().flex_wrap().gap_4().children(devices))
            .with_animation(("home", self.generation), theme::enter(320), |d, t| d.opacity(t))
    }

    fn render_help(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: [(&str, &str); 9] = [
            ("Ctrl + 1…9", "Jump to tab (1 = Home)"),
            ("Ctrl + Tab / Ctrl + Shift + Tab", "Next / previous tab"),
            ("Ctrl + S", "Save working LCD theme"),
            ("Click / drag on preview", "Select and move an element"),
            ("Arrow keys (Shift = ×10)", "Nudge selected element"),
            ("Delete", "Remove selected element"),
            ("Ctrl + D", "Duplicate selected element"),
            ("Drop image on preview", "Set background"),
            ("Esc / F1", "Close this panel"),
        ];
        div()
            .id("help-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::SCRIM)
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.help = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("help")
                    .w(px(540.))
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .rounded(theme::RADIUS_CARD)
                    .bg(theme::RAISED)
                    .border_1()
                    .border_color(theme::BORDER_STRONG)
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .pb_3()
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Keyboard & mouse"),
                    )
                    .children(rows.iter().map(|(k, v)| {
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .py(px(7.))
                            .text_size(px(13.))
                            .child(div().text_color(theme::TEXT_DIM).child(*v))
                            .child(
                                div()
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(theme::SURFACE_DARK)
                                    .border_1()
                                    .border_color(theme::BORDER)
                                    .text_size(px(12.))
                                    .child(*k),
                            )
                    }))
                    .with_animation("help-in", theme::enter(240), |d, t| {
                        d.opacity(t).mt(px((1. - t) * 20.))
                    }),
            )
    }
}

/// `(live, "LCD · 320×240")` for a device entry.
fn device_meta(e: &Entry) -> (bool, String) {
    match &e.kind {
        Kind::Lcd { panel, link } => (
            link.as_ref().is_some_and(|l| l.alive()),
            format!("LCD · {}×{}", panel.width, panel.height),
        ),
        Kind::Led { pm, link } => {
            let (style, _) = trcc_led::style_for(*pm);
            (
                link.as_ref().is_some_and(|l| l.alive()),
                format!("LED controller · style {style}"),
            )
        }
        Kind::Secondary => (false, "Secondary screen".into()),
    }
}

fn status_dot(e: &Entry) -> impl IntoElement {
    let live = device_meta(e).0;
    div()
        .size(px(7.))
        .rounded_full()
        .bg(if live { theme::OK } else { theme::TEXT_FAINT })
}

fn live_pill(live: bool) -> impl IntoElement {
    div()
        .h(px(28.))
        .px_3()
        .flex()
        .items_center()
        .gap_2()
        .rounded_full()
        .bg(if live {
            gpui::Rgba {
                a: 0.12,
                ..theme::OK
            }
        } else {
            theme::SURFACE_DARK
        })
        .text_size(px(12.))
        .text_color(if live { theme::OK } else { theme::TEXT_DIM })
        .child(div().size(px(7.)).rounded_full().bg(if live {
            theme::OK
        } else {
            theme::TEXT_FAINT
        }))
        .child(if live {
            "Live on device"
        } else {
            "Preview only"
        })
}

/// Home card: a stylised picture of the device, its name and state. Click opens it.
fn device_card(i: usize, e: &Entry, cx: &mut Context<Shell>) -> impl IntoElement {
    let (live, kind) = device_meta(e);
    let art: AnyElement = match &e.kind {
        Kind::Lcd { panel, .. } => {
            let (w, h) = (panel.width as f32, panel.height as f32);
            let k = (200. / w).min(96. / h);
            div()
                .w(px(w * k))
                .h(px(h * k))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::BORDER_STRONG)
                .bg(linear_gradient(
                    135.,
                    linear_color_stop(
                        gpui::Rgba {
                            a: 0.55,
                            ..theme::ACCENT
                        },
                        0.,
                    ),
                    linear_color_stop(
                        gpui::Rgba {
                            a: 0.35,
                            ..theme::PINK
                        },
                        1.,
                    ),
                ))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .child(format!("{}×{}", panel.width, panel.height))
                .into_any_element()
        }
        Kind::Led { .. } => div()
            .flex()
            .gap(px(6.))
            .children((0..10).map(|j| {
                let c = trcc_led::hue(j * 70);
                div()
                    .size(px(12.))
                    .rounded_full()
                    .bg(gpui::rgb(u32::from_be_bytes([0, c[0], c[1], c[2]])))
            }))
            .into_any_element(),
        Kind::Secondary => div()
            .text_size(px(30.))
            .text_color(theme::TEXT_FAINT)
            .child("▭")
            .into_any_element(),
    };
    div()
        .id(("card", i))
        .w(px(300.))
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .rounded(theme::RADIUS_CARD)
        .bg(theme::SURFACE)
        .border_1()
        .border_color(theme::BORDER)
        .cursor_pointer()
        .hover(|s| s.bg(theme::SURFACE_DARK).border_color(theme::ACCENT))
        .active(|s| s.opacity(0.9))
        .on_click(cx.listener(move |this, _, _, cx| this.go(i, cx)))
        .child(
            div()
                .h(px(128.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(12.))
                .bg(theme::BG)
                .child(art),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(e.name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.))
                                .text_color(theme::TEXT_DIM)
                                .child(kind)
                                .child(div().size(px(6.)).rounded_full().bg(if live { theme::OK } else { theme::TEXT_FAINT }))
                                .child(if live { "Live" } else { "Preview only" }),
                        ),
                ),
        )
}

fn window_btn(
    id: &'static str,
    glyph: &'static str,
    tip: &'static str,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_size(px(14.))
        .text_color(if active { theme::TEXT } else { theme::TEXT_DIM })
        .when(active, |d| d.bg(theme::SURFACE_HOVER))
        .cursor_pointer()
        .hover(move |s| {
            s.bg(if id == "close" {
                theme::DANGER
            } else {
                theme::SURFACE_HOVER
            })
            .text_color(theme::TEXT)
        })
        .tooltip(move |_, cx| Tooltip::view(tip, cx))
        .on_click(on_click)
        .child(glyph)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gen = self.generation;
        let page = &self.pages[self.active];
        let body: AnyElement = match page.view.view() {
            None => self.render_home(cx).into_any_element(),
            Some(view) => {
                let header = page
                    .device
                    .clone()
                    .map(|e| self.render_device_header(&e, cx));
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children(header)
                    .child(div().flex_1().min_h_0().child(view))
                    .with_animation(("page", gen), theme::enter(300), |d, t| {
                        d.opacity(t).mt(px((1. - t) * 12.))
                    })
                    .into_any_element()
            }
        };
        div()
            .id("root")
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| {
                let n = (this.active + 1) % this.pages.len();
                this.go(n, cx)
            }))
            .on_action(cx.listener(|this, _: &PrevPage, _, cx| {
                let n = (this.active + this.pages.len() - 1) % this.pages.len();
                this.go(n, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleHelp, _, cx| {
                this.help = !this.help;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, _, cx| {
                if this.help {
                    this.help = false;
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &SaveTheme, _, cx| {
                if let PageView::Lcd(p) = &this.pages[this.active].view {
                    p.update(cx, |p, cx| p.save(cx));
                } else {
                    this.toasts
                        .update(cx, |t, cx| t.push("Open an LCD device to save a theme", cx));
                }
            }))
            .size_full()
            .font_family(theme::FONT)
            .text_color(theme::TEXT)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(theme::WINDOW)
                    .rounded(theme::RADIUS_WINDOW)
                    .border_1()
                    .border_color(theme::BORDER_STRONG)
                    .overflow_hidden()
                    .child(self.render_topbar(window, cx))
                    .child(div().flex_1().min_h_0().child(body))
                    .child(self.toasts.clone())
                    .when(self.help, |d| d.child(self.render_help(cx))),
            )
    }
}
