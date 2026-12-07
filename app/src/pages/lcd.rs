//! LCD device page (FormLCD): live preview + bottom bar on the left, the four-tab panel
//! (Local / Online / Gallery / Editor) on the right — same layout as the original.
//!
//! Quality-of-life additions over the original:
//! - direct editing on the preview: drag to move (snaps to the centre lines and to other
//!   elements, with guides), corner handle or mouse wheel to resize, a floating toolbar on the
//!   selected element, double-click empty space to add an element there
//! - arrow keys nudge the selected element (Shift = 10 px), +/- resize, Delete removes,
//!   Ctrl+D duplicates
//! - Customize tab: Background (picture, video or gradient; drop a file on the card or the
//!   preview), Layers (inline size and delete), Selected layer (size presets), Advanced
//! - video backgrounds are transcoded once by `trcc-media` and played by the device thread
//!   (below-normal priority, one small JPEG decode per frame), not decoded live
//! - labelled tabs; double-click a theme to open it in Customize
//! - per layer: change what it shows, label prefix, unit on/off, time/date format, font,
//!   bold, alignment, outline; starter layouts; undo/redo (Ctrl+Z / Ctrl+Y)
//! - the preview fills the left column; user themes and the working theme are saved to disk
//! - search box for local themes, confirm before deleting, toasts for every action
//! - Ctrl+S saves the working theme

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    anchored, canvas, deferred, div, img, linear_color_stop, linear_gradient, prelude::*, px,
    relative, AnimationExt as _, AnyElement, Bounds, ClickEvent, Context, Entity, ExternalPaths,
    CursorStyle, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ObjectFit, PathPromptOptions, Pixels, Render, RenderImage, ScrollWheelEvent,
    SharedString, Window,
};

use crate::devices::LcdLink;
use crate::model::{self, Align, Category, ElementKind, Font, LcdTheme, OverlayElement, SensorHub};
use crate::theme;
use crate::widgets::{
    self, button, icon_button, stepper, text_input::TextInput, toggle, Slider,
    Toasts,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Local,
    Online,
    Gallery,
    Editor,
}

impl Tab {
    const ALL: [(Tab, &'static str, &'static str); 4] = [
        (Tab::Local, "▦", "My themes"),
        (Tab::Online, "☁", "Online"),
        (Tab::Gallery, "▨", "Overlays"),
        (Tab::Editor, "✎", "Customize"),
    ];
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Angle,
    AddElement,
    /// The add list, replacing the selected layer's content instead of adding one.
    ChangeContent,
    Font,
    Layouts,
}

struct Drag {
    index: usize,
    mode: DragMode,
}

enum DragMode {
    /// Pointer offset from the element centre, in preview (rotated canvas) pixels.
    Move { grab: (f32, f32) },
    /// Size scales with the pointer's distance from the element centre.
    Resize { start_size: f32, start_dist: f32 },
}

const MIN_SIZE: f32 = 6.;
const MAX_SIZE: f32 = 400.;

pub struct LcdPage {
    hub: Entity<SensorHub>,
    toasts: Entity<Toasts>,
    focus: FocusHandle,
    dev_w: f32,
    dev_h: f32,
    themes: Vec<LcdTheme>,
    current: usize,
    working: LcdTheme,
    tab: Tab,
    tab_gen: usize,
    angle: u16,
    brightness: Entity<Slider>,
    save_name: Entity<TextInput>,
    local_search: Entity<TextInput>,
    text_edit: Entity<TextInput>,
    /// Prefix shown before the selected layer's value.
    label_edit: Entity<TextInput>,
    carousel: bool,
    carousel_secs: u32,
    carousel_pick: Vec<bool>,
    carousel_last: Instant,
    selected: Option<usize>,
    drag: Option<Drag>,
    /// Active snap guides while dragging: vertical line at u, horizontal line at v (canvas px).
    snap: (Option<f32>, Option<f32>),
    /// Where the add menu places the new element (double-click on the preview).
    add_at: Option<(f32, f32)>,
    preview_bounds: Option<Bounds<Pixels>>,
    /// Space available for the preview (the left column), measured each frame.
    stage: Option<(f32, f32)>,
    menu: Option<(Menu, gpui::Point<Pixels>)>,
    /// Online tab: the original's cloud background thumbnails, the category shown, and the
    /// downloads running (name to size in bytes, 0 until known).
    cloud: Vec<PathBuf>,
    cloud_cat: usize,
    downloads: HashMap<String, Arc<std::sync::atomic::AtomicU64>>,
    /// Overlays tab: the original's overlay + layout templates with their thumbnails, read
    /// when the tab is first opened.
    overlays: Option<Vec<(LcdTheme, PathBuf)>>,
    confirm_delete: Option<usize>,
    /// Screen-cast region last used, kept while the cast is off.
    flow: [i32; 4],
    drop_hover: bool,
    /// Video being prepared for the panel, with its file name.
    video_job: Option<(trcc_media::Job, String)>,
    /// Last shown transcode progress, in percent (repaint only when it moves).
    video_pct: u32,
    /// Undo/redo: earlier and undone versions of `working`; `committed` is the last recorded.
    history: Vec<LcdTheme>,
    future: Vec<LcdTheme>,
    committed: LcdTheme,
    /// The preview's own player for a video background, and the frame it shows.
    preview_clip: Option<trcc_render::Clip>,
    preview_frame: Option<(usize, Arc<RenderImage>)>,
    /// Pixel size of each overlay PNG drawn so far (read once from the file header).
    mask_dims: std::cell::RefCell<HashMap<PathBuf, Option<(u32, u32)>>>,
    /// Screen grabs for the preview when no device worker is casting.
    cast_grabber: Option<crate::screencast::Grabber>,
    /// Physical device; `None` = preview only (demo, or the device was unplugged).
    link: Option<LcdLink>,
}

impl LcdPage {
    pub fn new(
        hub: Entity<SensorHub>,
        toasts: Entity<Toasts>,
        width: u32,
        height: u32,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let (w, h) = (width as f32, height as f32);
        let saved = crate::store::load(width, height);
        // the original TRCC's themes for this panel when it is installed, else our samples;
        // a saved theme of the same name (an earlier import) wins
        let mut themes: Vec<LcdTheme> = crate::theme_file::data_dir()
            .map(|d| crate::theme_file::load_folders(&d.join(format!("Theme{width}{height}"))))
            .unwrap_or_default()
            .into_iter()
            .filter(|t| !saved.themes.iter().any(|u| u.name == t.name))
            .collect();
        if themes.is_empty() {
            themes = model::sample_themes(w, h);
        }
        themes.extend(saved.themes.into_iter().map(|mut t| {
            t.user = true;
            t
        }));
        let current = saved
            .current
            .and_then(|n| themes.iter().position(|t| t.name.as_ref() == n))
            .unwrap_or(0);
        let working = saved.working.unwrap_or_else(|| themes[current].clone());
        let committed = working.clone();
        let brightness = cx.new(|_| Slider::new(100., 100.));
        cx.observe(&brightness, |_, _, cx| cx.notify()).detach();
        let save_name = cx.new(|cx| TextInput::new("Theme name", working.name.clone(), cx));
        let local_search = cx.new(|cx| TextInput::new("Search themes…", "", cx));
        cx.observe(&local_search, |_, _, cx| cx.notify()).detach();
        let label_edit = cx.new(|cx| TextInput::new("Label, e.g. CPU ", "", cx));
        cx.observe(&label_edit, |this: &mut Self, input, cx| {
            let label: SharedString = input.read(cx).text().to_string().into();
            if let Some(el) = this.selected.and_then(|i| this.working.elements.get_mut(i)) {
                if el.label != label {
                    el.label = label;
                    cx.notify();
                }
            }
        })
        .detach();
        let text_edit = cx.new(|cx| TextInput::new("Text", "", cx));
        cx.observe(&text_edit, |this: &mut Self, input, cx| {
            let text: SharedString = input.read(cx).text().to_string().into();
            if let Some(i) = this.selected {
                if let Some(el) = this.working.elements.get_mut(i) {
                    if matches!(el.kind, ElementKind::Text(_)) {
                        el.kind = ElementKind::Text(text);
                        cx.notify();
                    }
                }
            }
        })
        .detach();

        // Carousel: advance through the ticked themes every `carousel_secs`.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let alive = this.update(cx, |p, cx| {
                if p.carousel
                    && p.carousel_last.elapsed() >= Duration::from_secs(p.carousel_secs as u64)
                {
                    p.carousel_last = Instant::now();
                    let n = p.themes.len();
                    if let Some(next) = (1..=n)
                        .map(|k| (p.current + k) % n)
                        .find(|&i| p.carousel_pick.get(i).copied().unwrap_or(false))
                    {
                        p.apply_theme(next, cx);
                    }
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            if this.update(cx, |p, cx| p.push_frame(cx)).is_err() {
                break;
            }
        })
        .detach();

