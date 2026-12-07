//! Sensors page: one card per category (FormSystemInfo/UCSystemInfo) with a large hero reading,
//! its 30 s history, three more slots, and a picker that searches every reading.

use gpui::{
    anchored, deferred, div, point, prelude::*, px, relative, AnimationExt as _, Context, Entity,
    Focusable, IntoElement, MouseButton, Render, SharedString, Window,
};

use crate::model::{Category, Sensor, SensorHub};
use crate::theme;
use crate::widgets::{text_input::TextInput, Toasts};

const MAX_CARDS: usize = 12;

struct Card {
    category: Category,
    rows: [Option<usize>; 4],
    user: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Row { card: usize, row: usize },
    NewCard,
}

pub struct DashboardPage {
    hub: Entity<SensorHub>,
    toasts: Entity<Toasts>,
    cards: Vec<Card>,
    picker: Option<Picker>,
    picker_pos: gpui::Point<gpui::Pixels>,
    search: Entity<TextInput>,
}

impl DashboardPage {
    pub fn new(hub: Entity<SensorHub>, toasts: Entity<Toasts>, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| TextInput::new("Search sensors…", "", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let h = hub.read(cx);
        let cards = Category::ALL
            .iter()
            .filter(|&&c| c != Category::Board)
            .map(|&c| {
                let mut rows = [None; 4];
                for (slot, s) in rows.iter_mut().zip(h.by_category(c)) {
                    *slot = Some(s.id);
                }
                Card {
                    category: c,
                    rows,
                    user: false,
                }
            })
            .collect();
        Self {
            hub,
            toasts,
            cards,
            picker: None,
            picker_pos: point(px(0.), px(0.)),
            search,
        }
    }

    fn open_picker(
        &mut self,
        p: Picker,
        pos: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = Some(p);
        self.picker_pos = pos;
        self.search.update(cx, |s, cx| s.set_text("", cx));
        let fh = self.search.read(cx).focus_handle(cx);
        window.focus(&fh);
        cx.notify();
    }

    fn pick(&mut self, sensor: Option<usize>, category: Option<Category>, cx: &mut Context<Self>) {
        match self.picker.take() {
            Some(Picker::Row { card, row }) => {
                if let Some(c) = self.cards.get_mut(card) {
                    c.rows[row] = sensor;
                }
            }
            Some(Picker::NewCard) => {
                if let Some(category) = category {
                    let hub = self.hub.read(cx);
                    let mut rows = [None; 4];
                    for (slot, s) in rows.iter_mut().zip(hub.by_category(category)) {
                        *slot = Some(s.id);
                    }
                    self.cards.push(Card {
                        category,
                        rows,
                        user: true,
                    });
                    self.toasts.update(cx, |t, cx| {
                        t.push(format!("Added {} card", category.label()), cx)
                    });
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// "⋮" button that opens the sensor picker for one slot; visible on row hover.
    fn slot_menu(&self, ci: usize, ri: usize, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(("row-menu", ci * 4 + ri))
            .w(px(20.))
            .h(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .invisible()
            .group_hover("row", |s| s.visible())
            .text_color(theme::TEXT_DIM)
            .cursor_pointer()
            .hover(|s| s.bg(theme::SURFACE_HOVER).text_color(theme::TEXT))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    this.open_picker(Picker::Row { card: ci, row: ri }, e.position, w, cx);
                }),
            )
            .child("⋮")
    }

    /// Slots 2-4: label, value and a thin level bar.
    fn render_row(&self, ci: usize, ri: usize, card: &Card, sensor: Option<&Sensor>, cx: &mut Context<Self>) -> impl IntoElement {
        let color = card.category.color();
        let label: SharedString = sensor.map(|s| s.label.clone()).unwrap_or_else(|| "Empty slot".into());
        let value = sensor.map(|s| s.display()).unwrap_or_default();
        let level = sensor.filter(|s| s.unit == "%" || s.unit == "°C" || s.unit == "RPM").map(|s| s.level());
        div()
            .id(("row", ci * 4 + ri))
            .group("row")
            .flex()
            .flex_col()
            .gap(px(5.))
            .py(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_color(theme::TEXT_DIM).child(label))
                    .child(div().font_weight(gpui::FontWeight::MEDIUM).child(value))
                    .child(self.slot_menu(ci, ri, cx)),
            )
            .child(
                div()
                    .h(px(3.))
                    .rounded_full()
                    .bg(theme::SURFACE_DARK)
                    .when_some(level, |d, lv| d.child(div().h_full().rounded_full().bg(color).w(relative(lv)))),
            )
    }

    fn render_card(&self, ci: usize, card: &Card, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let color = card.category.color();
        let hero = card.rows[0].and_then(|id| hub.get(id)).cloned();
        let spark: Vec<f64> = hero.as_ref().map(|s| s.history.clone()).unwrap_or_default();
        let max = spark.iter().cloned().fold(1.0_f64, f64::max);
        let rows: Vec<_> = (1..4).map(|ri| (ri, card.rows[ri].and_then(|id| hub.get(id)).cloned())).collect();
        let (value, unit, label): (String, &str, SharedString) = hero.as_ref().map_or(("–".into(), "", "Empty slot".into()), |s| {
            (format!("{}", s.value.round() as i64), s.unit, s.label.clone())
        });
        div()
            .id(("card", ci))
            .group("card")
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .rounded(theme::RADIUS_CARD)
            .bg(theme::SURFACE)
            .border_1()
            .border_color(theme::BORDER)
            .hover(|s| s.border_color(gpui::Rgba { a: 0.45, ..color }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(gpui::Rgba { a: 0.15, ..color })
                            .text_color(color)
                            .text_size(px(13.))
                            .child(card.category.glyph()),
                    )
                    .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::SEMIBOLD).child(card.category.label()))
                    .child(div().flex_1())
                    .when(card.user, |d| {
                        d.child(
                            div()
                                .id(("card-remove", ci))
                                .invisible()
                                .group_hover("card", |s| s.visible())
                                .px_1()
                                .text_color(theme::TEXT_DIM)
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme::DANGER))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cards.remove(ci);
                                    cx.notify();
                                }))
                                .child("✕"),
                        )
                    }),
            )
            .child(
                // hero: first slot, large, with 30 s of history
                div()
                    .id(("hero", ci))
                    .group("row")
                    .flex()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(12.))
                                    .text_color(theme::TEXT_DIM)
                                    .child(label)
                                    .child(self.slot_menu(ci, 0, cx)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap_1()
                                    .child(div().text_size(px(34.)).font_weight(gpui::FontWeight::SEMIBOLD).child(value))
                                    .child(div().text_size(px(14.)).text_color(theme::TEXT_DIM).child(unit)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(44.))
                            .flex()
                            .items_end()
                            .gap(px(2.))
                            .children(spark.iter().enumerate().map(|(k, v)| {
                                let fresh = k + 1 == spark.len();
                                div()
                                    .flex_1()
                                    .rounded(px(2.))
                                    .bg(gpui::Rgba { a: if fresh { 0.95 } else { 0.35 }, ..color })
                                    .h(relative(((v / max) as f32).max(0.05)))
                            })),
                    ),
            )
            .child(div().h(px(1.)).bg(theme::BORDER))
            .children(rows.into_iter().map(|(ri, s)| self.render_row(ci, ri, card, s.as_ref(), cx)))
            .with_animation(("card-in", ci), theme::enter(320 + ci as u64 * 40), |d, t| d.opacity(t).mt(px((1. - t) * 10.)))
    }

    fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(picker) = self.picker else {
            return div().into_any_element();
        };
        let query = self.search.read(cx).text().to_lowercase();
        let hub = self.hub.read(cx);
        let groups: Vec<_> = Category::ALL
            .iter()
            .map(|&c| {
                let items: Vec<_> = hub
                    .by_category(c)
                    .filter(|s| {
                        query.is_empty()
                            || s.label.to_lowercase().contains(&query)
                            || c.label().to_lowercase().contains(&query)
                    })
                    .map(|s| (s.id, s.label.clone(), s.display()))
                    .collect();
                (c, items)
            })
            .collect();
        let body = match picker {
            Picker::NewCard => div()
                .flex()
                .flex_col()
                .gap_1()
                .children(Category::ALL.iter().map(|&c| {
                    div()
                        .id(SharedString::from(format!("new-{}", c.label())))
                        .px_2()
                        .py_1()
                        .rounded(px(5.))
                        .text_color(c.color())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::SURFACE_HOVER))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(None, Some(c), cx)))
                        .child(format!("{}  {}", c.glyph(), c.label()))
                })),
            Picker::Row { .. } => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .h(px(28.))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(px(5.))
                        .bg(theme::BG)
                        .child(self.search.clone()),
                )
                .child(
                    div()
                        .id("picker-list")
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children({
                            let mut out = Vec::new();
                            for (c, items) in groups {
                                if items.is_empty() {
                                    continue;
                                }
                                out.push(
                                    div()
                                        .pt_1()
                                        .text_size(px(12.))
                                        .text_color(c.color())
                                        .child(c.label())
                                        .into_any_element(),
                                );
                                for (id, label, val) in items {
                                    out.push(
                                        div()
                                            .id(("pick", id))
                                            .flex()
                                            .justify_between()
                                            .gap_4()
                                            .px_2()
                                            .py(px(3.))
                                            .rounded(px(5.))
                                            .text_size(px(13.))
                                            .text_color(c.color())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::SURFACE_HOVER))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pick(Some(id), None, cx)
                                            }))
                                            .child(label)
                                            .child(val)
                                            .into_any_element(),
                                    );
                                }
                            }
                            out
                        })
                        .child(
                            div()
                                .id("pick-none")
                                .mt_1()
                                .px_2()
                                .py(px(3.))
                                .rounded(px(5.))
                                .text_size(px(13.))
                                .text_color(theme::TEXT_DIM)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::SURFACE_HOVER))
                                .on_click(cx.listener(|this, _, _, cx| this.pick(None, None, cx)))
                                .child("Clear slot"),
                        ),
                ),
        };
        deferred(
            anchored()
                .position(self.picker_pos)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .id("picker")
                        .occlude()
                        .w(px(260.))
                        .p_2()
                        .rounded(theme::RADIUS_CARD)
                        .bg(theme::RAISED)
                        .border_1()
                        .border_color(theme::BORDER)
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.picker = None;
                            cx.notify();
                        }))
                        .child(body)
                        .with_animation("picker-in", theme::enter(160), |d, t| d.opacity(t)),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

