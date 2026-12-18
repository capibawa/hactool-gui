pub const BG: u32 = 0x16171d;
pub const PANEL: u32 = 0x1c1e26;
pub const FIELD: u32 = 0x23262f;
pub const HOVER: u32 = 0x2b2f3a;
pub const BORDER: u32 = 0x30343f;
// At least 3:1 on PANEL, as a control.
pub const THUMB: u32 = 0x646b7d;
pub const TEXT: u32 = 0xd4d7e0;
pub const SUBTLE: u32 = 0x9ca3b4;
// At least 4.5:1 on BG, PANEL and FIELD, where placeholders sit.
pub const MUTED: u32 = 0x878e9f;
pub const ACCENT: u32 = 0x7aa2f7;
pub const ACCENT_HOVER: u32 = 0x9bb8fa;
pub const ACCENT_TINT: u32 = 0x232b40;
/// Text selection, as RGBA.
pub const SELECTION: u32 = 0x7aa2f750;
pub const FOCUS: u32 = 0xe0e6ff;
pub const DROP_TARGET: u32 = 0x1f2535;
pub const OK: u32 = 0x9ece6a;
pub const WARN: u32 = 0xe0af68;
pub const ERR: u32 = 0xf7768e;

#[cfg(windows)]
pub const MONO_FONT: &str = "Consolas";
#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "Menlo";
#[cfg(not(any(windows, target_os = "macos")))]
pub const MONO_FONT: &str = "DejaVu Sans Mono";
