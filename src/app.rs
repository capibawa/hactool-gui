use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    App, ClickEvent, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    FontWeight, KeyBinding, ListHorizontalSizingBehavior, PathPromptOptions, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px, rgb,
    uniform_list,
};

use crate::config;
use crate::input::TextInput;
use crate::output::{self, Destination};
use crate::runner::{
    Flags, Job, LineKind, LogLine, Request, TYPES, build_args, display_command, guess_type,
};
use crate::theme;
use crate::ticket::{self, TitleKey};
use crate::ui::{ButtonStyle, button, chip, human_size, label};
use crate::validation::KeyInputs;

actions!(
    hactool_gui,
    [
        OpenFile, RunInfo, RunExtract, Stop, ClearLog, FocusNext, FocusPrev, PastePath
    ]
);

const MOD_KEY: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("HactoolGui");
    cx.bind_keys([
        KeyBinding::new("secondary-o", OpenFile, ctx),
        KeyBinding::new("secondary-i", RunInfo, ctx),
        KeyBinding::new("secondary-e", RunExtract, ctx),
        KeyBinding::new("secondary-enter", RunExtract, ctx),
        KeyBinding::new("escape", Stop, ctx),
        KeyBinding::new("secondary-l", ClearLog, ctx),
        KeyBinding::new("tab", FocusNext, ctx),
        KeyBinding::new("shift-tab", FocusPrev, ctx),
        KeyBinding::new("secondary-v", PastePath, ctx),
    ]);
}

struct SelectedFile {
    path: PathBuf,
    name: SharedString,
    dir: SharedString,
    ext: SharedString,
    size: SharedString,
}

impl SelectedFile {
    fn new(path: &Path) -> Self {
        let lossy = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().to_string());
        Self {
            path: path.to_path_buf(),
            name: lossy(path.file_name()).unwrap_or_default().into(),
            dir: lossy(path.parent().map(Path::as_os_str))
                .unwrap_or_default()
                .into(),
            ext: lossy(path.extension())
                .map_or("FILE".into(), |e| e.to_uppercase())
                .into(),
            size: std::fs::metadata(path)
                .map(|m| human_size(m.len()))
                .unwrap_or_default()
                .into(),
        }
    }
}

enum Outcome {
    Ok,
    /// hactool can print errors yet exit 0.
    Errors(usize),
    Failed(Option<i32>),
    Stopped,
}

struct ActiveJob {
    job: Job,
    start: Instant,
    out: Option<PathBuf>,
    stopping: bool,
}

enum Status {
    Idle,
    Running(ActiveJob),
    Finished {
        elapsed: Duration,
        outcome: Outcome,
        out: Option<PathBuf>,
    },
}

impl Status {
    fn failed() -> Self {
        Status::Finished {
            elapsed: Duration::ZERO,
            outcome: Outcome::Failed(None),
            out: None,
        }
    }
}

/// What the last ticket lookup found.
enum TicketNote {
    None,
    Found { key: String, file: SharedString },
    Personalized(SharedString),
    Ambiguous(usize),
    Unreadable(SharedString),
}

pub struct HactoolGui {
    focus_handle: FocusHandle,
    file: Option<SelectedFile>,
    keys: Entity<TextInput>,
    out: Entity<TextInput>,
    titlekey: Entity<TextInput>,
    ticket: TicketNote,
    /// Last auto-filled output dir.
    auto_out: Option<String>,
    occupied: Option<PathBuf>,
    intype: usize,
    flags: Flags,
    show_options: bool,
    summary: Vec<crate::info::InfoRow>,
    show_summary: bool,
    log: Vec<LogLine>,
    log_scroll: UniformListScrollHandle,
    status: Status,
    _subscriptions: Vec<Subscription>,
}

