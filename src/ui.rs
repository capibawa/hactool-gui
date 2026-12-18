use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    Along, AnyView, App, Axis, Context, Div, ElementId, Pixels, ScrollHandle, SharedString,
    Stateful, Window, div, point, prelude::*, px, rgb, transparent_black,
};

use crate::theme;

pub const CONTROL_H: f32 = 28.;
const SMALL_H: f32 = 24.;
const BUTTON_MIN_W: f32 = 84.;
pub const RADIUS: f32 = 5.;
/// Corner radius of cards and panels.
pub const PANEL_RADIUS: f32 = 8.;
/// Secondary text: hints, captions, column headers and the log.
pub const SMALL_TEXT: f32 = 12.;
const LABEL_W: f32 = 72.;
/// Aligns content under a field's input, past its label and the row's gap.
pub const FIELD_INDENT: f32 = LABEL_W + 8.;

#[derive(Clone, Copy, PartialEq)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Ghost,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    style: ButtonStyle,
    enabled: bool,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(transparent_black())
        .whitespace_nowrap()
        .child(label.into());
    let (base, hover) = match style {
        ButtonStyle::Primary => (
            base.h(px(CONTROL_H))
                .min_w(px(BUTTON_MIN_W))
                .px(px(14.))
                .bg(rgb(theme::colors().accent))
                .text_color(rgb(theme::colors().bg)),
            theme::colors().accent_hover,
        ),
        ButtonStyle::Secondary => (
            base.h(px(CONTROL_H))
                .min_w(px(BUTTON_MIN_W))
                .px(px(14.))
                .bg(rgb(theme::colors().field))
                .text_color(rgb(theme::colors().text))
                .border_color(rgb(theme::colors().border)),
            theme::colors().hover,
        ),
        ButtonStyle::Ghost => (
            base.h(px(SMALL_H))
                .px(px(8.))
                .text_color(rgb(theme::colors().subtle))
                .text_size(px(SMALL_TEXT)),
            theme::colors().hover,
        ),
    };
    base.map(|d| {
        if enabled {
            focusable(d.cursor_pointer().hover(move |s| s.bg(rgb(hover))))
        } else {
            d.opacity(0.4)
        }
    })
}

static KEYBOARD_FOCUS: AtomicBool = AtomicBool::new(false);

/// Focus rings show only during keyboard navigation. Returns whether the mode changed.
pub fn set_keyboard_focus(on: bool) -> bool {
    KEYBOARD_FOCUS.swap(on, Ordering::Relaxed) != on
}

/// Makes `el` a tab stop; Enter and Space click it.
pub fn focusable(el: Stateful<Div>) -> Stateful<Div> {
    let el = el.tab_index(0);
    if KEYBOARD_FOCUS.load(Ordering::Relaxed) {
        el.focus(|s| s.border_1().border_color(rgb(theme::colors().focus)))
    } else {
        el
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(560.))
            .px_2()
            .py_1()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(rgb(theme::colors().border))
            .bg(rgb(theme::colors().field))
            .text_color(rgb(theme::colors().text))
            .text_size(px(SMALL_TEXT))
            .child(self.0.clone())
    }
}

/// For `.tooltip()`.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

pub fn tab(id: impl Into<ElementId>, label: &'static str, on: bool) -> Stateful<Div> {
    focusable(
        div()
            .id(id)
            .h(px(SMALL_H))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(transparent_black())
            .text_size(px(SMALL_TEXT))
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.border_color(rgb(theme::colors().accent))
                        .bg(rgb(theme::colors().accent_tint))
                        .text_color(rgb(theme::colors().accent))
                } else {
                    d.text_color(rgb(theme::colors().subtle)).hover(|s| {
                        s.text_color(rgb(theme::colors().text))
                            .bg(rgb(theme::colors().hover))
                    })
                }
            })
            .child(label),
    )
}

