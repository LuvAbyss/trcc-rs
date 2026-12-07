pub mod dashboard;
pub mod lcd;
pub mod led;

use gpui::{div, prelude::*, px, Context, IntoElement, Render, SharedString, Window};

use crate::theme;

/// Placeholder page for features whose backend is still being ported (LED devices, About).
pub struct InfoPage {
    pub title: SharedString,
    pub lines: Vec<SharedString>,
    /// Start-with-Windows switch (About page only): its state and the last error.
    pub autostart: Option<(bool, Option<SharedString>)>,
}

impl Render for InfoPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_8()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_size(px(22.)).child(self.title.clone()))
            .children(self.lines.iter().map(|l| {
                div()
                    .text_size(px(14.))
                    .text_color(theme::TEXT_DIM)
                    .child(l.clone())
            }))
            .children(self.autostart.clone().map(|(on, err)| {
                div()
                    .pt_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(crate::widgets::toggle(
                                "autostart",
                                on,
                                cx.listener(move |p, _, _, cx| {
                                    let err = crate::autostart::set(!on).err();
                                    if let Some(e) = &err {
                                        log::warn!("autostart: {e}");
                                    }
                                    p.autostart = Some((crate::autostart::enabled(), err.map(Into::into)));
                                    cx.notify();
                                }),
                            ))
                            .child(div().text_size(px(14.)).child("Start with Windows (in the tray)")),
                    )
                    .children(err.map(|e| div().text_size(px(12.)).text_color(theme::TEXT_DIM).child(e)))
            }))
    }
}