impl HactoolGui {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let keys = config::load_keys();
        let keys = cx.new(|cx| TextInput::new(cx, "path to prod.keys", keys));
        let out = cx.new(|cx| TextInput::new(cx, "where to extract to", ""));
        let titlekey = cx.new(|cx| TextInput::new(cx, "32 hex digits, for Rights ID titles", ""));
        let _subscriptions = [&keys, &out, &titlekey]
            .into_iter()
            .map(|e| cx.observe(e, |_, _, cx| cx.notify()))
            .collect();
        Self {
            focus_handle: cx.focus_handle(),
            file: None,
            keys,
            out,
            titlekey,
            ticket: TicketNote::None,
            auto_out: None,
            occupied: None,
            intype: 0,
            flags: Flags::default(),
            show_options: false,
            summary: Vec::new(),
            show_summary: false,
            log: Vec::new(),
            log_scroll: UniformListScrollHandle::new(),
            status: Status::Idle,
            _subscriptions,
        }
    }

    fn running(&self) -> bool {
        matches!(self.status, Status::Running(_))
    }

    fn set_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.occupied = None;
        let absolute = std::path::absolute(path);
        let path = absolute.as_deref().unwrap_or(path);
        self.file = Some(SelectedFile::new(path));
        self.intype = guess_type(path);

        let current_out = self.out.read(cx).text();
        if (current_out.is_empty() || Some(&current_out) == self.auto_out.as_ref())
            && let (Some(parent), Some(stem)) = (path.parent(), path.file_stem())
        {
            let out = parent
                .join(format!("{}_out", stem.to_string_lossy()))
                .display()
                .to_string();
            self.out.update(cx, |i, cx| i.set_text(out.clone(), cx));
            self.auto_out = Some(out);
        }
        self.scan_tickets(path, cx);
        cx.notify();
    }

    fn clear_file(&mut self, cx: &mut Context<Self>) {
        self.occupied = None;
        self.file = None;
        self.forget_ticket(cx);
        cx.notify();
    }

    /// Clears an auto-filled title key; a typed one is kept.
    fn forget_ticket(&mut self, cx: &mut Context<Self>) {
        if let TicketNote::Found { key, .. } = &self.ticket
            && *key == self.titlekey.read(cx).text()
        {
            self.titlekey.update(cx, |i, cx| i.set_text("", cx));
        }
        self.ticket = TicketNote::None;
    }

    /// Fills the title key from a ticket next to an NCA, unless the user typed one.
    fn scan_tickets(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.forget_ticket(cx);
        if TYPES[self.intype] != "nca" || !self.titlekey.read(cx).text().is_empty() {
            return;
        }
        let tickets = path.parent().map(ticket::find).unwrap_or_default();
        match tickets.as_slice() {
            [] => {}
            [one] => self.use_ticket(one, cx),
            many => self.ticket = TicketNote::Ambiguous(many.len()),
        }
    }

    fn use_ticket(&mut self, path: &Path, cx: &mut Context<Self>) {
        let file: SharedString = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
            .into();
        self.ticket = match ticket::read(path) {
            Ok(TitleKey::Common(key)) => {
                self.titlekey
                    .update(cx, |i, cx| i.set_text(key.clone(), cx));
                TicketNote::Found { key, file }
            }
            Ok(TitleKey::Personalized) => TicketNote::Personalized(file),
            Err(e) => TicketNote::Unreadable(format!("{file}: {e}").into()),
        };
        cx.notify();
    }

    fn ticket_hint(&self, inputs: &KeyInputs, cx: &App) -> Option<(u32, SharedString)> {
        let current = self.titlekey.read(cx).text();
        if inputs.invalid_title_key {
            return Some((theme::ERR, "Enter exactly 32 hexadecimal digits".into()));
        }
        match &self.ticket {
            TicketNote::Found { key, file } if *key == current => {
                Some((theme::SUBTLE, format!("From {file}").into()))
            }
            _ if !current.is_empty() => None,
            TicketNote::Personalized(file) => Some((
                theme::WARN,
                format!("{file} is personalized to one console, so its key can't be used").into(),
            )),
            TicketNote::Ambiguous(n) => Some((
                theme::WARN,
                format!("{n} tickets in this folder; browse to pick one").into(),
            )),
            TicketNote::Unreadable(msg) => Some((theme::ERR, msg.clone())),
            _ => None,
        }
    }

    fn pick_path(
        &self,
        directory: bool,
        on_pick: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| on_pick(this, path, cx));
            }
        })
        .detach();
    }

    fn browse_file(&mut self, cx: &mut Context<Self>) {
        self.pick_path(false, |this, path, cx| this.set_file(&path, cx), cx);
    }

    fn browse_into(&mut self, input: Entity<TextInput>, directory: bool, cx: &mut Context<Self>) {
        self.pick_path(
            directory,
            move |_, path, cx| input.update(cx, |i, cx| i.set_text(path.display().to_string(), cx)),
            cx,
        );
    }

    fn can_run(&self, extract: bool, inputs: &KeyInputs, cx: &App) -> bool {
        let Some(file) = &self.file else {
            return false;
        };
        let ty = match self.intype {
            0 => guess_type(&file.path),
            t => t,
        };
        !self.running()
            && inputs.allows(TYPES[ty], extract)
            && (!extract || !self.out.read(cx).text().is_empty())
    }

    fn run(&mut self, extract: bool, cx: &mut Context<Self>) {
        self.start(extract, Destination::Check, cx);
    }

    fn start(&mut self, extract: bool, destination: Destination, cx: &mut Context<Self>) {
        let keys = self.keys.read(cx).text();
        let titlekey = self.titlekey.read(cx).text();
        let inputs = KeyInputs::check(&keys, &titlekey);
        if !self.can_run(extract, &inputs, cx) {
            return;
        }
        let Some(file) = self.file.as_ref().map(|f| f.path.clone()) else {
            return;
        };
        let mut out = None;
        if extract {
            let requested = PathBuf::from(self.out.read(cx).text());
            if !matches!(destination, Destination::Check)
                && self.occupied.as_ref() != Some(&requested)
            {
                return;
            }
            match output::prepare(&requested, destination) {
                Ok(Some(path)) => out = Some(path),
                Ok(None) => {
                    self.occupied = Some(requested);
                    cx.notify();
                    return;
                }
                Err(e) => {
                    self.push(
                        LineKind::Err,
                        format!("Can't prepare {}: {e}", requested.display()),
                    );
                    self.status = Status::failed();
                    self.show_summary = false;
                    self.summary.clear();
                    cx.notify();
                    return;
                }
            }
        }
        self.occupied = None;
        config::save_keys(&keys);
        self.log.clear();
        self.summary.clear();
        self.show_summary = false;
        cx.notify();

        let key_path = (!keys.is_empty() && !inputs.missing_keyset)
            .then(|| std::path::absolute(&keys).unwrap_or_else(|_| PathBuf::from(&keys)));
        let args = build_args(&Request {
            file: &file,
            keys: &key_path
                .as_deref()
                .map(|p| p.to_string_lossy())
                .unwrap_or_default(),
            out: out.as_deref(),
            intype: self.intype,
            titlekey: if inputs.invalid_title_key {
                ""
            } else {
                &titlekey
            },
            flags: self.flags,
        });
        self.push(LineKind::Cmd, display_command(&args));

        let job = match Job::spawn(&args, out.as_deref()) {
            Ok(job) => job,
            Err(e) => {
                self.push(LineKind::Err, format!("Failed to start hactool: {e}"));
                self.status = Status::failed();
                return;
            }
        };
        self.status = Status::Running(ActiveJob {
            job,
            start: Instant::now(),
            out,
            stopping: false,
        });

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if !matches!(this.update(cx, |this, cx| this.poll(cx)), Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Returns whether the job is still running.
    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let Status::Running(active) = &mut self.status else {
            return false;
        };
        let finished = active.job.try_finish();
        let lines = active.job.take_lines();
        if !lines.is_empty() {
            self.log.extend(lines);
            self.log_scroll
                .scroll_to_item(self.log.len() - 1, ScrollStrategy::Bottom);
        }
        // Every tick, for the elapsed timer.
        cx.notify();

        let Some(result) = finished else { return true };
        let Status::Running(active) = std::mem::replace(&mut self.status, Status::Idle) else {
            unreachable!()
        };
        let errors = self.log.iter().filter(|l| l.kind == LineKind::Err).count();
        let outcome = match result {
            _ if active.stopping => Outcome::Stopped,
            Ok(s) if s.success() && errors == 0 => Outcome::Ok,
            Ok(s) if s.success() => Outcome::Errors(errors),
            Ok(s) => Outcome::Failed(s.code()),
            Err(_) => Outcome::Failed(None),
        };
        if active.out.is_none() && matches!(outcome, Outcome::Ok | Outcome::Errors(_)) {
            self.summary = crate::info::summarize(
                self.log
                    .iter()
                    .filter(|line| line.kind == LineKind::Out)
                    .map(|line| line.text.as_ref()),
            );
            self.show_summary = !self.summary.is_empty() && matches!(outcome, Outcome::Ok);
        }
        self.status = Status::Finished {
            elapsed: active.start.elapsed(),
            outcome,
            out: active.out,
        };
        false
    }

    fn stop(&mut self) {
        if let Status::Running(active) = &mut self.status {
            active.stopping = true;
            active.job.kill();
        }
    }

    fn clear_log(&mut self, cx: &mut Context<Self>) {
        if !self.running() {
            self.log.clear();
            self.summary.clear();
            self.show_summary = false;
            self.status = Status::Idle;
            cx.notify();
        }
    }

    fn push(&mut self, kind: LineKind, text: impl Into<SharedString>) {
        self.log.push(LogLine {
            text: text.into(),
            kind,
        });
    }

    fn copy_log(&self, cx: &mut App) {
        let text: Vec<&str> = self.log.iter().map(|l| l.text.as_ref()).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n")));
    }

    fn paste_path(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let path = PathBuf::from(text.trim().trim_matches('"'));
        if path.is_file() {
            self.set_file(&path, cx);
        }
    }

    fn options_summary(&self, inputs: &KeyInputs, cx: &App) -> String {
        let detected = self.file.as_ref().map(|f| guess_type(&f.path));
        let mut parts = vec![match self.intype {
            0 => "type: auto".to_string(),
            t if detected == Some(t) => format!("type: {} (detected)", TYPES[t]),
            t => format!("type: {}", TYPES[t]),
        }];
        let flags = [
            (self.flags.verify, "verify"),
            (self.flags.raw, "raw"),
            (self.flags.dev, "dev keys"),
            (self.flags.listromfs, "list romfs"),
            (
                !inputs.invalid_title_key && !self.titlekey.read(cx).text().is_empty(),
                "title key",
            ),
        ];
        parts.extend(
            flags
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, name)| name.to_string()),
        );
        if inputs.invalid_title_key {
            parts.push("invalid title key".into());
        }
        parts.join(" · ")
    }

    fn render_file_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .id("file-card")
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(72.))
            .px_4()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::PANEL))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(theme::FIELD)))
            .drag_over::<ExternalPaths>(|s, _, _, _| {
                s.border_color(rgb(theme::ACCENT))
                    .bg(rgb(theme::DROP_TARGET))
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.browse_file(cx)));

        let Some(file) = &self.file else {
            return card.border_dashed().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child("Drop a file here, or click to browse")
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme::MUTED))
                            .child("NSP · XCI · NCA · RomFS · KIP · NSO · save · package1/2"),
                    ),
            );
        };

        card.child(
            div()
                .size(px(42.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .bg(rgb(theme::FIELD))
                .text_color(rgb(theme::ACCENT))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .child(file.ext.clone()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(file.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(theme::MUTED))
                        .child(file.dir.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_color(rgb(theme::SUBTLE))
                .child(file.size.clone()),
        )
        .child(
            button("clear-file", "✕", ButtonStyle::Ghost, true).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.clear_file(cx);
                },
            )),
        )
    }

    fn render_field_row(
        &self,
        name: &'static str,
        input: &Entity<TextInput>,
        hint: Option<(u32, SharedString)>,
        on_browse: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label(name))
                    .child(input.clone())
                    .child(
                        button(name, "Browse", ButtonStyle::Secondary, true).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| on_browse(this, cx)),
                        ),
                    ),
            )
            .when_some(hint, |d, (color, text)| {
                d.child(
                    div()
                        .pl(px(80.))
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(text),
                )
            })
    }

    fn render_toolbar(&self, inputs: &KeyInputs, cx: &mut Context<Self>) -> impl IntoElement {
        let options_toggle = div()
            .id("options-toggle")
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .cursor_pointer()
            .text_color(rgb(theme::SUBTLE))
            .hover(|s| s.text_color(rgb(theme::TEXT)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.show_options = !this.show_options;
                cx.notify();
            }))
            .child(if self.show_options {
                "▾  Options"
            } else {
                "▸  Options"
            })
            .child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(theme::MUTED))
                    .child(self.options_summary(inputs, cx)),
            );

        let actions = if self.running() {
            div().child(
                button("stop", "Stop", ButtonStyle::Secondary, true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, _| this.stop())),
            )
        } else {
            div()
                .flex()
                .gap_2()
                .child(
                    button(
                        "info",
                        "Info",
                        ButtonStyle::Secondary,
                        self.can_run(false, inputs, cx),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run(false, cx))),
                )
                .child(
                    button(
                        "extract",
                        "Extract",
                        ButtonStyle::Primary,
                        self.can_run(true, inputs, cx),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run(true, cx))),
                )
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(options_toggle)
            .child(actions)
    }

    fn render_options(&self, inputs: &KeyInputs, cx: &mut Context<Self>) -> impl IntoElement {
        let detected = self.file.as_ref().map(|f| guess_type(&f.path));
        let types = TYPES.iter().enumerate().map(|(i, t)| {
            chip(("type", i), t, self.intype == i)
                .when(detected == Some(i) && i != 0 && self.intype != i, |c| {
                    c.border_dashed().border_color(rgb(theme::ACCENT))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.intype = i;
                    cx.notify();
                }))
        });

        macro_rules! flag {
            ($label:literal, $field:ident) => {
                chip($label, $label, self.flags.$field).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.flags.$field = !this.flags.$field;
                        cx.notify();
                    },
                ))
            };
        }

        let row = |name: &'static str| div().flex().items_center().gap_2().child(label(name));

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .bg(rgb(theme::PANEL))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(label("Type").pt(px(3.)))
                    .child(div().flex().flex_1().flex_wrap().gap_1().children(types)),
            )
            .child(
                row("Flags").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(flag!("verify hashes", verify))
                        .child(flag!("keep raw", raw))
                        .child(flag!("dev keys", dev))
                        .child(flag!("list romfs", listromfs)),
                ),
            )
            .child(self.render_field_row(
                "Title key",
                &self.titlekey,
                self.ticket_hint(inputs, cx),
                |this, cx| this.pick_path(false, |this, path, cx| this.use_ticket(&path, cx), cx),
                cx,
            ))
    }

    fn render_log(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .flex_1()
            .min_h_0()
            .rounded(px(8.))
            .bg(rgb(theme::PANEL))
            .border_1()
            .border_color(rgb(theme::BORDER));

        if self.log.is_empty() {
            let shortcuts = [
                (format!("{MOD_KEY}+O"), "open a file"),
                (format!("{MOD_KEY}+V"), "paste a file path"),
                (format!("{MOD_KEY}+I"), "show info"),
                (format!("{MOD_KEY}+E"), "extract"),
                ("Esc".into(), "stop"),
            ];
            return panel.flex().items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(12.))
                    .text_color(rgb(theme::MUTED))
                    .children(shortcuts.into_iter().map(|(keys, what)| {
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(70.))
                                    .flex()
                                    .justify_end()
                                    .text_color(rgb(theme::SUBTLE))
                                    .child(keys),
                            )
                            .child(what)
                    })),
            );
        }

        if self.show_summary {
            return panel.p_2().child(
                uniform_list(
                    "info-summary",
                    self.summary.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        this.summary[range]
                            .iter()
                            .map(|row| {
                                div()
                                    .h(px(24.))
                                    .flex()
                                    .gap_3()
                                    .child(div().flex_1().truncate().child(row.label.clone()))
                                    .child(row.value.clone())
                            })
                            .collect()
                    }),
                )
                .size_full(),
            );
        }

        panel
            .p_2()
            .font_family(theme::MONO_FONT)
            .text_size(px(12.))
            .child(
                uniform_list(
                    "log",
                    self.log.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        this.log[range]
                            .iter()
                            .map(|line| {
                                let color = match line.kind {
                                    LineKind::Cmd => theme::ACCENT,
                                    LineKind::Out => theme::TEXT,
                                    LineKind::Warn => theme::WARN,
                                    LineKind::Err => theme::ERR,
                                };
                                div()
                                    .h(px(18.))
                                    .px_1()
                                    .whitespace_nowrap()
                                    .text_color(rgb(color))
                                    .child(line.text.clone())
                            })
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .track_scroll(self.log_scroll.clone())
                .size_full(),
            )
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let secs = |d: Duration| format!("{:.1}s", d.as_secs_f32());
        let (color, text) = match &self.status {
            Status::Idle => (theme::MUTED, "Ready".to_string()),
            Status::Running(active) => (
                theme::ACCENT,
                format!("Running… {}", secs(active.start.elapsed())),
            ),
            Status::Finished {
                elapsed, outcome, ..
            } => match outcome {
                Outcome::Ok => (theme::OK, format!("Finished in {}", secs(*elapsed))),
                Outcome::Errors(1) => (
                    theme::WARN,
                    format!("Finished with 1 error in {}", secs(*elapsed)),
                ),
                Outcome::Errors(n) => (
                    theme::WARN,
                    format!("Finished with {n} errors in {}", secs(*elapsed)),
                ),
                Outcome::Failed(Some(code)) => {
                    (theme::ERR, format!("Failed with exit code {code}"))
                }
                Outcome::Failed(None) => (theme::ERR, "Failed".to_string()),
                Outcome::Stopped => (theme::WARN, "Stopped".to_string()),
            },
        };
        let partial = matches!(&self.status, Status::Finished { out: Some(_), outcome, .. } if !matches!(outcome, Outcome::Ok));
        let text = if partial {
            format!("{text} · Partial output")
        } else {
            text
        };
        let out = match &self.status {
            Status::Finished { out, .. } => out.clone(),
            _ => None,
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px_4()
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::PANEL))
            .text_size(px(12.))
            .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
            .child(div().flex_1().text_color(rgb(theme::SUBTLE)).child(text))
            .when(!self.summary.is_empty(), |d| {
                let label = if self.show_summary {
                    "Raw output"
                } else {
                    "Summary"
                };
                d.child(
                    button("toggle-summary", label, ButtonStyle::Ghost, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.show_summary = !this.show_summary;
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(!self.log.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(rgb(theme::MUTED))
                        .child(format!("{} lines", self.log.len())),
                )
                .child(
                    button("copy", "Copy", ButtonStyle::Ghost, true)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_log(cx))),
                )
                .child(
                    button("clear", "Clear", ButtonStyle::Ghost, !self.running())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_log(cx))),
                )
            })
            .when_some(out, |d, out| {
                d.child(
                    button("open-out", "Open folder", ButtonStyle::Ghost, true)
                        .on_click(move |_, _, cx| cx.open_with_system(&out)),
                )
            })
    }
}

