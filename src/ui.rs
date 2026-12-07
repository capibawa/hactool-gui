use gpui::{Div, ElementId, Stateful, div, prelude::*, px, rgb};

use crate::theme;

#[derive(Clone, Copy, PartialEq)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Ghost,
}

pub fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    style: ButtonStyle,
    enabled: bool,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .child(label);
    let (base, hover) = match style {
        ButtonStyle::Primary => (
            base.h(px(30.))
                .px(px(14.))
                .bg(rgb(theme::ACCENT))
                .text_color(rgb(theme::BG)),
            theme::ACCENT_HOVER,
        ),
        ButtonStyle::Secondary => (
            base.h(px(30.))
                .px(px(14.))
                .bg(rgb(theme::FIELD))
                .text_color(rgb(theme::TEXT))
                .border_1()
                .border_color(rgb(theme::BORDER)),
            theme::HOVER,
        ),
        ButtonStyle::Ghost => (
            base.h(px(22.))
                .px(px(8.))
                .bg(rgb(theme::PANEL))
                .text_color(rgb(theme::SUBTLE))
                .text_size(px(12.)),
            theme::HOVER,
        ),
    };
    base.map(|d| {
        if enabled {
            d.cursor_pointer().hover(move |s| s.bg(rgb(hover)))
        } else {
            d.opacity(0.4)
        }
    })
}

pub fn chip(id: impl Into<ElementId>, label: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py(px(2.))
        .rounded(px(4.))
        .border_1()
        .text_size(px(12.))
        .border_color(rgb(if on { theme::ACCENT } else { theme::BORDER }))
        .bg(rgb(if on { theme::ACCENT_TINT } else { theme::PANEL }))
        .text_color(rgb(if on { theme::ACCENT } else { theme::SUBTLE }))
        .hover(|s| s.text_color(rgb(theme::TEXT)))
        .cursor_pointer()
        .child(label)
}

pub fn label(text: &'static str) -> Div {
    div()
        .w(px(72.))
        .flex_none()
        .text_color(rgb(theme::SUBTLE))
        .child(text)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}
