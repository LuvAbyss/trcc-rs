//! UI-facing data model; the views only depend on these types. Sensors come from
//! `trcc-sensors` (TRCC's HWiNFO helper), or a mock under `TRCC_DEMO`.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{Context, Rgba, SharedString};
use trcc_sensors::{Kind, Reading, Sensors};

use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Cpu,
    Gpu,
    Memory,
    Hdd,
    Network,
    Fan,
    /// Motherboard and everything else HWiNFO reports; no default card.
    Board,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Category::Cpu,
        Category::Gpu,
        Category::Memory,
        Category::Hdd,
        Category::Network,
        Category::Fan,
        Category::Board,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Cpu => "CPU",
            Category::Gpu => "GPU",
            Category::Memory => "Memory",
            Category::Hdd => "HDD",
            Category::Network => "Network",
            Category::Fan => "FAN",
            Category::Board => "Board",
        }
    }

    pub fn color(self) -> Rgba {
        match self {
            Category::Cpu => theme::CPU,
            Category::Gpu => theme::GPU,
            Category::Memory => theme::MEMORY,
            Category::Hdd => theme::HDD,
            Category::Network => theme::NETWORK,
            Category::Fan => theme::FAN,
            Category::Board => theme::PURPLE,
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Category::Cpu => "▣",
            Category::Gpu => "▤",
            Category::Memory => "▥",
            Category::Hdd => "◫",
            Category::Network => "⇅",
            Category::Fan => "✻",
            Category::Board => "▦",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sensor {
    pub id: usize,
    pub category: Category,
    pub label: SharedString,
    pub unit: &'static str,
    pub value: f64,
    /// Typical maximum, used for level bars and the mock random walk.
    pub max: f64,
    /// Last values, oldest first, for sparklines.
    pub history: Vec<f64>,
}

impl Sensor {
    pub fn display(&self) -> String {
        format!("{}{}", self.value.round() as i64, self.unit)
    }

    pub fn level(&self) -> f32 {
        if self.max <= 0.0 {
            0.0
        } else {
            (self.value / self.max).clamp(0.0, 1.0) as f32
        }
    }
}

/// One default card slot (UCSystemInfoOptions.InitUCSystemInfoOptionsOneVal) and the HWiNFO
/// names it takes, first match wins (FormSystemInfo.GetSystemInfo). A trailing `*` matches
/// names containing the rest.
struct Slot {
    category: Category,
    label: &'static str,
    unit: &'static str,
    /// Mock starting value for `TRCC_DEMO`.
    mock: f64,
    max: f64,
    names: &'static [(&'static str, Kind)],
}

const fn slot(
    category: Category,
    label: &'static str,
    unit: &'static str,
    mock: f64,
    max: f64,
    names: &'static [(&'static str, Kind)],
) -> Slot {
    Slot { category, label, unit, mock, max, names }
}

use Category as C;
use Kind as K;