impl Focusable for HactoolGui {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HactoolGui {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let keys = self.keys.read(cx).text();
        let inputs = KeyInputs::check(&keys, &self.titlekey.read(cx).text());
        let keys_hint = if keys.is_empty() {
            Some((
                theme::WARN,
                "No keyset: encrypted content can't be decrypted".into(),
            ))
        } else if inputs.missing_keyset {
            Some((theme::ERR, "Keyset file not found".into()))
        } else {
            None
        };

        div()
            .key_context("HactoolGui")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenFile, _, cx| this.browse_file(cx)))
            .on_action(cx.listener(|this, _: &RunInfo, _, cx| this.run(false, cx)))
            .on_action(cx.listener(|this, _: &RunExtract, _, cx| this.run(true, cx)))
            .on_action(cx.listener(|this, _: &Stop, _, _| this.stop()))
            .on_action(cx.listener(|this, _: &ClearLog, _, cx| this.clear_log(cx)))
            .on_action(cx.listener(|this, _: &PastePath, _, cx| this.paste_path(cx)))
            .on_action(|_: &FocusNext, window, _| window.focus_next())
            .on_action(|_: &FocusPrev, window, _| window.focus_prev())
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().iter().find(|p| p.is_file()) {
                    this.set_file(path, cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .p_4()
                    .child(self.render_file_card(cx))
                    .child(self.render_field_row(
                        "Output",
                        &self.out,
                        None,
                        |this, cx| this.browse_into(this.out.clone(), true, cx),
                        cx,
                    ))
                    .when(
                        self.occupied.as_deref() == Some(Path::new(&self.out.read(cx).text())),
                        |d| {
                            d.child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child("Output folder contains files.")
                                    .child(
                                        button(
                                            "fresh",
                                            "Use fresh sibling",
                                            ButtonStyle::Secondary,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.start(true, Destination::Sibling, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        button(
                                            "reuse",
                                            "Extract here anyway",
                                            ButtonStyle::Ghost,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.start(true, Destination::Reuse, cx)
                                            }),
                                        ),
                                    ),
                            )
                        },
                    )
                    .child(self.render_field_row(
                        "Keys",
                        &self.keys,
                        keys_hint,
                        |this, cx| this.browse_into(this.keys.clone(), false, cx),
                        cx,
                    ))
                    .child(self.render_toolbar(&inputs, cx))
                    .when(self.show_options, |d| {
                        d.child(self.render_options(&inputs, cx))
                    })
                    .child(self.render_log(cx)),
            )
            .child(self.render_status(cx))
    }
}
