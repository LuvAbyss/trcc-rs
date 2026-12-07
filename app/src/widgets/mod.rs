pub mod text_input;

use std::time::Duration;

use gpui::{
    canvas, div, prelude::*, px, AnimationExt as _, AnyElement, App, Bounds, ClickEvent, Context,
    Div, ElementId, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Render, Rgba,
    SharedString, Stateful, Window,
};

use crate::theme;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Rounded button. `primary` = gold fill (like the original's GO!), otherwise a quiet surface.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    let (bg, hover, fg) = if primary {
        (theme::ACCENT, theme::ACCENT_HOVER, theme::TEXT_ON_ACCENT)
    } else {
        (theme::SURFACE_DARK, theme::SURFACE_HOVER, theme::TEXT)
    };
    div()
        .id(id)
        .px(px(14.))
        .h(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .rounded(theme::RADIUS_CONTROL)
        .bg(bg)
        .border_1()
        .border_color(if primary {
            theme::ACCENT
        } else {
            theme::BORDER
        })
        .text_color(fg)
        .text_size(px(13.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.85))
        .child(label.into())
}

/// Square icon button with a tooltip, used in toolbars and the title bar.
pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    tip: &'static str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let on_click: OnClick = Box::new(on_click);
    div()
        .id(id)
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_CONTROL)
        .text_size(px(16.))
        .cursor_pointer()
        .when(active, |d| {
            d.bg(theme::ACCENT).text_color(theme::TEXT_ON_ACCENT)
        })
        .when(!active, |d| {
            d.text_color(theme::TEXT)
                .hover(|s| s.bg(theme::SURFACE_HOVER))
        })
        .tooltip(move |_, cx| Tooltip::view(tip, cx))
        .on_click(move |e, w, cx| on_click(e, w, cx))
        .child(glyph)
}

/// `[-] value [+]` stepper; the original used these for Push-flow coordinates.
pub fn stepper(
    id: &'static str,
    label: &'static str,
    value: String,
    on_step: impl Fn(&i32, &mut Window, &mut App) + 'static,
) -> Div {
    let on_step = std::rc::Rc::new(on_step);
    let dec = on_step.clone();
    let step_btn = |id: (&'static str, usize), glyph: &'static str| {
        div()
            .id(id)
            .size(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .bg(theme::SURFACE)
            .cursor_pointer()
            .hover(|s| s.bg(theme::SURFACE_HOVER))
            .child(glyph)
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(12.))
        .child(div().w(px(14.)).text_color(theme::TEXT_DIM).child(label))
        .child(step_btn((id, 0), "−").on_click(move |e, w, cx| {
            let step = if e.modifiers().shift { -10 } else { -1 };
            dec(&step, w, cx)
        }))
        .child(
            div()
                .min_w(px(52.))
                .h(px(22.))
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(theme::BG)
                .text_color(theme::ACCENT)
                .child(value),
        )
        .child(step_btn((id, 1), "+").on_click(move |e, w, cx| {
            let step = if e.modifiers().shift { 10 } else { 1 };
            on_step(&step, w, cx)
        }))
}

/// Pill switch with an eased knob.
pub fn toggle(
    id: impl Into<ElementId>,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let id: ElementId = id.into();
    let knob = div()
        .absolute()
        .top(px(3.))
        .size(px(16.))
        .rounded_full()
        .bg(theme::TEXT)
        .shadow_sm()
        .with_animation(("knob", on as usize), theme::enter(180), move |d, t| {
            let (from, to) = if on { (3., 21.) } else { (21., 3.) };
            d.left(px(from + (to - from) * t))
        });
    div()
        .id(id)
        .relative()
        .w(px(40.))
        .h(px(22.))
        .rounded_full()
        .bg(if on {
            theme::ACCENT
        } else {
            theme::SURFACE_DARK
        })
        .cursor_pointer()
        .on_click(on_click)
        .child(knob)
        .into_any_element()
}

pub fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .pt_1()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::TEXT_DIM)
        .child(text.into())
}

pub fn rgb_hex(v: u32) -> Rgba {
    gpui::rgb(v)
}

/// Simple text tooltip view.
pub struct Tooltip(SharedString);

impl Tooltip {
    pub fn view(text: impl Into<SharedString>, cx: &mut App) -> gpui::AnyView {
        cx.new(|_| Tooltip(text.into())).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(8.))
            .bg(theme::RAISED)
            .border_1()
            .border_color(theme::BORDER_STRONG)
            .text_size(px(12.))
            .text_color(theme::TEXT)
            .shadow_md()
            .child(self.0.clone())
    }
}

/// Horizontal value slider, 0..=max. Click or drag anywhere on the track; mouse wheel nudges.
pub struct Slider {
    pub value: f32,
    pub max: f32,
    bounds: Option<Bounds<Pixels>>,
    dragging: bool,
}

impl Slider {
    pub fn new(value: f32, max: f32) -> Self {
        Self {
            value,
            max,
            bounds: None,
            dragging: false,
        }
    }

    fn set_from_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if let Some(b) = self.bounds {
            let t = ((x - b.left()) / b.size.width).clamp(0.0, 1.0);
            let v = (t * self.max).round();
            if v != self.value {
                self.value = v;
                cx.notify();
            }
        }
    }
}

impl Render for Slider {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frac = if self.max > 0.0 {
            self.value / self.max
        } else {
            0.0
        };
        let this = cx.entity();
        div()
            .id("slider")
            .relative()
            .h(px(22.))
            .w_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    s.dragging = true;
                    s.set_from_x(e.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.dragging && e.dragging() {
                    s.set_from_x(e.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .on_scroll_wheel(cx.listener(|s, e: &gpui::ScrollWheelEvent, w, cx| {
                let dy = e.delta.pixel_delta(w.line_height()).y;
                let step = if dy > px(0.) {
                    1.0
                } else if dy < px(0.) {
                    -1.0
                } else {
                    0.0
                };
                s.value = (s.value + step * (s.max / 100.0).max(1.0)).clamp(0.0, s.max);
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, _, cx| this.update(cx, |s, _| s.bounds = Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(6.))
                    .rounded_full()
                    .bg(theme::SURFACE_DARK)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(theme::ACCENT)
                            .w(gpui::relative(frac)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(-5.))
                            .left(gpui::relative(frac))
                            .ml(px(-8.))
                            .size(px(16.))
                            .rounded_full()
                            .bg(theme::TEXT)
                            .border_2()
                            .border_color(theme::ACCENT)
                            .shadow_md(),
                    ),
            )
    }
}

pub struct Toast {
    id: u64,
    text: SharedString,
}

/// Transient notifications at the bottom of the window.
#[derive(Default)]
pub struct Toasts {
    items: Vec<Toast>,
    next: u64,
}

impl Toasts {
    pub fn push(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let id = self.next;
        self.next += 1;
        self.items.push(Toast {
            id,
            text: text.into(),
        });
        if self.items.len() > 3 {
            self.items.remove(0);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2600))
                .await;
            this.update(cx, |t, cx| {
                t.items.retain(|i| i.id != id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for Toasts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .bottom(px(24.))
            .left_0()
            .right_0()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .children(self.items.iter().map(|t| {
                div()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(theme::RAISED)
                    .border_1()
                    .border_color(theme::BORDER_STRONG)
                    .shadow_lg()
                    .text_size(px(13.))
                    .text_color(theme::TEXT)
                    .child(t.text.clone())
                    .with_animation(("toast", t.id as usize), theme::enter(260), |d, t| {
                        d.opacity(t).mt(px((1. - t) * 14.))
                    })
            }))
    }
}