/// Ids 0..SLOTS.len() are stable: LCD themes and the LED readout refer to them.
const SLOTS: &[Slot] = &[
    slot(C::Cpu, "TEMP", "°C", 55.0, 100.0, &[("CPU", K::Temperature), ("CPU Package", K::Temperature), ("CPU Die (average)", K::Temperature), ("CPU (Tctl/Tdie)", K::Temperature)]),
    slot(C::Cpu, "Usage", "%", 12.0, 100.0, &[("Total CPU Usage", K::Usage)]),
    slot(C::Cpu, "Clock", "MHz", 4591.0, 5500.0, &[("P-core 0 Clock", K::Clock), ("Core 0 Clock*", K::Clock), ("Ring/LLC Clock", K::Clock)]),
    slot(C::Cpu, "Power", "W", 45.0, 200.0, &[("CPU Package Power", K::Power)]),
    slot(C::Gpu, "TEMP", "°C", 50.0, 100.0, &[("GPU Temperature", K::Temperature), ("APU GFX", K::Temperature)]),
    slot(C::Gpu, "Usage", "%", 4.0, 100.0, &[("GPU Utilization", K::Usage), ("GPU Core Load", K::Usage), ("GPU CORE LOAD", K::Usage), ("GPU D3D Usage", K::Usage)]),
    slot(C::Gpu, "Clock", "MHz", 1200.0, 3000.0, &[("GPU Clock", K::Clock), ("GPU Shader Clock", K::Clock)]),
    slot(C::Gpu, "Power", "W", 30.0, 450.0, &[("Total Graphics Power (TGP)", K::Power), ("GPU Power", K::Power), ("GPU ASIC Power", K::Power)]),
    slot(C::Memory, "TEMP", "°C", 39.0, 90.0, &[("SPD Hub Temperature", K::Temperature)]),
    slot(C::Memory, "Usage", "%", 25.0, 100.0, &[("Physical Memory Load", K::Other)]),
    slot(C::Memory, "Clock", "MHz", 2395.0, 4000.0, &[("Memory Clock", K::Clock)]),
    slot(C::Memory, "Available", "MB", 48394.0, 65536.0, &[("Physical Memory Available", K::Other)]),
    slot(C::Hdd, "TEMP", "°C", 34.0, 80.0, &[("Drive Temperature", K::Temperature)]),
    slot(C::Hdd, "Activity", "%", 2.0, 100.0, &[("Total Activity", K::Usage)]),
    slot(C::Hdd, "Read", "MB/s", 0.0, 3000.0, &[("Read Rate", K::Other)]),
    slot(C::Hdd, "Write", "MB/s", 0.0, 3000.0, &[("Write Rate", K::Other)]),
    slot(C::Network, "UP rate", "KB/s", 12.0, 10000.0, &[("Current UP rate", K::Other)]),
    slot(C::Network, "DL rate", "KB/s", 40.0, 100000.0, &[("Current DL rate", K::Other)]),
    slot(C::Network, "Total UP", "MB", 10113.0, 0.0, &[("Total UP", K::Other)]),
    slot(C::Network, "Total DL", "MB", 5755.0, 0.0, &[("Total DL", K::Other)]),
    slot(C::Fan, "CPUFAN", "RPM", 1386.0, 3000.0, &[("CPU", K::Fan)]),
    slot(C::Fan, "GPUFAN", "RPM", 0.0, 3500.0, &[("GPU Fan1", K::Fan), ("GPU Fan", K::Fan)]),
    slot(C::Fan, "FAN1", "RPM", 900.0, 2500.0, &[("PUMP1", K::Fan)]),
    slot(C::Fan, "FAN2", "RPM", 850.0, 2500.0, &[("System 1", K::Fan)]),
];

impl Slot {
    fn find<'a>(&self, readings: &'a [Reading]) -> Option<&'a Reading> {
        self.names.iter().find_map(|&(name, kind)| {
            readings.iter().find(|r| {
                r.kind == kind
                    && match name.strip_suffix('*') {
                        Some(part) => r.name.contains(part),
                        None => r.name == name,
                    }
            })
        })
    }
}

/// Category for a raw HWiNFO reading, from its sensor group.
fn category_of(r: &Reading) -> Category {
    let d = r.device.as_str();
    if r.kind == Kind::Fan {
        C::Fan
    } else if d.starts_with("cpu") {
        C::Cpu
    } else if d.starts_with("gpu") {
        C::Gpu
    } else if d.starts_with("drive") || d.starts_with("s.m.a.r.t.") {
        C::Hdd
    } else if d.starts_with("network") {
        C::Network
    } else if d.starts_with("memory") || r.name.contains("Memory") {
        C::Memory
    } else {
        C::Board
    }
}

fn typical_max(r: &Reading) -> f64 {
    match (r.kind, r.unit()) {
        (Kind::Temperature, _) => 100.0,
        (Kind::Fan, _) => 3000.0,
        (_, "%") => 100.0,
        _ => 0.0,
    }
}

/// Live sensor readings. Ticks once a second, like the original's 1000 ms parse loop.
/// Ids below `SLOTS.len()` are the default card slots; every raw reading follows, in the order
/// first seen, and keeps its id for the session.
pub struct SensorHub {
    pub sensors: Vec<Sensor>,
    raw: HashMap<(String, String), usize>,
    source: Option<Sensors>,
    rng: u64,
}

const HISTORY: usize = 30;

