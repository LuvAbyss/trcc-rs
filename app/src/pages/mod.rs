pub mod dashboard;
pub mod lcd;
pub mod led;

use gpui::{div, prelude::*, px, Context, IntoElement, Render, SharedString, Window};

use crate::theme;

/// Placeholder page for features whose backend is still being ported (LED devices, About).
pub struct InfoPage {
    pub title: SharedString,
    pub lines: Vec<SharedString>,
}

impl Render for InfoPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
    }
}
