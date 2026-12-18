use std::sync::atomic::{AtomicBool, Ordering};

use gpui::WindowAppearance;

pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub field: u32,
    pub hover: u32,
    pub border: u32,
    /// Scrollbar thumbs: at least 3:1 on `panel`, as a control.
    pub thumb: u32,
    pub text: u32,
    pub subtle: u32,
    /// At least 4.5:1 on `bg`, `panel` and `field`, where placeholders sit.
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_tint: u32,
    /// Text selection, as RGBA.
    pub selection: u32,
    pub focus: u32,
    pub drop_target: u32,
    pub ok: u32,
    pub warn: u32,
    pub err: u32,
}

const DARK: Palette = Palette {
    bg: 0x16171d,
    panel: 0x1c1e26,
    field: 0x23262f,
    hover: 0x2b2f3a,
    border: 0x30343f,
    thumb: 0x646b7d,
    text: 0xd4d7e0,
    subtle: 0x9ca3b4,
    muted: 0x878e9f,
    accent: 0x7aa2f7,
    accent_hover: 0x9bb8fa,
    accent_tint: 0x232b40,
    selection: 0x7aa2f750,
    focus: 0xe0e6ff,
    drop_target: 0x1f2535,
    ok: 0x9ece6a,
    warn: 0xe0af68,
    err: 0xf7768e,
};

const LIGHT: Palette = Palette {
    bg: 0xf3f4f7,
    panel: 0xffffff,
    field: 0xeef0f4,
    hover: 0xe2e5eb,
    border: 0xd3d7df,
    thumb: 0x8a91a0,
    text: 0x1d2130,
    subtle: 0x4a5161,
    muted: 0x616878,
    accent: 0x3456c4,
    accent_hover: 0x2a48a8,
    accent_tint: 0xe3eafb,
    selection: 0x3456c440,
    focus: 0x2c3242,
    drop_target: 0xe3eafb,
    ok: 0x2a7a30,
    warn: 0x8a5a00,
    err: 0xc0283c,
};

static LIGHT_MODE: AtomicBool = AtomicBool::new(false);

/// Picks the palette for the window's appearance. Returns whether it changed.
pub fn follow(appearance: WindowAppearance) -> bool {
    let light = matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    LIGHT_MODE.swap(light, Ordering::Relaxed) != light
}

pub fn colors() -> &'static Palette {
    if LIGHT_MODE.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

#[cfg(windows)]
pub const MONO_FONT: &str = "Consolas";
#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "Menlo";
#[cfg(not(any(windows, target_os = "macos")))]
pub const MONO_FONT: &str = "DejaVu Sans Mono";

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG's contrast ratio between two RGB colors.
    fn contrast(a: u32, b: u32) -> f64 {
        let luminance = |c: u32| {
            let channel = |shift: u32| {
                let v = f64::from((c >> shift) & 0xff) / 255.;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn both_palettes_keep_text_readable() {
        for p in [&DARK, &LIGHT] {
            for fg in [p.text, p.subtle, p.muted, p.accent, p.ok, p.warn, p.err] {
                for bg in [p.bg, p.panel, p.field] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:06x} on {bg:06x}");
                }
            }
            assert!(contrast(p.accent, p.accent_tint) >= 4.5);
            // The primary button's label.
            assert!(contrast(p.bg, p.accent) >= 4.5);
            assert!(contrast(p.thumb, p.panel) >= 3.);
        }
    }
}