impl SensorHub {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let sensors = SLOTS
            .iter()
            .enumerate()
            .map(|(id, s)| Sensor {
                id,
                category: s.category,
                label: s.label.into(),
                unit: s.unit,
                value: s.mock,
                max: s.max,
                history: vec![s.mock; HISTORY],
            })
            .collect();
        let demo = std::env::var_os("TRCC_DEMO").is_some();
        let source = (!demo).then(|| Sensors::start(trcc_sensors::find_helper()));

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(1000))
                .await;
            if this
                .update(cx, |hub, cx| {
                    hub.tick();
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();

        let mut hub = Self {
            sensors,
            raw: HashMap::new(),
            source,
            rng: 0x9E37_79B9_7F4A_7C15,
        };
        if hub.source.is_some() {
            for s in &mut hub.sensors {
                s.value = 0.0;
                s.history.fill(0.0);
            }
        }
        hub
    }

    fn rand(&mut self) -> f64 {
        // xorshift64*: deterministic jitter for the mock, no extra dependency.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn tick(&mut self) {
        match self.source.as_ref().map(|s| s.latest()) {
            None => self.tick_mock(),
            Some(Some((_, readings))) => self.apply(&readings),
            Some(None) => {} // no new frame yet
        }
        for s in &mut self.sensors {
            s.history.remove(0);
            s.history.push(s.value);
        }
    }

    fn tick_mock(&mut self) {
        for i in 0..self.sensors.len() {
            let r = self.rand() - 0.5;
            let s = &mut self.sensors[i];
            if s.max > 0.0 {
                s.value = (s.value + r * s.max * 0.06).clamp(0.0, s.max);
            } else {
                s.value += (r + 0.5) * 3.0; // running totals only grow
            }
        }
    }

    fn apply(&mut self, readings: &[Reading]) {
        let first = self.raw.is_empty();
        for (i, slot) in SLOTS.iter().enumerate() {
            let s = &mut self.sensors[i];
            s.value = slot.find(readings).map_or(0.0, |r| r.value);
            if first {
                s.history.fill(s.value); // no flat zero run before the first frame
            }
        }
        for r in readings {
            let key = (r.device.clone(), r.name.clone());
            if let Some(&id) = self.raw.get(&key) {
                self.sensors[id].value = r.value;
                continue;
            }
            // same name in another group (two drives): tell them apart
            let twins = self.raw.keys().filter(|(_, n)| *n == r.name).count();
            let label = match (twins, r.device.rfind('[')) {
                (0, _) => r.name.clone(),
                (_, Some(b)) => format!("{} {}", r.name, &r.device[b..]),
                (n, None) => format!("{} #{}", r.name, n + 1),
            };
            let id = self.sensors.len();
            self.raw.insert(key, id);
            self.sensors.push(Sensor {
                id,
                category: category_of(r),
                label: label.into(),
                unit: r.unit(),
                value: r.value,
                max: typical_max(r),
                history: vec![r.value; HISTORY],
            });
        }
    }

    /// Default slots and raw readings of one category, slots first.
    pub fn by_category(&self, c: Category) -> impl Iterator<Item = &Sensor> {
        self.sensors.iter().filter(move |s| s.category == c)
    }

    pub fn get(&self, id: usize) -> Option<&Sensor> {
        self.sensors.get(id)
    }

    /// A raw reading by its HWiNFO name.
    pub fn find(&self, name: &str) -> Option<&Sensor> {
        self.sensors[SLOTS.len()..].iter().find(|s| s.label == name)
    }
}

/// One overlay element on the LCD (the original's UCXiTongXianShiSub kinds).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ElementKind {
    Metric(usize),
    Time,
    Weekday,
    Date,
    Text(SharedString),
}

/// Fonts every Windows install has, drawn the same in the preview (GPUI) and on the LCD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Font {
    #[default]
    Segoe,
    Bahnschrift,
    Arial,
    Verdana,
    Trebuchet,
    Consolas,
    Georgia,
    Impact,
}

impl Font {
    pub const ALL: [Font; 8] = [
        Font::Segoe,
        Font::Bahnschrift,
        Font::Arial,
        Font::Verdana,
        Font::Trebuchet,
        Font::Consolas,
        Font::Georgia,
        Font::Impact,
    ];

