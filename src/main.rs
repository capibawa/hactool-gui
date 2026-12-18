#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// `KeyBinding::new` no longer resolves `secondary-`; pick the platform modifier here.
macro_rules! secondary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

mod app;
mod archive;
mod config;
mod crypto;
mod filetype;
mod info;
mod input;
mod output;
mod runner;
mod theme;
mod ticket;
mod ui;
mod validation;

use std::ffi::{CString, c_char, c_int};

use gpui_platform::application;

use gpui::{
    App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};

unsafe extern "C" {
    fn hactool_main(argc: c_int, argv: *mut *mut c_char) -> c_int;
    fn hactool_unbuffer_stdout();
}

fn run_hactool(args: impl Iterator<Item = String>) -> ! {
    let args: Vec<CString> = std::iter::once("hactool".to_string())
        .chain(args)
        .map(|a| CString::new(a).expect("argument contains NUL"))
        .collect();
    let mut argv: Vec<*mut c_char> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    // So the log streams live and keeps errors in order with the output around them.
    unsafe { hactool_unbuffer_stdout() };
    let code = unsafe { hactool_main(args.len() as _, argv.as_mut_ptr()) };
    // Via C exit, so hactool's stdio is flushed.
    std::process::exit(code)
}

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|a| a == runner::HACTOOL_FLAG) {
        run_hactool(std::env::args().skip(2));
    }
    // A file to open, e.g. from "Open with".
    let initial = args.next().map(std::path::PathBuf::from);

    application().run(|cx: &mut App| {
        input::bind_keys(cx);
        app::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(880.), px(660.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(560.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("hactool".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| app::HactoolGui::new(window, initial, cx));
                window.focus(&view.focus_handle(cx), cx);
                view
            },
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