pub fn chip(id: impl Into<ElementId>, label: &'static str, on: bool) -> Stateful<Div> {
    focusable(div().id(id))
        .px_2()
        .py(px(2.))
        .rounded(px(RADIUS))
        .border_1()
        .text_size(px(SMALL_TEXT))
        .border_color(rgb(if on {
            theme::colors().accent
        } else {
            theme::colors().border
        }))
        .bg(rgb(if on {
            theme::colors().accent_tint
        } else {
            theme::colors().panel
        }))
        .text_color(rgb(if on {
            theme::colors().accent
        } else {
            theme::colors().subtle
        }))
        // A selected chip keeps its accent, as a selected tab does.
        .when(!on, |c| {
            c.hover(|s| s.text_color(rgb(theme::colors().text)))
        })
        .cursor_pointer()
        .child(label)
}

pub fn label(text: &'static str) -> Div {
    div()
        .w(px(LABEL_W))
        .flex_none()
        .text_color(rgb(theme::colors().subtle))
        .child(text)
}

const MIN_THUMB_LEN: f32 = 24.;

fn clamp(value: Pixels, min: Pixels, max: Pixels) -> Pixels {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// The scrollbar thumb's start and length along `axis` within the viewport, if the content
/// overflows that way.
pub fn scroll_thumb(handle: &ScrollHandle, axis: Axis) -> Option<(Pixels, Pixels)> {
    let viewport = handle.bounds().size.along(axis);
    let max = handle.max_offset().along(axis);
    if max <= px(0.) || viewport <= px(MIN_THUMB_LEN) {
        return None;
    }
    let len = viewport * (viewport / (viewport + max));
    let len = if len < px(MIN_THUMB_LEN) {
        px(MIN_THUMB_LEN)
    } else {
        len
    };
    let start = (viewport - len) * (-handle.offset().along(axis) / max);
    Some((start, len))
}

/// Scrolls so the thumb starts at `start`, relative to the viewport.
pub fn drag_thumb(handle: &ScrollHandle, axis: Axis, start: Pixels) {
    let Some((_, len)) = scroll_thumb(handle, axis) else {
        return;
    };
    let range = handle.bounds().size.along(axis) - len;
    let start = clamp(start, px(0.), range);
    let offset = -handle.max_offset().along(axis) * (start / range);
    handle.set_offset(handle.offset().apply_along(axis, |_| offset));
}

/// Scrolls down by `pages` viewports, or up when negative.
pub fn scroll_pages(handle: &ScrollHandle, pages: f32) {
    let offset = handle.offset();
    let y = offset.y - handle.bounds().size.height * pages;
    handle.set_offset(point(offset.x, clamp(y, -handle.max_offset().y, px(0.))));
}

/// Scrolls to the top, or to the bottom when `end`.
pub fn scroll_to_edge(handle: &ScrollHandle, end: bool) {
    let y = if end { -handle.max_offset().y } else { px(0.) };
    handle.set_offset(point(handle.offset().x, y));
}

/// Shortens `text` to `max` characters, keeping both ends.
pub fn ellipsize(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max || max < 3 {
        return text.into();
    }
    let head = (max - 1) / 2;
    let tail = max - 1 - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

/// `n` of `noun`, as "1 file" or "30,000 files".
pub fn count(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{} {noun}s", thousands(n))
    }
}

/// `n` with comma thousands separators, as "30,000".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "4.2s" under a minute, then "12m 05s", then "1h 02m".
pub fn duration(d: Duration) -> String {
    let tenths = (d.as_millis() + 50) / 100;
    if tenths < 600 {
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    let secs = (d.as_millis() + 500) / 1000;
    if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, secs / 60 % 60)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsizes_the_middle() {
        assert_eq!(ellipsize("game_out_2", 20), "game_out_2");
        assert_eq!(ellipsize("abcdefghij", 7), "abc…hij");
    }

    #[test]
    fn counts_in_the_singular_and_plural() {
        assert_eq!(count(1, "line"), "1 line");
        assert_eq!(count(0, "file"), "0 files");
        assert_eq!(count(12, "file"), "12 files");
        assert_eq!(count(30_000, "file"), "30,000 files");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn formats_durations_by_magnitude() {
        assert_eq!(duration(Duration::from_millis(4_240)), "4.2s");
        assert_eq!(duration(Duration::from_millis(59_960)), "1m 00s");
        assert_eq!(duration(Duration::from_secs(754)), "12m 34s");
        assert_eq!(duration(Duration::from_secs(3_725)), "1h 02m");
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
    }
}