    pub fn family(self) -> &'static str {
        match self {
            Font::Segoe => "Segoe UI",
            Font::Bahnschrift => "Bahnschrift",
            Font::Arial => "Arial",
            Font::Verdana => "Verdana",
            Font::Trebuchet => "Trebuchet MS",
            Font::Consolas => "Consolas",
            Font::Georgia => "Georgia",
            Font::Impact => "Impact",
        }
    }

    /// File in `%WINDIR%\Fonts`. Segoe's regular is semibold, as the original's labels.
    pub fn file(self, bold: bool) -> &'static str {
        match (self, bold) {
            (Font::Segoe, false) => "seguisb.ttf",
            (Font::Segoe, true) => "segoeuib.ttf",
            (Font::Bahnschrift, _) => "bahnschrift.ttf",
            (Font::Arial, false) => "arial.ttf",
            (Font::Arial, true) => "arialbd.ttf",
            (Font::Verdana, false) => "verdana.ttf",
            (Font::Verdana, true) => "verdanab.ttf",
            (Font::Trebuchet, false) => "trebuc.ttf",
            (Font::Trebuchet, true) => "trebucbd.ttf",
            (Font::Consolas, false) => "consola.ttf",
            (Font::Consolas, true) => "consolab.ttf",
            (Font::Georgia, false) => "georgia.ttf",
            (Font::Georgia, true) => "georgiab.ttf",
            (Font::Impact, _) => "impact.ttf",
        }
    }

    /// GPUI weight matching `file`.
    pub fn weight(self, bold: bool) -> gpui::FontWeight {
        match (self, bold) {
            (_, true) => gpui::FontWeight::BOLD,
            (Font::Segoe, false) => gpui::FontWeight::SEMIBOLD,
            _ => gpui::FontWeight::NORMAL,
        }
    }
}

/// Which side of the text sits on the element's x.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

/// Formats per kind (the original's options, UCXiTongXianShiSub).
pub const TIME_FORMATS: [(&str, &str); 3] = [("%H:%M", "24h"), ("%I:%M %p", "12h"), ("%H:%M:%S", "24h + sec")];
pub const DATE_FORMATS: [(&str, &str); 4] = [
    ("%m/%d", "MM/DD"),
    ("%d/%m", "DD/MM"),
    ("%Y/%m/%d", "YYYY/MM/DD"),
    ("%d/%m/%Y", "DD/MM/YYYY"),
];
pub const WEEKDAY_FORMATS: [(&str, &str); 2] = [("%a", "MON"), ("%A", "Monday")];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OverlayElement {
    pub kind: ElementKind,
    /// Centre point in device pixels, as the original stores it.
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: u32,
    /// Shown before the value, e.g. "CPU ".
    #[serde(default)]
    pub label: SharedString,
    /// Metrics: append the unit (°C, %, MHz…).
    #[serde(default = "yes")]
    pub unit: bool,
    /// Index into the kind's format list (time, date, weekday).
    #[serde(default)]
    pub format: usize,
    #[serde(default)]
    pub font: Font,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub align: Align,
    /// Dark outline, keeps text readable over pictures and video.
    #[serde(default)]
    pub outline: bool,
    /// Kept in the theme but not drawn (the layer list's eye).
    #[serde(default)]
    pub hidden: bool,
}

fn yes() -> bool {
    true
}

impl OverlayElement {
    pub fn new(kind: ElementKind, x: f32, y: f32, size: f32, color: u32) -> Self {
        OverlayElement {
            kind,
            x,
            y,
            size,
            color,
            label: SharedString::default(),
            unit: true,
            format: 0,
            font: Font::default(),
            bold: false,
            align: Align::default(),
            outline: false,
            hidden: false,
        }
    }