impl Render for DashboardPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cards: Vec<_> = self.cards.iter().enumerate().map(|(i, c)| self.render_card(i, c, cx).into_any_element()).collect();
        let can_add = self.cards.len() < MAX_CARDS;
        div()
            .id("dashboard")
            .size_full()
            .px_8()
            .py_6()
            .overflow_y_scroll()
            .child(
                div()
                    .pb_4()
                    .flex()
                    .items_baseline()
                    .gap_3()
                    .child(div().text_size(px(20.)).font_weight(gpui::FontWeight::SEMIBOLD).child("Sensors"))
                    .child(div().text_size(px(13.)).text_color(theme::TEXT_DIM).child("Hover a reading and use ⋮ to swap it")),
            )
            .child(
                div().grid().grid_cols(3).gap_4().children(cards).when(can_add, |d| {
                    d.child(
                        div()
                            .id("add-card")
                            .min_h(px(220.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .rounded(theme::RADIUS_CARD)
                            .border_2()
                            .border_dashed()
                            .border_color(theme::BORDER_STRONG)
                            .text_color(theme::TEXT_DIM)
                            .cursor_pointer()
                            .hover(|s| s.border_color(theme::ACCENT).text_color(theme::TEXT))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &gpui::MouseDownEvent, w, cx| this.open_picker(Picker::NewCard, e.position, w, cx)),
                            )
                            .child(div().text_size(px(28.)).child("+"))
                            .child(div().text_size(px(13.)).child("Add card")),
                    )
                }),
            )
            .child(self.render_picker(cx))
    }
}