        // Video preview at 10 fps, only while this app is in the foreground: with a game in
        // front it costs nothing (the device thread plays the LCD on its own).
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if this.update(cx, |p, cx| p.tick_preview_video(cx)).is_err() {
                break;
            }
        })
        .detach();

        let n = themes.len();
        Self {
            hub,
            toasts,
            focus: cx.focus_handle(),
            dev_w: w,
            dev_h: h,
            themes,
            current,
            working,
            tab: Tab::Local,
            tab_gen: 0,
            angle: 0,
            brightness,
            save_name,
            local_search,
            text_edit,
            label_edit,
            carousel: false,
            carousel_secs: 3,
            carousel_pick: vec![true; n],
            carousel_last: Instant::now(),
            selected: None,
            drag: None,
            snap: (None, None),
            add_at: None,
            preview_bounds: None,
            stage: None,
            menu: None,
            cloud: crate::theme_file::cloud_thumbs(w as u32, h as u32),
            cloud_cat: 0,
            downloads: HashMap::new(),
            overlays: None,
            confirm_delete: None,
            flow: {
                let (sw, sh) = crate::screencast::screen_size();
                [0, 0, sw, sh]
            },
            drop_hover: false,
            video_job: None,
            video_pct: 0,
            history: Vec::new(),
            future: Vec::new(),
            committed,
            preview_clip: None,
            preview_frame: None,
            cast_grabber: None,
            mask_dims: Default::default(),
            link: None,
        }
    }

    /// Connect (or disconnect, with `None`) the physical panel behind this page.
    pub fn attach(&mut self, link: Option<LcdLink>, cx: &mut Context<Self>) {
        self.link = link;
        cx.notify();
    }

    pub fn set_angle(&mut self, angle: u16) {
        self.angle = angle;
    }

    /// The preview, as a scene for the software renderer: same canvas, positions and text.
    fn build_scene(&self, cx: &Context<Self>) -> trcc_render::Scene {
        let (rw, rh) = self.rotated_dims();
        let texts = self
            .working
            .elements
            .iter()
            .filter(|el| !el.hidden)
            .map(|el| {
                let (x, y) = self.to_preview(el.x, el.y);
                trcc_render::TextItem {
                    font: Some(el.font.file(el.bold)),
                    anchor: anchor(el.align),
                    outline: el.outline,
                    ..trcc_render::TextItem::new(x, y, el.size, el.color, self.element_text(el, cx))
                }
            })
            .collect();
        trcc_render::Scene {
            width: rw.round() as u32,
            height: rh.round() as u32,
            bg: self.working.bg,
            bg_image: self.working.bg_image.clone(),
            bg_video: self.working.bg_video.clone(),
            mask: self.working.mask.clone().filter(|_| self.working.mask_on),
            mask_at: self.working.mask_at,
            cast: self.working.cast,
            bg_frame: None,
            texts,
            brightness: self.brightness.read(cx).value.round() as u8,
        }
    }

    /// Called on the 150 ms frame tick (TRCC's static-theme rate: every 10 UI ticks).
    fn push_frame(&mut self, cx: &mut Context<Self>) {
        self.poll_video(cx);
        if !self.downloads.is_empty() {
            cx.notify(); // download progress
        }
        self.record_history();
        let Some(link) = &self.link else { return };
        if !link.push((self.build_scene(cx), self.angle)) {
            self.link = None;
            cx.notify();
        }
    }

    fn toast(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.toasts.update(cx, |t, cx| t.push(text, cx));
    }

    fn apply_theme(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.themes.get(i) {
            self.video_job = None;
            self.current = i;
            self.working = t.clone();
            self.selected = None;
            let name = t.name.clone();
            self.save_name.update(cx, |s, cx| s.set_text(name, cx));
            cx.notify();
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.save_name.read(cx).text().trim().to_string();
        if name.is_empty() {
            self.toast("Enter a theme name first", cx);
            return;
        }
        let mut t = self.working.clone();
        t.name = name.clone().into();
        if let Some(i) = self.themes.iter().position(|x| x.name.as_ref() == name) {
            if !self.themes[i].user {
                self.toast(
                    "Built-in themes can't be overwritten — pick another name",
                    cx,
                );
                return;
            }
            t.user = true;
            self.themes[i] = t;
            self.current = i;
            self.toast(format!("Updated “{name}”"), cx);
        } else {
            t.user = true;
            self.themes.push(t);
            self.carousel_pick.push(true);
            self.current = self.themes.len() - 1;
            self.toast(format!("Saved “{name}”"), cx);
        }
        self.persist();
        cx.notify();
    }

    fn select(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        self.selected = i;
        if let Some(label) = i.and_then(|i| self.working.elements.get(i)).map(|e| e.label.clone()) {
            self.label_edit.update(cx, |s, cx| s.set_text(label, cx));
        }
        if let Some(ElementKind::Text(t)) = i
            .and_then(|i| self.working.elements.get(i))
            .map(|e| e.kind.clone())
        {
            self.text_edit.update(cx, |s, cx| s.set_text(t, cx));
        }
        cx.notify();
    }

    fn add_element(&mut self, kind: ElementKind, cx: &mut Context<Self>) {
        if matches!(self.menu, Some((Menu::ChangeContent, _))) {
            self.menu = None;
            if let Some(i) = self.selected {
                if let Some(el) = self.working.elements.get_mut(i) {
                    el.kind = kind;
                    el.format = 0;
                }
                self.select(Some(i), cx);
            }
            return;
        }
        let (x, y) = self.add_at.take().unwrap_or((self.dev_w / 2., self.dev_h / 2.));
        let el = OverlayElement::new(kind, x, y, self.dev_h * 0.07, 0xFFFFFF);
        self.working.elements.push(el);
        let i = self.working.elements.len() - 1;
        self.menu = None;
        self.select(Some(i), cx);
    }

    /// Moves the selected layer up (-1) or down (+1) the list; later layers draw on top.
    fn move_selected(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let j = i as isize + by;
        if j >= 0 && (j as usize) < self.working.elements.len() {
            self.working.elements.swap(i, j as usize);
            self.selected = Some(j as usize);
            cx.notify();
        }
    }

    fn remove_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.selected.take() {
            if i < self.working.elements.len() {
                self.working.elements.remove(i);
                self.toast("Element removed", cx);
            }
            cx.notify();
        }
    }

    // ---- geometry: device coords <-> preview coords (rotation aware) ----

    fn rotated_dims(&self) -> (f32, f32) {
        if self.angle % 180 == 90 {
            (self.dev_h, self.dev_w)
        } else {
            (self.dev_w, self.dev_h)
        }
    }

    fn to_preview(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (self.dev_w, self.dev_h);
        match self.angle {
            90 => (h - y, x),
            180 => (w - x, h - y),
            270 => (y, w - x),
            _ => (x, y),
        }
    }

    fn preview_to_device(&self, u: f32, v: f32) -> (f32, f32) {
        let (w, h) = (self.dev_w, self.dev_h);
        match self.angle {
            90 => (v, h - u),
            180 => (w - u, h - v),
            270 => (w - v, u),
            _ => (u, v),
        }
    }

    fn pointer_to_preview(&self, pos: gpui::Point<Pixels>, scale: f32) -> Option<(f32, f32)> {
        let b = self.preview_bounds?;
        Some((f32::from(pos.x - b.left()) / scale, f32::from(pos.y - b.top()) / scale))
    }

    fn pointer_to_device(&self, pos: gpui::Point<Pixels>, scale: f32) -> Option<(f32, f32)> {
        let (u, v) = self.pointer_to_preview(pos, scale)?;
        Some(self.preview_to_device(u, v))
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.snap = (None, None);
            cx.notify();
        }
    }

    /// Scales the selected element's font; every step changes it by at least 1 px.
    fn resize_selected(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(el) = self.selected.and_then(|i| self.working.elements.get_mut(i)) {
            let step = (el.size * factor - el.size).abs().max(1.).copysign(factor - 1.);
            el.size = (el.size + step).round().clamp(MIN_SIZE, MAX_SIZE);
            cx.notify();
        }
    }

    /// Moves element `index` so its centre sits at preview point (u, v), snapping to the canvas
    /// centre lines and to the centres of the other elements.
    fn move_to(&mut self, index: usize, u: f32, v: f32, scale: f32) {
        let (rw, rh) = self.rotated_dims();
        let others: Vec<(f32, f32)> = self
            .working
            .elements
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != index)
            .map(|(_, e)| self.to_preview(e.x, e.y))
            .collect();
        let tol = 6. / scale;
        let nearest = |p: f32, lines: &mut dyn Iterator<Item = f32>| {
            lines
                .map(|l| ((p - l).abs(), l))
                .filter(|(d, _)| *d < tol)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, l)| l)
        };
        let su = nearest(u, &mut std::iter::once(rw / 2.).chain(others.iter().map(|o| o.0)));
        let sv = nearest(v, &mut std::iter::once(rh / 2.).chain(others.iter().map(|o| o.1)));
        self.snap = (su, sv);
        let (x, y) = self.preview_to_device(su.unwrap_or(u), sv.unwrap_or(v));
        let (w, h) = (self.dev_w, self.dev_h);
        if let Some(el) = self.working.elements.get_mut(index) {
            el.x = x.clamp(0., w).round();
            el.y = y.clamp(0., h).round();
        }
    }

    /// Preview zoom: the panel fitted into the left column (frame padding and border aside).
    fn preview_scale(&self) -> f32 {
        let (rw, rh) = self.rotated_dims();
        let (aw, ah) = self.stage.unwrap_or((580., 400.));
        ((aw - 24.) / rw).min((ah - 24.) / rh).clamp(0.4, 6.)
    }

    fn element_text(&self, el: &OverlayElement, cx: &Context<Self>) -> String {
        let metric = match el.kind {
            ElementKind::Metric(id) => self.hub.read(cx).get(id),
            _ => None,
        };
        el.text(metric, &chrono::Local::now())
    }

    fn element_name(&self, el: &OverlayElement, cx: &Context<Self>) -> (SharedString, gpui::Rgba) {
        match &el.kind {
            ElementKind::Metric(id) => self
                .hub
                .read(cx)
                .get(*id)
                .map(|s| {
                    (
                        SharedString::from(format!("{} {}", s.category.label(), s.label)),
                        s.category.color(),
                    )
                })
                .unwrap_or(("Sensor".into(), theme::TEXT_DIM)),
            ElementKind::Time => ("Time".into(), theme::PURPLE),
            ElementKind::Weekday => ("Weekday".into(), theme::PURPLE),
            ElementKind::Date => ("Date".into(), theme::PURPLE),
            ElementKind::Text(_) => ("Text".into(), theme::PINK),
        }
    }

    fn mask_size(&self, path: &std::path::Path) -> Option<(u32, u32)> {
        *self
            .mask_dims
            .borrow_mut()
            .entry(path.to_path_buf())
            .or_insert_with(|| image::image_dimensions(path).ok())
    }

    /// Draws a theme's background + elements at `scale`. Used by the preview and thumbnails.
    fn draw_theme(
        &self,
        t: &LcdTheme,
        scale: f32,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        out.push(
            div()
                .absolute()
                .size_full()
                .bg(linear_gradient(
                    135.,
                    linear_color_stop(widgets::rgb_hex(t.bg.0), 0.),
                    linear_color_stop(widgets::rgb_hex(t.bg.1), 1.),
                ))
                .into_any_element(),
        );
        let playing = self
            .preview_frame
            .as_ref()
            .filter(|_| interactive && (t.bg_video.is_some() || t.cast.is_some()))
            .map(|(_, f)| f.clone());
        if let Some(frame) = playing {
            out.push(
                img(frame)
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
            );
        } else if let Some(path) = &t.bg_image {
            out.push(
                img(path.clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
            );
        }
        if let Some(mask) = t.mask.clone().filter(|_| t.mask_on) {
            let (rw, rh) = self.rotated_dims();
            let (rw, rh) = (rw.round() as u32, rh.round() as u32);
            // same rule as the renderer: smaller than the panel keeps its size and position
            let node = match self.mask_size(&mask) {
                Some((mw, mh)) if mw <= rw && mh <= rh => {
                    let (x, y) = trcc_render::mask_origin((mw, mh), rw, rh, t.mask_at);
                    img(mask)
                        .absolute()
                        .left(px(x as f32 * scale))
                        .top(px(y as f32 * scale))
                        .w(px(mw as f32 * scale))
                        .h(px(mh as f32 * scale))
                }
                _ => img(mask).absolute().size_full().object_fit(ObjectFit::Cover),
            };
            out.push(node.into_any_element());
        }
        for (i, el) in t.elements.iter().enumerate().filter(|(_, el)| !el.hidden) {
            let (px_, py_) = self.to_preview(el.x, el.y);
            let fs = (el.size * scale).max(4.);
            let selected = interactive && self.selected == Some(i);
            let text = self.element_text(el, cx);
            // a 400 px row whose left edge, centre or right edge sits on the element's x
            let left = match el.align {
                Align::Left => px_ * scale - 3.,
                Align::Center => px_ * scale - 200.,
                Align::Right => px_ * scale - 397.,
            };
            let (family, weight) = (el.font.family(), el.font.weight(el.bold));
            let outline = el.outline.then(|| (fs / 16.).clamp(1., 3.));
            let mut node = div()
                .absolute()
                .left(px(left))
                .top(px(py_ * scale - fs * 0.65))
                .w(px(400.))
                .flex()
                .map(|d| match el.align {
                    Align::Left => d.justify_start(),
                    Align::Center => d.justify_center(),
                    Align::Right => d.justify_end(),
                })
                .font_family(family)
                .font_weight(weight)
                .child(
                    div()
                        .id(("el", i))
                        .relative()
                        .px(px(3.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if selected {
                            theme::ACCENT
                        } else {
                            gpui::transparent_black().into()
                        })
                        .text_size(px(fs))
                        .line_height(px(fs * 1.3))
                        .text_color(widgets::rgb_hex(el.color))
                        .when(interactive, |d| {
                            d.cursor_grab()
                                .hover(|s| s.border_color(theme::ACCENT_SOFT))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                                        cx.stop_propagation();
                                        w.focus(&this.focus);
                                        this.select(Some(i), cx);
                                        let scale = this.preview_scale();
                                        if let (Some((u, v)), Some(el)) = (
                                            this.pointer_to_preview(e.position, scale),
                                            this.working.elements.get(i),
                                        ) {
                                            let (eu, ev) = this.to_preview(el.x, el.y);
                                            this.drag = Some(Drag {
                                                index: i,
                                                mode: DragMode::Move { grab: (u - eu, v - ev) },
                                            });
                                        }
                                    }),
                                )
                                .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, _, cx| {
                                    cx.stop_propagation();
                                    let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                                    if dy != 0. {
                                        if this.selected != Some(i) {
                                            this.select(Some(i), cx);
                                        }
                                        this.resize_selected(if dy > 0. { 1.08 } else { 1. / 1.08 }, cx);
                                    }
                                }))
                        })
                        .when(selected, |d| {
                            // resize handle: drag away from / toward the centre
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(-5.))
                                    .bottom(px(-5.))
                                    .size(px(10.))
                                    .rounded(px(3.))
                                    .bg(theme::ACCENT)
                                    .border_1()
                                    .border_color(gpui::white())
                                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let scale = this.preview_scale();
                                            if let (Some((u, v)), Some(el)) = (
                                                this.pointer_to_preview(e.position, scale),
                                                this.working.elements.get(i),
                                            ) {
                                                let (eu, ev) = this.to_preview(el.x, el.y);
                                                this.drag = Some(Drag {
                                                    index: i,
                                                    mode: DragMode::Resize {
                                                        start_size: el.size,
                                                        start_dist: (u - eu).hypot(v - ev).max(4.),
                                                    },
                                                });
                                            }
                                        }),
                                    ),
                            )
                        })
                        .when_some(outline, |d, r| {
                            // dark copies behind the text: GPUI has no text stroke
                            d.children(
                                [(-1., -1.), (0., -1.), (1., -1.), (-1., 0.), (1., 0.), (-1., 1.), (0., 1.), (1., 1.)]
                                    .into_iter()
                                    .map(|(dx, dy)| {
                                        div()
                                            .absolute()
                                            .left(px(3. + dx * r))
                                            .top(px(dy * r))
                                            .text_color(gpui::black())
                                            .child(text.clone())
                                    }),
                            )
                        })
                        .child(div().relative().child(text)),
                );
            if !interactive {
                node = node.opacity(0.95);
            }
            out.push(node.into_any_element());
        }
        out
    }

    fn render_preview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.preview_scale();
        let (rw, rh) = self.rotated_dims();
        let (pw, ph) = (rw * scale, rh * scale);
        let dim = 1.0 - self.brightness.read(cx).value / 100.0;
        let this = cx.entity();
        let working = self.working.clone();
        let layers = self.draw_theme(&working, scale, true, cx);
        div()
            .id("preview-outer")
            .relative()
            .p(px(10.))
            .rounded(theme::RADIUS_CARD)
            .border_1()
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .shadow_lg()
            .child(
                div()
                    .id("preview")
                    .relative()
                    .w(px(pw))
                    .h(px(ph))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(gpui::black())
                    .child(
                        canvas(
                            move |b, _, cx| this.update(cx, |p, _| p.preview_bounds = Some(b)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(layers)
                    // snapping guides
                    .when_some(self.drag.as_ref().and(self.snap.0), |d, u| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(u * scale))
                                .w(px(1.))
                                .bg(theme::ACCENT),
                        )
                    })
                    .when_some(self.drag.as_ref().and(self.snap.1), |d, v| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(v * scale))
                                .h(px(1.))
                                .bg(theme::ACCENT),
                        )
                    })
                    // software brightness, like the original (black overlay)
                    .when(dim > 0.0, |d| {
                        d.child(div().absolute().size_full().bg(gpui::black()).opacity(dim))
                    })
                    .when(self.drop_hover, |d| {
                        d.child(
                            div()
                                .absolute()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(theme::SCRIM)
                                .border_2()
                                .border_color(theme::ACCENT)
                                .text_color(theme::TEXT)
                                .child("Drop a picture or video"),
                        )
                    })
                    .when(self.working.bg_video.is_some(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(6.))
                                .left(px(6.))
                                .px(px(6.))
                                .rounded(px(4.))
                                .bg(theme::SCRIM)
                                .text_size(px(10.))
                                .text_color(theme::TEXT)
                                .child("▶ VIDEO"),
                        )
                    })
                    .when_some(self.video_job.as_ref().map(|(_, n)| n.clone()), |d, name| {
                        let pct = self.video_pct;
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .p_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .bg(theme::SCRIM)
                                .text_size(px(11.))
                                .text_color(theme::TEXT)
                                .child(format!("Preparing {name} — {pct}%"))
                                .child(progress_bar(pct)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                            w.focus(&this.focus);
                            this.select(None, cx);
                            if e.click_count >= 2 {
                                // double-click empty space: add an element right here
                                this.add_at = this.pointer_to_device(e.position, scale);
                                this.menu = Some((Menu::AddElement, e.position));
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        let Some(drag) = this.drag.as_ref() else {
                            return;
                        };
                        if !e.dragging() {
                            this.drag = None;
                            this.snap = (None, None);
                            cx.notify();
                            return;
                        }
                        let index = drag.index;
                        let Some((u, v)) = this.pointer_to_preview(e.position, scale) else {
                            return;
                        };
                        match drag.mode {
                            DragMode::Move { grab } => this.move_to(index, u - grab.0, v - grab.1, scale),
                            DragMode::Resize { start_size, start_dist } => {
                                if let Some(el) = this.working.elements.get(index) {
                                    let (eu, ev) = this.to_preview(el.x, el.y);
                                    let size = (start_size * (u - eu).hypot(v - ev) / start_dist)
                                        .clamp(MIN_SIZE, MAX_SIZE)
                                        .round();
                                    if let Some(el) = this.working.elements.get_mut(index) {
                                        el.size = size;
                                    }
                                }
                            }
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drag = None;
                            this.snap = (None, None);
                            cx.notify();
                        }),
                    )
                    .drag_over::<ExternalPaths>(|s, _, _, _| s)
                    .on_drag_move::<ExternalPaths>(cx.listener(|this, _, _, cx| {
                        if !this.drop_hover {
                            this.drop_hover = true;
                            cx.notify();
                        }
                    }))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        this.drop_hover = false;
                        this.set_background(paths.paths().first().cloned(), cx);
                    })),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered && this.drop_hover {
                    this.drop_hover = false;
                    cx.notify();
                }
            }))
            .id("preview-frame")
    }

    fn set_background(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(path) = path else { return };
        self.working.cast = None;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if trcc_media::is_image(&path) {
            self.video_job = None;
            self.working.bg_image = Some(path);
            self.working.bg_video = None;
            self.toast(format!("Background set to {name}"), cx);
        } else if trcc_media::is_video(&path) {
            let Some(ffmpeg) = trcc_media::find_ffmpeg() else {
                self.toast("ffmpeg.exe not found — place it next to trcc.exe or set TRCC_FFMPEG", cx);
                return;
            };
            let (rw, rh) = self.rotated_dims();
            let job = trcc_media::Job::start(ffmpeg, path, rw.round() as u32, rh.round() as u32);
            self.video_job = Some((job, name)); // replaces (and stops) any earlier one
            self.video_pct = 0;
        } else {
            self.toast(format!("Not a picture or video: {name}"), cx);
        }
        cx.notify();
    }

    /// Picks up transcode progress and the finished clip (on the frame tick).
    fn poll_video(&mut self, cx: &mut Context<Self>) {
        let Some((job, name)) = &self.video_job else { return };
        if let Some(r) = job.poll() {
            let name = name.clone();
            self.video_job = None;
            match r {
                Ok(p) => {
                    self.working.bg_image = Some(p.poster);
                    self.working.bg_video = Some(p.clip);
                    let secs = p.frames as u32 / trcc_render::CLIP_FPS;
                    self.toast(format!("Playing {name} on the LCD ({secs} s loop)"), cx);
                }
                Err(e) => self.toast(format!("Could not use {name}: {e}"), cx),
            }
            cx.notify();
        } else {
            let pct = (job.progress() * 100.) as u32;
            if pct != self.video_pct {
                self.video_pct = pct;
                cx.notify();
            }
        }
    }

    fn tick_preview_video(&mut self, cx: &mut Context<Self>) {
        if let Some(region) = self.working.cast {
            if !app_in_foreground() {
                return;
            }
            self.preview_clip = None;
            let seen = self.preview_frame.as_ref().map(|(n, _)| *n as u64);
            // the device worker publishes its frames; without a device, grab here (~6 fps)
            let frame = match crate::screencast::latest(seen) {
                Some((n, f)) if self.link.is_some() => Some((n, f)),
                _ if self.link.is_none() => {
                    let (w, h) = self.rotated_dims();
                    let (w, h) = (w.round() as u32, h.round() as u32);
                    if self.cast_grabber.as_ref().map(|g| g.size()) != Some((w, h)) {
                        self.cast_grabber = crate::screencast::Grabber::new(w, h);
                    }
                    let n = seen.map_or(0, |n| n + 1);
                    self.cast_grabber.as_mut().and_then(|g| g.grab(region)).map(|f| (n, f))
                }
                _ => None,
            };
            let Some((n, mut bgra)) = frame else { return };
            for p in bgra.pixels_mut() {
                p.0.swap(0, 2); // GPUI textures are BGRA
            }
            let image = Arc::new(RenderImage::new([image::Frame::new(bgra)]));
            if let Some((_, old)) = self.preview_frame.replace((n as usize, image)) {
                cx.drop_image(old, None);
            }
            cx.notify();
            return;
        }
        self.cast_grabber = None;
        let Some(path) = self.working.bg_video.clone() else {
            self.preview_clip = None;
            if let Some((_, old)) = self.preview_frame.take() {
                cx.drop_image(old, None);
            }
            return;
        };
        if !app_in_foreground() {
            return;
        }
        if self.preview_clip.as_ref().map(|c| c.path()) != Some(path.as_path()) {
            self.preview_clip = trcc_render::Clip::open(&path).ok();
        }
        let Some(clip) = self.preview_clip.as_mut() else { return };
        let i = trcc_render::clip::frame_at(clip.started().elapsed(), clip.len());
        if self.preview_frame.as_ref().is_some_and(|(n, _)| *n == i) {
            return;
        }
        let Some(frame) = clip.frame(i) else { return };
        let mut bgra = frame.clone();
        for p in bgra.pixels_mut() {
            p.0.swap(0, 2); // GPUI textures are BGRA
        }
        let image = Arc::new(RenderImage::new([image::Frame::new(bgra)]));
        if let Some((_, old)) = self.preview_frame.replace((i, image)) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    /// Records `working` as an undo step once it settles (not mid-drag), so a drag or a
    /// burst of clicks between two ticks is one step.
    fn record_history(&mut self) {
        if self.drag.is_none() && self.working != self.committed {
            let prev = std::mem::replace(&mut self.committed, self.working.clone());
            self.history.push(prev);
            if self.history.len() > 100 {
                self.history.remove(0);
            }
            self.future.clear();
            self.persist();
        }
    }

    /// Writes the user's themes and the working theme to disk.
    fn persist(&self) {
        crate::store::save(
            self.dev_w as u32,
            self.dev_h as u32,
            &crate::store::Saved {
                themes: self.themes.iter().filter(|t| t.user).cloned().collect(),
                working: Some(self.working.clone()),
                current: self.themes.get(self.current).map(|t| t.name.to_string()),
            },
        );
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        self.record_history();
        if let Some(prev) = self.history.pop() {
            self.future.push(std::mem::replace(&mut self.working, prev));
            self.after_history(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        self.record_history();
        if let Some(next) = self.future.pop() {
            self.history.push(std::mem::replace(&mut self.working, next));
            self.after_history(cx);
        }
    }

    fn after_history(&mut self, cx: &mut Context<Self>) {
        self.committed = self.working.clone();
        let sel = self.selected.filter(|&i| i < self.working.elements.len());
        self.select(sel, cx);
    }

    fn apply_layout(&mut self, elements: Vec<OverlayElement>, cx: &mut Context<Self>) {
        self.working.elements = elements;
        self.menu = None;
        self.select(None, cx);
        self.toast("Layout applied — Ctrl+Z to undo", cx);
    }

    fn clear_background(&mut self, cx: &mut Context<Self>) {
        self.video_job = None;
        self.working.bg_image = None;
        self.working.bg_video = None;
        self.working.cast = None;
        cx.notify();
    }

    /// Turns the screen cast on (with the last region) or off.
    fn toggle_cast(&mut self, cx: &mut Context<Self>) {
        self.working.cast = match self.working.cast {
            Some(_) => None,
            None => Some(self.flow),
        };
        cx.notify();
    }

    /// Changes the cast region; `f` edits a copy of it.
    fn edit_cast(&mut self, f: impl FnOnce(&mut [i32; 4]), cx: &mut Context<Self>) {
        let (sw, sh) = crate::screencast::screen_size();
        let mut r = self.flow;
        f(&mut r);
        r[2] = r[2].clamp(16, sw.max(16));
        r[3] = r[3].clamp(16, sh.max(16));
        r[0] = r[0].clamp(0, (sw - r[2]).max(0));
        r[1] = r[1].clamp(0, (sh - r[3]).max(0));
        self.flow = r;
        if self.working.cast.is_some() {
            self.working.cast = Some(r);
        }
        cx.notify();
    }

    fn pick_file(&mut self, what: &'static str, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(what.into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |p, cx| match what {
                    "Load PNG" => {
                        let path = paths[0].clone();
                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        p.working.mask = Some(path);
                        p.working.mask_on = true;
                        p.working.mask_at = None;
                        p.toast(format!("Overlay set to {name}"), cx);
                        cx.notify();
                    }
                    "Import theme" => p.import_theme(&paths[0], cx),
                    _ => p.set_background(paths.into_iter().next(), cx),
                })
                .ok();
            }
        })
        .detach();
    }

    /// Asks where to put the export folder, then writes the working theme there.
    fn export_theme(&mut self, cx: &mut Context<Self>) {
        let mut theme = self.working.clone();
        let typed = self.save_name.read(cx).text().trim().to_string();
        if !typed.is_empty() {
            theme.name = typed.into();
        }
        let dir = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Documents"))
            .unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(theme.name.as_ref()));
        cx.spawn(async move |this, cx| {
            let path = match rx.await {
                Ok(Ok(Some(path))) => path.with_extension(""), // a folder, whatever the dialog appended
                Ok(Err(e)) => {
                    let msg = format!("Can't open the save dialog: {e}");
                    this.update(cx, |p, cx| p.toast(msg, cx)).ok();
                    return;
                }
                _ => return,
            };
            let r = crate::theme_file::export(&theme, &path);
            this.update(cx, |p, cx| match r {
                Ok(()) => p.toast(format!("Exported to {}", path.display()), cx),
                Err(e) => p.toast(format!("Export failed: {e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Adds the theme in `path` (theme.json or the original's .tr) and shows it.
    fn import_theme(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let mut t = match crate::theme_file::import(path) {
            Ok(t) => t,
            Err(e) => return self.toast(format!("Import failed: {e}"), cx),
        };
        let base = t.name.to_string();
        let mut n = 2;
        while self.themes.iter().any(|x| x.name == t.name) {
            t.name = format!("{base} {n}").into();
            n += 1;
        }
        let name = t.name.clone();
        self.themes.push(t);
        self.carousel_pick.push(true);
        self.apply_theme(self.themes.len() - 1, cx);
        self.persist();
        self.toast(format!("Imported “{name}”"), cx);
    }

    fn render_bottom_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let bright = self.brightness.read(cx).value as i32;
        let label = |t: &'static str| {
            div()
                .text_size(px(13.))
                .text_color(theme::TEXT_DIM)
                .child(t)
        };
        div()
            .w_full()
            .max_w(px(580.))
            .flex()
            .items_end()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .items_center()
                    .child(label("Display Angle"))
                    .child(
                        div()
                            .id("angle")
                            .w(px(100.))
                            .h(px(30.))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded(theme::RADIUS_CONTROL)
                            .border_1()
                            .border_color(theme::BORDER_STRONG)
                            .cursor_pointer()
                            .hover(|s| s.border_color(theme::ACCENT))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    this.menu = Some((Menu::Angle, e.position));
                                    cx.notify();
                                }),
                            )
                            .child(format!("{}°", self.angle))
                            .child("▾"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .max_w(px(220.))
                    .h(px(30.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(theme::RADIUS_CONTROL)
                    .bg(theme::SURFACE)
                    .child("☀")
                    .child(
                        div()
                            .w(px(34.))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .bg(theme::BG)
                            .text_size(px(12.))
                            .child(bright.to_string()),
                    )
                    .child(div().flex_1().child(self.brightness.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .items_center()
                    .child(label("Save As"))
                    .child(
                        div()
                            .w(px(150.))
                            .h(px(30.))
                            .pl_2()
                            .flex()
                            .items_center()
                            .rounded(theme::RADIUS_CONTROL)
                            .border_1()
                            .border_color(theme::BORDER_STRONG)
                            .child(div().flex_1().child(self.save_name.clone()))
                            .child(icon_button(
                                "save",
                                "💾",
                                "Save theme (Ctrl+S)",
                                false,
                                cx.listener(|this, _, _, cx| this.save(cx)),
                            )),
                    ),
            )
    }

    fn render_tabs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .pt_3()
            .children(Tab::ALL.into_iter().map(|(t, glyph, label)| {
                let active = self.tab == t;
                div()
                    .id(label)
                    .h(px(32.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(theme::RADIUS_CONTROL)
                    .text_size(px(13.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme::ACCENT_SOFT).text_color(theme::TEXT))
                    .when(!active, |d| {
                        d.text_color(theme::TEXT_DIM)
                            .hover(|s| s.bg(theme::SURFACE_HOVER).text_color(theme::TEXT))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.tab != t {
                            this.tab = t;
                            this.tab_gen += 1;
                            cx.notify();
                        }
                    }))
                    .child(div().text_color(if active { theme::ACCENT } else { theme::TEXT_FAINT }).child(glyph))
                    .child(label)
            }))
    }

    /// Wide panels (e.g. 1600x720) get 3 larger columns; square/tall ones 5 compact columns.
    fn thumb_cols(&self) -> u16 {
        if self.dev_w / self.dev_h > 1.5 {
            3
        } else {
            5
        }
    }

    fn thumb_w(&self) -> f32 {
        if self.thumb_cols() == 3 {
            150.
        } else {
            88.
        }
    }

    fn theme_thumb(&self, i: usize, t: &LcdTheme, cx: &mut Context<Self>) -> impl IntoElement {
        let tw = self.thumb_w();
        let scale = tw / self.dev_w;
        let th = self.dev_h * scale;
        let layers = self.draw_theme(t, scale, false, cx);
        let active = i == self.current;
        let carousel = self.carousel;
        let picked = self.carousel_pick.get(i).copied().unwrap_or(false);
        div()
            .id(("theme", i))
            .group("thumb")
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .p_1()
            .rounded(theme::RADIUS_CARD)
            .cursor_pointer()
            .hover(|s| s.bg(theme::RAISED))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if !this.carousel && e.click_count() >= 2 {
                    // double-click a theme: open it in the editor
                    this.apply_theme(i, cx);
                    this.tab = Tab::Editor;
                    this.tab_gen += 1;
                } else if this.carousel {
                    if let Some(p) = this.carousel_pick.get_mut(i) {
                        *p = !*p;
                    }
                    cx.notify();
                } else {
                    this.apply_theme(i, cx);
                }
            }))
            .child(
                div()
                    .relative()
                    .w(px(tw))
                    .h(px(th))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .border_2()
                    .border_color(if active {
                        theme::ACCENT
                    } else {
                        gpui::transparent_black().into()
                    })
                    .children(layers)
                    .when(carousel, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(5.))
                                .bottom(px(5.))
                                .size(px(16.))
                                .rounded(px(3.))
                                .border_1()
                                .border_color(theme::TEXT)
                                .when(picked, |d| d.bg(theme::ACCENT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .child(if picked { "✓" } else { "" }),
                        )
                    })
                    .when(t.user && !carousel, |d| {
                        d.child(
                            div()
                                .id(("del", i))
                                .absolute()
                                .top(px(4.))
                                .right(px(4.))
                                .size(px(20.))
                                .invisible()
                                .group_hover("thumb", |s| s.visible())
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .bg(theme::SCRIM)
                                .text_size(px(12.))
                                .hover(|s| s.bg(theme::DANGER))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.confirm_delete = Some(i);
                                    cx.notify();
                                }))
                                .child("✕"),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(t.name.clone()),
            )
    }

    fn render_local(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let q = self.local_search.read(cx).text().to_lowercase();
        let themes = self.themes.clone();
        let thumbs: Vec<_> = themes
            .iter()
            .enumerate()
            .filter(|(_, t)| q.is_empty() || t.name.to_lowercase().contains(&q))
            .map(|(i, t)| self.theme_thumb(i, t, cx).into_any_element())
            .collect();
        let empty = thumbs.is_empty();
        let secs = self.carousel_secs;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .border_b_1()
                    .border_color(theme::ACCENT)
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::TEXT_DIM)
                            .child("Local Theme"),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .h(px(26.))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .bg(theme::SURFACE_DARK)
                            .child(self.local_search.clone()),
                    )
                    .child(div().flex_1())
                    .child(icon_button(
                        "export",
                        "⇪",
                        "Export current theme",
                        false,
                        cx.listener(|this, _, _, cx| this.export_theme(cx)),
                    ))
                    .child(icon_button(
                        "import",
                        "⇩",
                        "Import theme (theme.json or TRCC .tr)",
                        false,
                        cx.listener(|this, _, _, cx| this.pick_file("Import theme", cx)),
                    ))
                    .child(icon_button(
                        "carousel",
                        "⧉",
                        "Carousel: rotate through ticked themes",
                        self.carousel,
                        cx.listener(|this, _, _, cx| {
                            this.carousel = !this.carousel;
                            this.carousel_last = Instant::now();
                            let msg = if this.carousel {
                                "Carousel on — tick the themes to rotate"
                            } else {
                                "Carousel off"
                            };
                            this.toast(msg, cx);
                            cx.notify();
                        }),
                    ))
                    .child(stepper(
                        "interval",
                        "⏱",
                        format!("{secs} s"),
                        cx.listener(|this: &mut Self, step: &i32, _, cx| {
                            this.carousel_secs =
                                (this.carousel_secs as i32 + step.signum()).clamp(1, 120) as u32;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(self.thumb_cols())
                    .gap_3()
                    .children(thumbs),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .py_8()
                        .text_center()
                        .text_color(theme::TEXT_DIM)
                        .child("No themes match your search"),
                )
            })
            .into_any_element()
    }

    /// Online tab: the original TRCC's cloud backgrounds. A click downloads the video once
    /// (or uses one already on disk) and plays it as the background; layers stay.
    fn render_online(&mut self, cx: &mut Context<Self>) -> AnyElement {
        use crate::theme_file::{cloud_dest, cloud_video};
        if self.cloud.is_empty() {
            return missing_data("Cloud backgrounds").into_any_element();
        }
        let (w, h) = (self.dev_w as u32, self.dev_h as u32);
        let first = |p: &PathBuf| p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.chars().next());
        let cats: Vec<(usize, &'static str, char)> = CLOUD_CATS
            .iter()
            .enumerate()
            .filter(|(_, (_, c))| self.cloud.iter().any(|p| first(p) == Some(*c)))
            .map(|(i, &(n, c))| (i, n, c))
            .collect();
        let active = cats.iter().find(|c| c.0 == self.cloud_cat).or(cats.first()).map(|c| (c.0, c.2));
        let items: Vec<PathBuf> =
            self.cloud.iter().filter(|p| first(p) == active.map(|a| a.1)).cloned().collect();
        let tw = self.thumb_w();
        let th = tw * self.dev_h / self.dev_w;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::TEXT_DIM)
                    .child("Click one to play it as your background (downloaded once). Your layers stay."),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme::ACCENT)
                    .children(cats.into_iter().map(|(i, name, _)| {
                        let on = Some(i) == active.map(|a| a.0);
                        div()
                            .id(("ccat", i))
                            .relative()
                            .px_2()
                            .pb_1()
                            .text_size(px(13.))
                            .text_color(if on { theme::TEXT } else { theme::TEXT_DIM })
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::TEXT))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cloud_cat = i;
                                cx.notify();
                            }))
                            .child(name)
                            .when(on, |d| {
                                d.child(div().absolute().bottom_0().left_0().h(px(2.)).w_full().bg(theme::ACCENT))
                            })
                    })),
            )
            .child(div().grid().grid_cols(self.thumb_cols()).gap_3().children(items.into_iter().map(|p| {
                let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let on_disk = cloud_video(&p, w, h).is_some();
                let progress = self.downloads.get(&name).map(|total| {
                    let total = total.load(std::sync::atomic::Ordering::Relaxed);
                    let got = std::fs::metadata(cloud_dest(w, h, &name).with_extension("part")).map_or(0, |m| m.len());
                    if total > 0 { (got as f32 / total as f32).min(1.) } else { 0. }
                });
                let thumb = p.clone();
                div()
                    .id(SharedString::from(format!("c-{name}")))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_cloud(thumb.clone(), cx)))
                    .child(
                        div()
                            .relative()
                            .w(px(tw))
                            .h(px(th))
                            .rounded(px(5.))
                            .overflow_hidden()
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .hover(|s| s.border_color(theme::ACCENT))
                            .child(img(p).size_full().object_fit(ObjectFit::Cover))
                            .when(!on_disk && progress.is_none(), |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(3.))
                                        .right(px(4.))
                                        .text_size(px(11.))
                                        .text_color(theme::TEXT)
                                        .child("☁"),
                                )
                            })
                            .when_some(progress, |d, p| {
                                d.child(div().absolute().size_full().bg(theme::SCRIM)).child(
                                    div().absolute().bottom_0().left_0().h(px(4.)).w(relative(p)).bg(theme::ACCENT),
                                )
                            }),
                    )
                    .child(div().text_size(px(12.)).text_color(theme::TEXT_DIM).child(name))
            })))
            .into_any_element()
    }

    fn pick_cloud(&mut self, thumb: PathBuf, cx: &mut Context<Self>) {
        let (w, h) = (self.dev_w as u32, self.dev_h as u32);
        if let Some(v) = crate::theme_file::cloud_video(&thumb, w, h) {
            self.set_background(Some(v), cx);
            return;
        }
        let Some(name) = thumb.file_stem().map(|s| s.to_string_lossy().to_string()) else { return };
        if self.downloads.contains_key(&name) {
            return;
        }
        let total = Arc::new(std::sync::atomic::AtomicU64::new(0));
        self.downloads.insert(name.clone(), total.clone());
        cx.notify();
        let n = name.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::theme_file::fetch_cloud(w, h, &n, &total) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |p, cx| {
                p.downloads.remove(&name);
                match r {
                    Ok(v) => p.set_background(Some(v), cx),
                    Err(e) => p.toast(format!("Could not download {name}: {e}"), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Overlays tab: the original TRCC's overlay + layout templates. A click puts the
    /// template's overlay picture and layers over the current background.
    fn render_gallery(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (w, h) = (self.dev_w as u32, self.dev_h as u32);
        let list = self.overlays.get_or_insert_with(|| {
            let Some(dir) = crate::theme_file::data_dir().map(|d| d.join("Web").join(format!("zt{w}{h}"))) else {
                return Vec::new();
            };
            crate::theme_file::load_folders(&dir)
                .into_iter()
                .map(|t| {
                    let thumb = dir.join(t.name.as_ref()).join("Theme.png");
                    (t, thumb)
                })
                .collect()
        });
        if list.is_empty() {
            return missing_data("Overlay templates").into_any_element();
        }
        let items: Vec<(usize, SharedString, PathBuf)> =
            list.iter().enumerate().map(|(i, (t, p))| (i, t.name.clone(), p.clone())).collect();
        let tw = self.thumb_w();
        let th = tw * self.dev_h / self.dev_w;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::TEXT_DIM)
                    .child("Click one to put its overlay and layers over your current background."),
            )
            .child(div().grid().grid_cols(self.thumb_cols()).gap_3().children(items.into_iter().map(
                |(i, name, thumb)| {
                    div()
                        .id(("ovl", i))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_overlay(i, cx)))
                        .child(
                            div()
                                .w(px(tw))
                                .h(px(th))
                                .rounded(px(5.))
                                .overflow_hidden()
                                .border_2()
                                .border_color(gpui::transparent_black())
                                .hover(|s| s.border_color(theme::ACCENT))
                                .child(img(thumb).size_full().object_fit(ObjectFit::Cover)),
                        )
                        .child(div().text_size(px(12.)).text_color(theme::TEXT_DIM).child(name))
                },
            )))
            .into_any_element()
    }

    fn apply_overlay(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((t, _)) = self.overlays.as_ref().and_then(|l| l.get(i)) else { return };
        let t = t.clone();
        self.working.elements = t.elements;
        self.working.mask = t.mask;
        self.working.mask_on = t.mask_on;
        self.working.mask_at = t.mask_at;
        self.selected = None;
        self.toast(format!("Overlay {} applied — Ctrl+Z undoes, Save As keeps it", t.name), cx);
        cx.notify();
    }

    fn set_size(&mut self, i: usize, size: f32, cx: &mut Context<Self>) {
        if let Some(el) = self.working.elements.get_mut(i) {
            el.size = size.clamp(MIN_SIZE, MAX_SIZE).round();
            cx.notify();
        }
    }

    /// Customize tab: Background (picture / video / gradient, drop anywhere on the card),
    /// Layers (every element with inline size and delete) beside the selected element's
    /// properties, and the rarely used source options folded under Advanced.
    fn render_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let card = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded(theme::RADIUS_CARD)
                .bg(theme::RAISED)
        };
        let heading = |title: &'static str, hint: &'static str| {
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(div().text_size(px(15.)).text_color(theme::TEXT).child(title))
                .child(div().text_size(px(12.)).text_color(theme::TEXT_FAINT).child(hint))
        };

        // ---- Background ----
        let (rw, rh) = self.rotated_dims();
        let tw = 120.;
        let th = tw * rh / rw;
        let w = &self.working;
        let (kind, detail) = match (&w.bg_video, &w.bg_image) {
            _ if w.cast.is_some() => (
                "Screen cast",
                "Part of your screen, live on the LCD (about 12 fps, low priority). Pick the area below.".to_string(),
            ),
            (Some(_), _) => (
                "Video",
                format!(
                    "Loops on the LCD at up to {} fps. Prepared once — playing costs almost no CPU.",
                    trcc_render::CLIP_FPS
                ),
            ),
            (None, Some(p)) => (
                "Picture",
                p.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
            (None, None) => ("Colour gradient", "Pick one below, or use a picture or video".into()),
        };
        let bg = w.bg;
        let bg_image = w.bg_image.clone();
        let busy = self.video_job.as_ref().map(|(_, n)| n.clone());
        let pct = self.video_pct;
        let has_media = w.bg_image.is_some() || w.bg_video.is_some() || w.cast.is_some();
        let casting = w.cast.is_some();
        let flow = self.flow;
        let swatches: Vec<_> = model::gallery().into_iter().take(12).collect();
        let background = card("bg-card")
            .border_2()
            .border_color(if self.drop_hover { theme::ACCENT } else { gpui::transparent_black().into() })
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::ACCENT_SOFT))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drop_hover = false;
                this.set_background(paths.paths().first().cloned(), cx);
            }))
            .child(heading("Background", "drop a picture or video anywhere here"))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(tw))
                            .h(px(th))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(theme::BORDER_STRONG)
                            .bg(linear_gradient(
                                135.,
                                linear_color_stop(widgets::rgb_hex(bg.0), 0.),
                                linear_color_stop(widgets::rgb_hex(bg.1), 1.),
                            ))
                            .when_some(bg_image, |d, p| {
                                d.child(img(p).absolute().size_full().object_fit(ObjectFit::Cover))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_size(px(14.)).text_color(theme::TEXT).child(kind))
                            .child(div().text_size(px(12.)).text_color(theme::TEXT_DIM).child(detail))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(button("bg-pic", "🖼  Picture…", true).on_click(
                                        cx.listener(|this, _, _, cx| this.pick_file("Choose a picture", cx)),
                                    ))
                                    .child(button("bg-vid", "🎬  Video…", true).on_click(
                                        cx.listener(|this, _, _, cx| this.pick_file("Choose a video", cx)),
                                    ))
                                    .child(button("bg-cast", "🖥  Screen", !casting).on_click(
                                        cx.listener(|this, _, _, cx| this.toggle_cast(cx)),
                                    ))
                                    .when(has_media, |d| {
                                        d.child(button("bg-clear", "Remove", false).on_click(
                                            cx.listener(|this, _, _, cx| this.clear_background(cx)),
                                        ))
                                    }),
                            ),
                    ),
            )
            .when(casting, |d| {
                let step = |i: usize, scale: i32| {
                    cx.listener(move |this: &mut Self, s: &i32, _, cx| {
                        this.edit_cast(|r| r[i] += s * scale, cx)
                    })
                };
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(div().text_size(px(13.)).child("Area"))
                        .child(stepper("fx", "X", flow[0].to_string(), step(0, 10)))
                        .child(stepper("fy", "Y", flow[1].to_string(), step(1, 10)))
                        .child(stepper("fw", "W", flow[2].to_string(), step(2, 10)))
                        .child(stepper("fh", "H", flow[3].to_string(), step(3, 10)))
                        .child(button("cast-full", "Whole screen", false).on_click(cx.listener(|this, _, _, cx| {
                            let (sw, sh) = crate::screencast::screen_size();
                            this.edit_cast(|r| *r = [0, 0, sw, sh], cx)
                        })))
                        .child(button("cast-centre", "Centre", false).on_click(cx.listener(|this, _, _, cx| {
                            let (sw, sh) = crate::screencast::screen_size();
                            this.edit_cast(|r| *r = [sw / 4, sh / 4, sw / 2, sh / 2], cx)
                        }))),
                )
            })
            .when_some(busy, |d, name| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.))
                                .text_color(theme::TEXT_DIM)
                                .child(format!(
                                    "Preparing {name} for the LCD — {pct}% (one time, low priority)"
                                ))
                                .child(div().flex_1())
                                .child(button("bg-cancel", "Cancel", false).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.video_job = None;
                                        cx.notify();
                                    },
                                ))),
                        )
                        .child(progress_bar(pct)),
                )
            })
            .child({
                let mask_name = self
                    .working
                    .mask
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string());
                // an overlay smaller than the panel can be moved; its centre, defaulting to the middle
                let (rw, rh) = self.rotated_dims();
                let mask_pos = self
                    .working
                    .mask
                    .as_ref()
                    .and_then(|m| self.mask_size(m))
                    .filter(|&(mw, mh)| (mw as f32) < rw.round() || (mh as f32) < rh.round())
                    .filter(|&(mw, mh)| mw as f32 <= rw.round() && mh as f32 <= rh.round())
                    .map(|_| self.working.mask_at.unwrap_or((rw / 2., rh / 2.)));
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .child(div().text_color(theme::TEXT).child("Overlay"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme::TEXT_DIM)
                            .child(mask_name.clone().unwrap_or_else(|| "PNG with transparency, drawn above the background".into())),
                    )
                    .when(mask_name.is_some(), |d| {
                        d.child(toggle(
                            "mask",
                            self.working.mask_on,
                            cx.listener(|this, _, _, cx| {
                                this.working.mask_on = !this.working.mask_on;
                                cx.notify();
                            }),
                        ))
                        .child(button("mask-clear", "Remove", false).on_click(cx.listener(|this, _, _, cx| {
                            this.working.mask = None;
                            this.working.mask_at = None;
                            cx.notify();
                        })))
                    })
                    .when_some(mask_pos, |d, (x, y)| {
                        let step = |i: usize| {
                            cx.listener(move |this: &mut Self, s: &i32, _, cx| {
                                let (rw, rh) = this.rotated_dims();
                                let (mut x, mut y) = this.working.mask_at.unwrap_or((rw / 2., rh / 2.));
                                if i == 0 { x = (x + *s as f32).clamp(0., rw) } else { y = (y + *s as f32).clamp(0., rh) }
                                this.working.mask_at = Some((x, y));
                                cx.notify();
                            })
                        };
                        d.child(stepper("mx", "X", format!("{}", x as i32), step(0)))
                            .child(stepper("my", "Y", format!("{}", y as i32), step(1)))
                    })
                    .child(button("load-png", "Load PNG…", false).on_click(
                        cx.listener(|this, _, _, cx| this.pick_file("Load PNG", cx)),
                    ))
            })
            .child(
                div().flex().flex_wrap().gap(px(6.)).children(swatches.into_iter().map(|(name, _, g)| {
                    let chosen = !has_media && g == bg;
                    div()
                        .id(SharedString::from(format!("bgsw-{name}")))
                        .w(px(34.))
                        .h(px(24.))
                        .rounded(px(5.))
                        .border_2()
                        .border_color(if chosen { theme::ACCENT } else { theme::BORDER })
                        .bg(linear_gradient(
                            135.,
                            linear_color_stop(widgets::rgb_hex(g.0), 0.),
                            linear_color_stop(widgets::rgb_hex(g.1), 1.),
                        ))
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme::ACCENT_HOVER))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.working.bg = g;
                            this.clear_background(cx);
                        }))
                })),
            );

        // ---- Layers ----
        let elements = self.working.elements.clone();
        let rows: Vec<AnyElement> = elements
            .iter()
            .enumerate()
            .map(|(i, el)| {
                let (name, color) = self.element_name(el, cx);
                let value = self.element_text(el, cx);
                let sel = self.selected == Some(i);
                let hidden = el.hidden;
                div()
                    .id(("layer", i))
                    .when(hidden, |d| d.opacity(0.45))
                    .h(px(36.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(sel, |d| d.bg(theme::ACCENT_SOFT))
                    .when(!sel, |d| d.hover(|s| s.bg(theme::SURFACE_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(Some(i), cx)))
                    .child(icon_button(
                        ("lv", i * 4 + 3),
                        if hidden { "○" } else { "◉" },
                        if hidden { "Show layer" } else { "Hide layer" },
                        false,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(el) = this.working.elements.get_mut(i) {
                                el.hidden = !el.hidden;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(widgets::rgb_hex(el.color)))
                    .child(
                        div()
                            .w(px(84.))
                            .flex_none()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(color)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(theme::TEXT)
                            .child(value),
                    )
                    .child(icon_button(("lx", i * 4 + 2), "✕", "Delete", false, cx.listener(move |this, _, _, cx| {
                        this.selected = Some(i);
                        this.remove_selected(cx);
                    })))
                    .into_any_element()
            })
            .collect();
        let layers = card("layers")
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(heading("Layers", ""))
                    .child(div().flex_1())
                    .child(icon_button("undo", "↶", "Undo (Ctrl+Z)", false, cx.listener(|this, _, _, cx| this.undo(cx))))
                    .child(icon_button("redo", "↷", "Redo (Ctrl+Y)", false, cx.listener(|this, _, _, cx| this.redo(cx))))
                    .child(
                        button("layouts", "Layouts ▾", false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                this.menu = Some((Menu::Layouts, e.position));
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        button("add-el", "+ Add", true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                this.add_at = None;
                                this.menu = Some((Menu::AddElement, e.position));
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(div().flex().flex_col().gap(px(2.)).children(rows).when(elements.is_empty(), |d| {
                d.child(
                    div()
                        .py_4()
                        .text_size(px(13.))
                        .text_color(theme::TEXT_DIM)
                        .child("No layers yet — + Add, or double-click the preview."),
                )
            }));

        // ---- Selected element ----
        let sel = self.selected.and_then(|i| self.working.elements.get(i).cloned().map(|e| (i, e)));
        let props = card("props").w(px(260.)).flex_none().child(match sel {
            None => div()
                .flex()
                .flex_col()
                .gap_2()
                .text_size(px(13.))
                .text_color(theme::TEXT_DIM)
                .child(div().text_size(px(15.)).text_color(theme::TEXT).child("Selected layer"))
                .child("Click a layer here or on the preview.")
                .child("On the preview: drag to move, drag the corner or scroll the wheel to resize, arrows nudge, +/− resize, Delete removes.")
                .into_any_element(),
            Some((i, el)) => {
                let is_text = matches!(el.kind, ElementKind::Text(_));
                let u = self.dev_h;
                let presets = [("S", 0.06), ("M", 0.09), ("L", 0.14), ("XL", 0.22)];
                let (content, content_color) = self.element_name(&el, cx);
                let formats = el.formats();
                let is_metric = matches!(el.kind, ElementKind::Metric(_));
                let field = |child: AnyElement| {
                    div()
                        .h(px(30.))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(theme::SURFACE_DARK)
                        .child(child)
                };
                let sub = |t: &'static str| div().text_size(px(12.)).text_color(theme::TEXT_DIM).child(t);
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_size(px(15.)).text_color(theme::TEXT).child("Selected layer"))
                    // ---- content ----
                    .child(sub("Shows"))
                    .child(
                        div()
                            .id("content")
                            .h(px(30.))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme::BORDER_STRONG)
                            .cursor_pointer()
                            .hover(|s| s.border_color(theme::ACCENT))
                            .text_size(px(13.))
                            .text_color(content_color)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    this.menu = Some((Menu::ChangeContent, e.position));
                                    cx.notify();
                                }),
                            )
                            .child(content)
                            .child(div().text_color(theme::TEXT_DIM).child("▾")),
                    )
                    .when(is_text, |d| d.child(field(self.text_edit.clone().into_any_element())))
                    .child(field(self.label_edit.clone().into_any_element()))
                    .when(!formats.is_empty(), |d| {
                        d.child(div().flex().flex_wrap().gap_1().children(formats.iter().enumerate().map(
                            |(f, (_, name))| {
                                chip(("fmt", f), name, el.format == f).on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(el) = this.working.elements.get_mut(i) {
                                        el.format = f;
                                        cx.notify();
                                    }
                                }))
                            },
                        )))
                    })
                    .when(is_metric, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(13.))
                                .child(toggle(
                                    "unit",
                                    el.unit,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(el) = this.working.elements.get_mut(i) {
                                            el.unit = !el.unit;
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child("Show unit"),
                        )
                    })
                    // ---- style ----
                    .child(sub("Style"))
                    .child(
                        div()
                            .id("font")
                            .h(px(30.))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme::BORDER_STRONG)
                            .cursor_pointer()
                            .hover(|s| s.border_color(theme::ACCENT))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    this.menu = Some((Menu::Font, e.position));
                                    cx.notify();
                                }),
                            )
                            .child(div().font_family(el.font.family()).text_size(px(14.)).child(el.font.family()))
                            .child(div().text_color(theme::TEXT_DIM).child("▾")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(chip("bold", "B", el.bold).font_weight(gpui::FontWeight::BOLD).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(el) = this.working.elements.get_mut(i) {
                                        el.bold = !el.bold;
                                        cx.notify();
                                    }
                                },
                            )))
                            .children([(Align::Left, "⇤"), (Align::Center, "↔"), (Align::Right, "⇥")].into_iter().map(
                                |(a, glyph)| {
                                    chip(("align", a as usize), glyph, el.align == a).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some(el) = this.working.elements.get_mut(i) {
                                                el.align = a;
                                                cx.notify();
                                            }
                                        },
                                    ))
                                },
                            ))
                            .child(chip("outline", "Outline", el.outline).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(el) = this.working.elements.get_mut(i) {
                                        el.outline = !el.outline;
                                        cx.notify();
                                    }
                                },
                            ))),
                    )
                    .child(sub("Size"))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(presets.into_iter().map(|(label, k)| {
                                let target = (u * k).round();
                                let on = (el.size - target).abs() < 1.;
                                div()
                                    .id(label)
                                    .flex_1()
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.))
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .when(on, |d| d.bg(theme::ACCENT).text_color(theme::TEXT_ON_ACCENT))
                                    .when(!on, |d| d.bg(theme::SURFACE_DARK).hover(|s| s.bg(theme::SURFACE_HOVER)))
                                    .on_click(cx.listener(move |this, _, _, cx| this.set_size(i, target, cx)))
                                    .child(label)
                            })),
                    )
                    .child(stepper("es", "px", format!("{}", el.size as i32), cx.listener(move |this: &mut Self, s: &i32, _, cx| {
                        let size = this.working.elements.get(i).map_or(0., |e| e.size);
                        this.set_size(i, size + *s as f32, cx)
                    })))
                    .child(div().text_size(px(12.)).text_color(theme::TEXT_DIM).child("Position"))
                    .child(stepper("ex", "X", format!("{}", el.x as i32), cx.listener(|this: &mut Self, s: &i32, _, cx| this.nudge(*s as f32, 0., cx))))
                    .child(stepper("ey", "Y", format!("{}", el.y as i32), cx.listener(|this: &mut Self, s: &i32, _, cx| this.nudge(0., *s as f32, cx))))
                    .child(div().text_size(px(12.)).text_color(theme::TEXT_DIM).child("Colour"))
                    .child(
                        div().flex().flex_wrap().gap(px(5.)).children(theme::SWATCHES.iter().map(|&c| {
                            let chosen = el.color == c;
                            div()
                                .id(("sw", c as usize))
                                .size(px(20.))
                                .rounded(px(4.))
                                .bg(widgets::rgb_hex(c))
                                .border_2()
                                .border_color(if chosen { theme::ACCENT } else { theme::BORDER })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(el) = this.working.elements.get_mut(i) {
                                        el.color = c;
                                        cx.notify();
                                    }
                                }))
                        })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(button("up-el", "▲ Up", false).on_click(cx.listener(|this, _, _, cx| this.move_selected(-1, cx))))
                            .child(button("down-el", "▼ Down", false).on_click(cx.listener(|this, _, _, cx| this.move_selected(1, cx))))
                            .child(button("dup", "Duplicate", false).on_click(cx.listener(|this, _, _, cx| this.duplicate(cx))))
                            .child(button("del-el", "Delete", false).text_color(theme::DANGER).on_click(cx.listener(|this, _, _, cx| this.remove_selected(cx)))),
                    )
                    .into_any_element()
            }
        });

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(background)
            .child(div().flex().gap_3().items_start().child(layers).child(props))
            .into_any_element()
    }

    /// Floating toolbar above the selected element on the preview: size, colour, text,
    /// duplicate, delete. Hidden while dragging or while a menu is open.
    fn render_element_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(i), Some(b), None, None) = (self.selected, self.preview_bounds, self.drag.as_ref(), self.menu) else {
            return div().into_any_element();
        };
        let Some(el) = self.working.elements.get(i).cloned() else {
            return div().into_any_element();
        };
        let scale = self.preview_scale();
        let (u, v) = self.to_preview(el.x, el.y);
        let top = b.top() + px(v * scale - el.size * scale * 0.65 - 50.);
        let at = gpui::point(b.left() + px(u * scale - 210.), top.max(b.top() - px(60.)));
        let is_text = matches!(el.kind, ElementKind::Text(_));
        let sep = || div().w(px(1.)).h(px(20.)).bg(theme::BORDER);
        let bar = div()
            .id("el-toolbar")
            .occlude()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .rounded(theme::RADIUS_CONTROL)
            .bg(theme::RAISED)
            .border_1()
            .border_color(theme::BORDER_STRONG)
            .shadow_lg()
            .child(icon_button("tb-smaller", "−", "Smaller  (-)", false, cx.listener(|this, _, _, cx| this.resize_selected(1. / 1.08, cx))))
            .child(div().w(px(30.)).text_center().text_size(px(13.)).child(format!("{}", el.size as i32)))
            .child(icon_button("tb-bigger", "+", "Bigger  (+)", false, cx.listener(|this, _, _, cx| this.resize_selected(1.08, cx))))
            .child(sep())
            .child(div().flex().gap(px(3.)).px_1().children(theme::SWATCHES.iter().map(|&c| {
                let chosen = el.color == c;
                div()
                    .id(("tb-sw", c as usize))
                    .size(px(16.))
                    .rounded(px(4.))
                    .bg(widgets::rgb_hex(c))
                    .border_2()
                    .border_color(if chosen { theme::ACCENT } else { theme::BORDER })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(el) = this.selected.and_then(|i| this.working.elements.get_mut(i)) {
                            el.color = c;
                            cx.notify();
                        }
                    }))
            })))
            // the editor tab shows the same input; one view can't be drawn twice
            .when(is_text && self.tab != Tab::Editor, |d| {
                d.child(sep()).child(
                    div()
                        .w(px(140.))
                        .h(px(28.))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(theme::SURFACE_DARK)
                        .child(self.text_edit.clone()),
                )
            })
            .child(sep())
            .child(icon_button("tb-dup", "⧉", "Duplicate  (Ctrl+D)", false, cx.listener(|this, _, _, cx| this.duplicate(cx))))
            .child(icon_button("tb-del", "🗑", "Delete  (Del)", false, cx.listener(|this, _, _, cx| this.remove_selected(cx))));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(bar))
            .with_priority(1)
            .into_any_element()
    }

    fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let (w, h) = (self.dev_w, self.dev_h);
        if let Some(el) = self.selected.and_then(|i| self.working.elements.get_mut(i)) {
            el.x = (el.x + dx).clamp(0., w);
            el.y = (el.y + dy).clamp(0., h);
            cx.notify();
        }
    }

    fn duplicate(&mut self, cx: &mut Context<Self>) {
        if let Some(mut el) = self
            .selected
            .and_then(|i| self.working.elements.get(i).cloned())
        {
            el.x = (el.x + 12.).min(self.dev_w);
            el.y = (el.y + 12.).min(self.dev_h);
            self.working.elements.push(el);
            let i = self.working.elements.len() - 1;
            self.select(Some(i), cx);
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Only when the page itself is focused, so text fields keep their arrow keys.
        if !self.focus.is_focused(window) {
            return;
        }
        let k = &e.keystroke;
        let step = if k.modifiers.shift { 10. } else { 1. };
        match k.key.as_str() {
            "left" => self.nudge(-step, 0., cx),
            "right" => self.nudge(step, 0., cx),
            "up" => self.nudge(0., -step, cx),
            "down" => self.nudge(0., step, cx),
            "delete" | "backspace" => self.remove_selected(cx),
            "+" | "=" => self.resize_selected(1.08, cx),
            "-" => self.resize_selected(1. / 1.08, cx),
            "d" if k.modifiers.secondary() => self.duplicate(cx),
            "z" if k.modifiers.secondary() && k.modifiers.shift => self.redo(cx),
            "z" if k.modifiers.secondary() => self.undo(cx),
            "y" if k.modifiers.secondary() => self.redo(cx),
            "escape" => self.select(None, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some((menu, pos)) = self.menu else {
            return div().into_any_element();
        };
        let item = |id: SharedString, label: SharedString, color: gpui::Rgba| {
            div()
                .id(id)
                .px_2()
                .py(px(4.))
                .rounded(px(5.))
                .text_size(px(13.))
                .text_color(color)
                .cursor_pointer()
                .hover(|s| s.bg(theme::SURFACE))
                .child(label)
        };
        let body = match menu {
            Menu::Angle => div()
                .flex()
                .flex_col()
                .children([0u16, 90, 180, 270].into_iter().map(|a| {
                    item(
                        format!("ang{a}").into(),
                        format!("{a}°").into(),
                        if a == self.angle {
                            theme::ACCENT
                        } else {
                            theme::TEXT
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.angle = a;
                        this.menu = None;
                        cx.notify();
                    }))
                })),
            Menu::Font => {
                let current = self.selected.and_then(|i| self.working.elements.get(i)).map(|e| e.font);
                div().flex().flex_col().children(Font::ALL.into_iter().map(|f| {
                    item(
                        SharedString::from(format!("font-{}", f.family())),
                        f.family().into(),
                        if Some(f) == current { theme::ACCENT } else { theme::TEXT },
                    )
                    .font_family(f.family())
                    .text_size(px(15.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(el) = this.selected.and_then(|i| this.working.elements.get_mut(i)) {
                            el.font = f;
                        }
                        this.menu = None;
                        cx.notify();
                    }))
                }))
            }
            Menu::Layouts => {
                let (w, h) = (self.dev_w, self.dev_h);
                div().flex().flex_col().children(model::layouts(w, h).into_iter().map(|(name, els)| {
                    item(SharedString::from(format!("lay-{name}")), name.into(), theme::TEXT).on_click(
                        cx.listener(move |this, _, _, cx| this.apply_layout(els.clone(), cx)),
                    )
                }))
            }
            Menu::AddElement | Menu::ChangeContent => {
                let hub = self.hub.read(cx);
                let sensors: Vec<_> = Category::ALL
                    .iter()
                    .flat_map(|&c| {
                        hub.by_category(c)
                            .map(move |s| (s.id, format!("{}  {}", c.label(), s.label), c.color()))
                            .collect::<Vec<_>>()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .pb_1()
                            .border_b_1()
                            .border_color(theme::BORDER)
                            .child(icon_button(
                                "add-time",
                                "🕑",
                                "Time",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.add_element(ElementKind::Time, cx)
                                }),
                            ))
                            .child(icon_button(
                                "add-wd",
                                "7",
                                "Weekday",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.add_element(ElementKind::Weekday, cx)
                                }),
                            ))
                            .child(icon_button(
                                "add-date",
                                "▦",
                                "Date",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.add_element(ElementKind::Date, cx)
                                }),
                            ))
                            .child(icon_button(
                                "add-text",
                                "Tт",
                                "Custom text",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.add_element(ElementKind::Text("Text".into()), cx)
                                }),
                            )),
                    )
                    .child(
                        div()
                            .id("add-list")
                            .max_h(px(320.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(sensors.into_iter().map(|(id, label, color)| {
                                item(format!("adds{id}").into(), label.into(), color).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.add_element(ElementKind::Metric(id), cx)
                                    }),
                                )
                            })),
                    )
            }
        };
        deferred(
            anchored()
                .position(pos)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .id("menu")
                        .occlude()
                        .min_w(px(140.))
                        .max_w(px(260.))
                        .p_1()
                        .rounded(theme::RADIUS_CARD)
                        .bg(theme::RAISED)
                        .border_1()
                        .border_color(theme::BORDER)
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            this.add_at = None;
                            cx.notify();
                        }))
                        .child(body)
                        .with_animation(
                            ("menu-in", (pos.x / px(1.)) as usize),
                            theme::enter(150),
                            |d, t| d.opacity(t),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn render_confirm(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(i) = self.confirm_delete else {
            return div().into_any_element();
        };
        let name = self
            .themes
            .get(i)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        deferred(
            div()
                .id("confirm-scrim")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::SCRIM)
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_delete = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("confirm")
                        .w(px(340.))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .rounded(theme::RADIUS_CARD)
                        .border_1()
                        .border_color(theme::BORDER)
                        .bg(theme::RAISED)
                        .border_1()
                        .border_color(theme::BORDER)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(16.)).child(format!("Delete “{name}”?")))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme::TEXT_DIM)
                                .child("This removes the theme from Local Theme."),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(button("cancel", "Cancel", false).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.confirm_delete = None;
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    button("delete", "Delete", true)
                                        .bg(theme::DANGER)
                                        .text_color(theme::TEXT)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.confirm_delete = None;
                                            if i < this.themes.len() {
                                                let t = this.themes.remove(i);
                                                this.carousel_pick.remove(i);
                                                if this.current >= this.themes.len()
                                                    || this.current == i
                                                {
                                                    this.current = 0;
                                                }
                                                this.toast(format!("Deleted “{}”", t.name), cx);
                                                this.persist();
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .with_animation("confirm-in", theme::enter(220), |d, t| {
                            d.opacity(t).mt(px((1. - t) * 16.))
                        }),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }
}