    /// Formats available to this kind (empty for metrics and text).
    pub fn formats(&self) -> &'static [(&'static str, &'static str)] {
        match self.kind {
            ElementKind::Time => &TIME_FORMATS,
            ElementKind::Date => &DATE_FORMATS,
            ElementKind::Weekday => &WEEKDAY_FORMATS,
            _ => &[],
        }
    }

    /// What the element shows now. `metric` is the sensor reading for `Metric` kinds.
    pub fn text(&self, metric: Option<&Sensor>, now: &chrono::DateTime<chrono::Local>) -> String {
        let fmt = |list: &'static [(&'static str, &'static str)]| list.get(self.format).unwrap_or(&list[0]).0;
        let body = match &self.kind {
            ElementKind::Metric(_) => match metric {
                Some(s) if self.unit => s.display(),
                Some(s) => format!("{}", s.value.round() as i64),
                None => "--".into(),
            },
            ElementKind::Time => now.format(fmt(&TIME_FORMATS)).to_string(),
            ElementKind::Weekday => now.format(fmt(&WEEKDAY_FORMATS)).to_string().to_uppercase(),
            ElementKind::Date => now.format(fmt(&DATE_FORMATS)).to_string(),
            ElementKind::Text(t) => t.to_string(),
        };
        format!("{}{body}", self.label)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LcdTheme {
    pub name: SharedString,
    /// Background stand-in until image/video backgrounds are wired: a two-stop gradient.
    pub bg: (u32, u32),
    /// User-picked background image (drop or Load IMG); a video's poster frame.
    pub bg_image: Option<std::path::PathBuf>,
    /// Prepared video clip (`trcc-media`); the device plays it, the preview shows `bg_image`.
    #[serde(default)]
    pub bg_video: Option<std::path::PathBuf>,
    /// Layer mask (TRCC's `01.png`): a PNG overlay above the background, under the layers.
    #[serde(default)]
    pub mask: Option<std::path::PathBuf>,
    #[serde(default = "yes")]
    pub mask_on: bool,
    /// Centre of an overlay smaller than the panel, in preview (rotated) pixels; `None` centres.
    #[serde(default)]
    pub mask_at: Option<(f32, f32)>,
    /// Screen cast: this desktop region (x, y, w, h) replaces the background.
    #[serde(default)]
    pub cast: Option<[i32; 4]>,
    pub elements: Vec<OverlayElement>,
    pub user: bool,
}

pub fn sample_themes(w: f32, h: f32) -> Vec<LcdTheme> {
    // Size unit: equals h on wide panels (1600x720), shrinks on square/tall ones so text fits.
    let u = (w * 0.6).min(h);
    let wide = w / h > 1.5;
    let right = if wide { 0.86 } else { 0.7 };
    let bar = |y: f32| -> Vec<OverlayElement> {
        vec![
            OverlayElement::new(ElementKind::Text("CPU".into()), w * 0.08, y, u * 0.06, 0xFFFFFF),
            OverlayElement::new(ElementKind::Metric(0), w * if wide { 0.18 } else { 0.24 }, y, u * 0.06, 0xFFFFFF),
            OverlayElement::new(ElementKind::Metric(1), w * if wide { 0.27 } else { 0.38 }, y, u * 0.06, 0xFFFFFF),
            OverlayElement::new(ElementKind::Metric(2), w * if wide { 0.38 } else { 0.54 }, y, u * 0.06, 0xFFFFFF),
            OverlayElement::new(ElementKind::Time, w * if wide { 0.9 } else { 0.8 }, y, u * 0.06, 0xFFFFFF),
        ]
    };
    let columns = || -> Vec<OverlayElement> {
        let mut v = Vec::new();
        for (cx, label, base) in [(0.16, "CPU", 0usize), (0.5, "GPU", 4)] {
            v.push(OverlayElement::new(ElementKind::Text(label.into()), w * cx, h * 0.22, u * 0.07, 0xFFFFFF));
            for (i, m) in [0usize, 1, 2].iter().enumerate() {
                v.push(OverlayElement::new(ElementKind::Metric(base + m), w * cx, h * (0.4 + i as f32 * 0.17), u * 0.07, 0xFFFFFF));
            }
        }
        v.push(OverlayElement::new(ElementKind::Time, w * right, h * 0.3, u * 0.12, 0xFFFFFF));
        v.push(OverlayElement::new(ElementKind::Date, w * right, h * 0.6, u * 0.07, 0xFFFFFF));
        v.push(OverlayElement::new(ElementKind::Weekday, w * right, h * 0.75, u * 0.07, 0xFFFFFF));
        v
    };
    vec![
        LcdTheme {
            name: "Theme1".into(),
            bg: (0x0B2A3F, 0x2F7F7A),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_on: true,
            mask_at: None,
            cast: None,
            elements: bar(h * 0.9),
            user: false,
        },
        LcdTheme {
            name: "Theme2".into(),
            bg: (0x2E5E2A, 0xA8B84A),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_on: true,
            mask_at: None,
            cast: None,
            elements: bar(h * 0.9),
            user: false,
        },
        LcdTheme {
            name: "Theme3".into(),
            bg: (0x10324A, 0x3E8FB0),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_on: true,
            mask_at: None,
            cast: None,
            elements: columns(),
            user: false,
        },
        LcdTheme {
            name: "Theme4".into(),
            bg: (0x3A1E12, 0xE08A3A),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_on: true,
            mask_at: None,
            cast: None,
            elements: columns(),
            user: false,
        },
        LcdTheme {
            name: "Theme5".into(),
            bg: (0x5A2A4A, 0xE7A6C6),
            bg_image: None,
            bg_video: None,
            mask: None,
            mask_on: true,
            mask_at: None,
            cast: None,
            elements: columns(),
            user: false,
        },
    ]
}

/// Starter layouts for the editor: a name and its layers for a `w`x`h` panel. Metric ids are
/// the stable slot ids (0 CPU temp, 1 CPU usage, 4 GPU temp, 5 GPU usage, 9 RAM usage).
pub fn layouts(w: f32, h: f32) -> Vec<(&'static str, Vec<OverlayElement>)> {
    let u = (w * 0.6).min(h);
    let el = |kind, x: f32, y: f32, size: f32| {
        let mut e = OverlayElement::new(kind, x, y, (size * u).round(), 0xFFFFFF);
        e.outline = true;
        e
    };
    let text = |t: &str, x, y, size| el(ElementKind::Text(t.to_string().into()), x, y, size);
    let dim = |mut e: OverlayElement| {
        e.color = 0xB8C0D0;
        e
    };
    let left = |mut e: OverlayElement, label: &str| {
        e.align = Align::Left;
        e.label = label.to_string().into();
        e
    };
    let right = |mut e: OverlayElement| {
        e.align = Align::Right;
        e
    };
    vec![
        (
            "Big temperatures",
            vec![
                dim(text("CPU", w * 0.27, h * 0.2, 0.1)),
                el(ElementKind::Metric(0), w * 0.27, h * 0.47, 0.26),
                dim(el(ElementKind::Metric(1), w * 0.27, h * 0.76, 0.1)),
                dim(text("GPU", w * 0.73, h * 0.2, 0.1)),
                el(ElementKind::Metric(4), w * 0.73, h * 0.47, 0.26),
                dim(el(ElementKind::Metric(5), w * 0.73, h * 0.76, 0.1)),
            ],
        ),
        (
            "Clock",
            vec![
                el(ElementKind::Time, w * 0.5, h * 0.4, 0.34),
                dim(el(ElementKind::Date, w * 0.5, h * 0.68, 0.1)),
                dim(el(ElementKind::Weekday, w * 0.5, h * 0.82, 0.08)),
            ],
        ),
        (
            "Stats list",
            vec![
                left(el(ElementKind::Metric(0), w * 0.08, h * 0.2, 0.1), "CPU  "),
                left(el(ElementKind::Metric(1), w * 0.08, h * 0.35, 0.1), "LOAD  "),
                left(el(ElementKind::Metric(4), w * 0.08, h * 0.5, 0.1), "GPU  "),
                left(el(ElementKind::Metric(5), w * 0.08, h * 0.65, 0.1), "LOAD  "),
                left(el(ElementKind::Metric(9), w * 0.08, h * 0.8, 0.1), "RAM  "),
                dim(right(el(ElementKind::Time, w * 0.92, h * 0.2, 0.1))),
            ],
        ),
        (
            "Single gauge",
            vec![
                dim(text("CPU", w * 0.5, h * 0.2, 0.1)),
                el(ElementKind::Metric(0), w * 0.5, h * 0.52, 0.4),
                dim(el(ElementKind::Time, w * 0.5, h * 0.85, 0.08)),
            ],
        ),
    ]
}

pub fn gallery() -> Vec<(SharedString, usize, (u32, u32))> {
    (1..=30)
        .map(|i| {
            let cat = 1 + (i * 7) % 6;
            let hue = (i as u32 * 47) % 255;
            (
                format!("a{i:03}").into(),
                cat,
                (0x050510 + hue, 0x102040 + (hue << 8)),
            )
        })
        .collect()
}