impl Focusable for LcdPage {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LcdPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_body = match self.tab {
            Tab::Local => self.render_local(cx),
            Tab::Online => self.render_online(cx),
            Tab::Gallery => self.render_gallery(cx),
            Tab::Editor => self.render_editor(cx),
        };
        let gen = self.tab_gen;
        div()
            .id("lcd")
            .key_context("LcdPage")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            // the preview's own mouse-up misses releases over its children: end drags here
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            .relative()
            .size_full()
            .flex()
            .gap_5()
            .p_5()
            .child(
                div()
                    .flex_1()
                    .min_w(px(420.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_h(px(200.))
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child({
                                let this = cx.entity();
                                canvas(
                                    move |b, _, cx| {
                                        let size = (f32::from(b.size.width), f32::from(b.size.height));
                                        this.update(cx, |p, cx| {
                                            if p.stage != Some(size) {
                                                p.stage = Some(size);
                                                cx.notify();
                                            }
                                        })
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full()
                            })
                            .child(self.render_preview(cx)),
                    )
                    .child(self.render_bottom_bar(cx)),
            )
            .child(
                div()
                    .w(px(680.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .rounded(theme::RADIUS_CARD)
                    .border_1()
                    .border_color(theme::BORDER)
                    .bg(theme::SURFACE)
                    .child(self.render_tabs(cx))
                    .child(
                        div()
                            .id("tab-body")
                            .flex_1()
                            .m_3()
                            .p_4()
                            .rounded(theme::RADIUS_CARD)
                            .bg(theme::BG)
                            .overflow_y_scroll()
                            .child(div().child(tab_body).with_animation(
                                ("tab-in", gen),
                                theme::enter(240),
                                |d, t| d.opacity(t).ml(px((1. - t) * 18.)),
                            )),
                    ),
            )
            .child(self.render_element_toolbar(cx))
            .child(self.render_menu(cx))
            .child(self.render_confirm(cx))
    }
}

/// Thin progress bar, `pct` 0..=100.
fn progress_bar(pct: u32) -> impl IntoElement {
    div()
        .w_full()
        .h(px(4.))
        .rounded(px(2.))
        .bg(theme::SURFACE_HOVER)
        .child(
            div()
                .h_full()
                .rounded(px(2.))
                .bg(theme::ACCENT)
                .w(relative(pct.min(100) as f32 / 100.)),
        )
}

/// True while a window of this process is the foreground window.
fn app_in_foreground() -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: read-only queries; a null window yields pid 0.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid == GetCurrentProcessId()
    }
}

/// Share of the text's width left of its x (see `trcc_render::TextItem::anchor`).
fn anchor(a: Align) -> f32 {
    match a {
        Align::Left => 0.,
        Align::Center => 0.5,
        Align::Right => 1.,
    }
}

/// Small toggle chip for the property panel.
fn chip(id: impl Into<gpui::ElementId>, label: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(26.))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .text_size(px(12.))
        .cursor_pointer()
        .when(on, |d| d.bg(theme::ACCENT).text_color(theme::TEXT_ON_ACCENT))
        .when(!on, |d| d.bg(theme::SURFACE_DARK).hover(|s| s.bg(theme::SURFACE_HOVER)))
        .child(label)
}

/// Online tab categories: the first letter of a cloud background's name (names are ours).
const CLOUD_CATS: [(&str, char); 6] =
    [("Tech", 'a'), ("HUD", 'b'), ("Neon", 'c'), ("Space", 'd'), ("Cartoon", 'e'), ("Colour", 'y')];

/// Shown when the original TRCC's data folder is not installed.
fn missing_data(what: &str) -> impl IntoElement {
    div()
        .p_4()
        .text_size(px(13.))
        .text_color(theme::TEXT_DIM)
        .child(format!(
            "{what} come from the original TRCC's data folder (C:\\TRCCCAP\\Data\\USBLCD). Install the original once to get them."
        ))
}
