use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    App, ClickEvent, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    FontWeight, KeyBinding, ListHorizontalSizingBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathPromptOptions, Pixels, ScrollHandle, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px, rgb,
    transparent_black, uniform_list,
};

use crate::config;
use crate::filetype::FileType;
use crate::info::{self, SizeOrder, Summary};
use crate::input::TextInput;
use crate::output::{self, Destination};
use crate::runner::{
    Flags, Job, LineKind, LogLine, Request, build_args, display_command, first_error,
};
use crate::theme;
use crate::ticket::{self, TitleKey};
use crate::ui::{
    self, ButtonStyle, button, chip, ellipsize, focusable, human_size, label, tab, tooltip,
};
use crate::validation::KeyInputs;

actions!(
    hactool_gui,
    [
        OpenFile,
        RunInspect,
        RunExtract,
        Stop,
        ClearLog,
        FocusNext,
        FocusPrev,
        PastePath,
        FocusFilter
    ]
);

/// Window height below which the layout tightens.
const COMPACT_HEIGHT: f32 = 560.;

// File table columns, shared by the header and the rows.
const SIZE_COL_W: f32 = 84.;
const HASH_COL_W: f32 = 44.;
const COPY_COL_W: f32 = 64.;

const MOD_KEY: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("HactoolGui");
    cx.bind_keys([
        KeyBinding::new(secondary!("o"), OpenFile, ctx),
        KeyBinding::new(secondary!("i"), RunInspect, ctx),
        KeyBinding::new(secondary!("e"), RunExtract, ctx),
        KeyBinding::new(secondary!("enter"), RunExtract, ctx),
        KeyBinding::new("escape", Stop, ctx),
        KeyBinding::new(secondary!("l"), ClearLog, ctx),
        KeyBinding::new("tab", FocusNext, ctx),
        KeyBinding::new("shift-tab", FocusPrev, ctx),
        KeyBinding::new(secondary!("v"), PastePath, ctx),
        KeyBinding::new(secondary!("f"), FocusFilter, ctx),
    ]);
}

struct SelectedFile {
    path: PathBuf,
    name: SharedString,
    dir: SharedString,
    ext: SharedString,
    size: SharedString,
    detected: Option<FileType>,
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
            detected: FileType::detect(path),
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
    /// Whether this run created `out`.
    created_out: bool,
    stopping: bool,
}

enum Status {
    Idle,
    Running(ActiveJob),
    Finished {
        elapsed: Duration,
        outcome: Outcome,
        out: Option<PathBuf>,
        has_output: bool,
        first_error: Option<usize>,
    },
}

impl Status {
    fn failed(log: &[LogLine]) -> Self {
        Status::Finished {
            elapsed: Duration::ZERO,
            outcome: Outcome::Failed(None),
            out: None,
            has_output: false,
            first_error: first_error(log),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Summary,
    Log,
}

/// An output folder that already has files, awaiting the user's choice.
struct Occupied {
    path: PathBuf,
    sibling: Option<PathBuf>,
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// A scrollbar thumb being dragged.
struct ThumbDrag {
    handle: ScrollHandle,
    /// Where the pointer grabbed the thumb, from its top.
    grab: Pixels,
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
    occupied: Option<Occupied>,
    /// `None` for auto.
    intype: Option<FileType>,
    flags: Flags,
    show_options: bool,
    summary: Summary,
    view: View,
    filter: Entity<TextInput>,
    size_order: SizeOrder,
    /// Indices into `summary.files`, filtered and sorted.
    visible_files: Vec<usize>,
    log: Vec<LogLine>,
    log_filter: Entity<TextInput>,
    problems_only: bool,
    /// Indices into `log` that pass the log filter; `None` when nothing is filtered out.
    visible_log: Option<Vec<usize>>,
    log_scroll: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    rows_scroll: UniformListScrollHandle,
    meta_scroll: ScrollHandle,
    scroll_drag: Option<ThumbDrag>,
    /// Log line the user jumped to.
    highlight: Option<usize>,
    /// Which copy button last succeeded, for feedback.
    copied: Option<SharedString>,
    /// Why the last paste or drop was ignored, shown briefly in the status bar.
    notice: Option<SharedString>,
    compact: bool,
    /// What the window title was last set to.
    window_title: SharedString,
    status: Status,
    /// Validity of the keyset and title key fields.
    inputs: KeyInputs,
    _subscriptions: Vec<Subscription>,
}

impl HactoolGui {
    pub fn new(window: &mut Window, initial: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let (keys, settings_error) = match config::saved_keys() {
            Ok(saved) => (saved.unwrap_or_else(config::default_keys), None),
            Err(e) => (config::default_keys(), Some(e)),
        };
        let keys = cx.new(|cx| TextInput::new(cx, "path to prod.keys", keys));
        let out = cx.new(|cx| TextInput::new(cx, "where to extract to", ""));
        let titlekey = cx.new(|cx| TextInput::new(cx, "32 hex digits, for Rights ID titles", ""));
        let filter = cx.new(|cx| TextInput::new(cx, "Filter by name or extension, e.g. .nca", ""));
        let log_filter = cx.new(|cx| TextInput::new(cx, "Filter lines", ""));
        let subscriptions = vec![
            cx.observe(&keys, |this, _, cx| this.check_inputs(cx)),
            cx.observe(&titlekey, |this, _, cx| this.check_inputs(cx)),
            cx.observe(&out, |_, _, cx| cx.notify()),
            cx.observe(&filter, |this, _, cx| this.refilter(cx)),
            cx.observe(&log_filter, |this, _, cx| this.refilter_log(cx)),
            // The keyset may have been created or moved while the window was in the background.
            cx.observe_window_activation(window, |this, _, cx| this.check_inputs(cx)),
            // A focused button can vanish (e.g. once a run starts); keep shortcuts working.
            cx.on_focus_lost(window, |this, window, cx| {
                window.focus(&this.focus_handle, cx)
            }),
        ];
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            file: None,
            keys,
            out,
            titlekey,
            ticket: TicketNote::None,
            auto_out: None,
            occupied: None,
            intype: None,
            flags: Flags::default(),
            show_options: false,
            summary: Summary::default(),
            view: View::Log,
            filter,
            size_order: SizeOrder::Listed,
            visible_files: Vec::new(),
            log: Vec::new(),
            log_filter,
            problems_only: false,
            visible_log: None,
            log_scroll: UniformListScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            rows_scroll: UniformListScrollHandle::new(),
            meta_scroll: ScrollHandle::new(),
            scroll_drag: None,
            highlight: None,
            copied: None,
            notice: None,
            compact: false,
            window_title: "hactool".into(),
            status: Status::Idle,
            inputs: KeyInputs::default(),
            _subscriptions: subscriptions,
        };
        this.check_inputs(cx);
        if let Some(e) = settings_error {
            this.show_notice(format!("Couldn't read saved settings: {e}"), cx);
        }
        if let Some(path) = initial {
            this.open_path(&path, cx);
        }
        this
    }

    fn check_inputs(&mut self, cx: &mut Context<Self>) {
        self.inputs = KeyInputs::check(&self.keys.read(cx).text(), &self.titlekey.read(cx).text());
        cx.notify();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.visible_files = info::visible(
            &self.summary.files,
            &self.filter.read(cx).text(),
            self.size_order,
        );
        cx.notify();
    }

    fn refilter_log(&mut self, cx: &mut Context<Self>) {
        let query = self.log_filter.read(cx).text().to_lowercase();
        self.visible_log = (self.problems_only || !query.is_empty()).then(|| {
            (0..self.log.len())
                .filter(|&i| {
                    let line = &self.log[i];
                    (!self.problems_only || matches!(line.kind, LineKind::Warn | LineKind::Err))
                        && (query.is_empty() || line.text.to_lowercase().contains(&query))
                })
                .collect()
        });
        cx.notify();
    }

    fn clear_log_filter(&mut self, cx: &mut Context<Self>) {
        self.problems_only = false;
        self.log_filter.update(cx, |i, cx| i.set_text("", cx));
        self.refilter_log(cx);
    }

    /// Rows shown in the log view.
    fn log_rows(&self) -> usize {
        self.visible_log.as_ref().map_or(self.log.len(), Vec::len)
    }

    /// The `log` index shown at `row`.
    fn log_index(&self, row: usize) -> usize {
        self.visible_log.as_ref().map_or(row, |v| v[row])
    }

    fn running(&self) -> bool {
        matches!(self.status, Status::Running(_))
    }

    /// The chosen type, or the detected one when set to auto.
    fn resolved_type(&self) -> Option<FileType> {
        let file = self.file.as_ref()?;
        self.intype.or(file.detected)
    }

    fn set_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.occupied = None;
        self.notice = None;
        let absolute = std::path::absolute(path);
        let path = absolute.as_deref().unwrap_or(path);
        let file = SelectedFile::new(path);
        self.intype = file.detected;
        self.file = Some(file);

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
        if self.resolved_type() != Some(FileType::Nca) || !self.titlekey.read(cx).text().is_empty()
        {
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

    fn ticket_hint(&self, cx: &App) -> Option<(u32, SharedString)> {
        let current = self.titlekey.read(cx).text();
        if self.inputs.invalid_title_key {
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
            let picked = rx.await;
            let _ = this.update(cx, |this, cx| match picked {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(path) = paths.pop() {
                        on_pick(this, path, cx);
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => this.show_notice(format!("Couldn't open the file dialog: {e}"), cx),
                Err(_) => this.show_notice("The file dialog closed unexpectedly", cx),
            });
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

    fn can_run(&self, extract: bool, cx: &App) -> bool {
        self.file.is_some()
            && !self.running()
            && self.inputs.allows(self.resolved_type(), extract)
            && (!extract || !self.out.read(cx).text().is_empty())
    }

    fn run(&mut self, extract: bool, cx: &mut Context<Self>) {
        self.start(extract, Destination::Check, cx);
    }

    fn start(&mut self, extract: bool, destination: Destination, cx: &mut Context<Self>) {
        // Fresh, in case the keyset changed on disk since the last check.
        self.check_inputs(cx);
        if !self.can_run(extract, cx) {
            return;
        }
        let keys = self.keys.read(cx).text();
        let titlekey = self.titlekey.read(cx).text();
        let Some(file) = self.file.as_ref().map(|f| f.path.clone()) else {
            return;
        };
        let intype = self.resolved_type();
        let mut out = None;
        let mut created_out = false;
        if extract {
            let requested = PathBuf::from(self.out.read(cx).text());
            if !matches!(destination, Destination::Check)
                && self.occupied.as_ref().map(|o| &o.path) != Some(&requested)
            {
                return;
            }
            match output::prepare(&requested, destination) {
                Ok(Some(prepared)) => {
                    out = Some(prepared.path);
                    created_out = prepared.created;
                }
                Ok(None) => {
                    self.occupied = Some(Occupied {
                        sibling: output::next_sibling(&requested),
                        path: requested,
                    });
                    cx.notify();
                    return;
                }
                Err(e) => {
                    self.reset_results(cx);
                    self.push(
                        LineKind::Err,
                        format!("Can't prepare {}: {e}", requested.display()),
                        cx,
                    );
                    self.status = Status::failed(&self.log);
                    return;
                }
            }
        }
        self.occupied = None;
        if let Err(e) = config::save_keys(&keys) {
            self.show_notice(format!("Couldn't save the keyset path: {e}"), cx);
        }
        self.reset_results(cx);

        let key_path = (!keys.is_empty() && !self.inputs.missing_keyset)
            .then(|| std::path::absolute(&keys).unwrap_or_else(|_| PathBuf::from(&keys)));
        let args = build_args(&Request {
            file: &file,
            keys: &key_path
                .as_deref()
                .map(|p| p.to_string_lossy())
                .unwrap_or_default(),
            out: out.as_deref(),
            intype,
            titlekey: if self.inputs.invalid_title_key {
                ""
            } else {
                &titlekey
            },
            flags: self.flags,
        });
        self.push(LineKind::Cmd, display_command(&args), cx);

        let job = match Job::spawn(&args, out.as_deref()) {
            Ok(job) => job,
            Err(e) => {
                self.push(LineKind::Err, format!("Failed to start hactool: {e}"), cx);
                self.status = Status::failed(&self.log);
                return;
            }
        };
        self.status = Status::Running(ActiveJob {
            job,
            start: Instant::now(),
            out,
            created_out,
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
            let follow = self.log_at_bottom();
            for line in lines {
                self.append(line);
            }
            self.refilter_log(cx);
            if follow {
                self.jump_to_latest();
            }
        }
        // Every tick, for the elapsed timer.
        cx.notify();

        let Some(result) = finished else { return true };
        let Status::Running(active) = std::mem::replace(&mut self.status, Status::Idle) else {
            unreachable!()
        };
        let errors: usize = self
            .log
            .iter()
            .filter(|l| l.kind == LineKind::Err)
            .map(|l| l.repeats)
            .sum();
        let outcome = match result {
            _ if active.stopping => Outcome::Stopped,
            Ok(s) if s.success() && errors == 0 => Outcome::Ok,
            Ok(s) if s.success() => Outcome::Errors(errors),
            Ok(s) => Outcome::Failed(s.code()),
            Err(e) => {
                self.push(
                    LineKind::Err,
                    format!("Couldn't get hactool's exit status: {e}"),
                    cx,
                );
                Outcome::Failed(None)
            }
        };
        if active.out.is_none() && matches!(outcome, Outcome::Ok | Outcome::Errors(_)) {
            self.summary = info::summarize(
                self.log
                    .iter()
                    .filter(|line| line.kind == LineKind::Out)
                    .map(|line| line.text.as_ref()),
            );
            self.refilter(cx);
            if !self.summary.is_empty() && matches!(outcome, Outcome::Ok) {
                self.view = View::Summary;
            }
        }
        let has_output = active.out.as_deref().is_some_and(output::has_files);
        let mut out = active.out;
        // Don't leave behind an empty folder that this run made.
        if !matches!(outcome, Outcome::Ok)
            && !has_output
            && active.created_out
            && let Some(dir) = &out
        {
            match std::fs::remove_dir(dir) {
                Ok(()) => out = None,
                Err(e) => self.push(
                    LineKind::Warn,
                    format!("Couldn't remove the empty folder {}: {e}", dir.display()),
                    cx,
                ),
            }
        }
        self.status = Status::Finished {
            elapsed: active.start.elapsed(),
            outcome,
            has_output,
            out,
            first_error: first_error(&self.log),
        };
        false
    }

    /// Whether the log is scrolled to its end, as of the last layout.
    fn log_at_bottom(&self) -> bool {
        let state = self.log_scroll.0.borrow();
        let handle = &state.base_handle;
        handle.offset().y + handle.max_offset().y <= px(1.)
    }

    fn jump_to_latest(&mut self) {
        if let Some(last) = self.log_rows().checked_sub(1) {
            self.log_scroll.scroll_to_item(last, ScrollStrategy::Bottom);
        }
    }

    fn show_log_line(&mut self, ix: usize, cx: &mut Context<Self>) {
        // Rows are log indices only when unfiltered.
        self.clear_log_filter(cx);
        self.view = View::Log;
        self.highlight = Some(ix);
        self.log_scroll
            .scroll_to_item_strict(ix, ScrollStrategy::Center);
        cx.notify();
    }

    fn reset_results(&mut self, cx: &mut Context<Self>) {
        self.log.clear();
        self.log_scroll = UniformListScrollHandle::new();
        self.files_scroll = UniformListScrollHandle::new();
        self.rows_scroll = UniformListScrollHandle::new();
        self.meta_scroll = ScrollHandle::new();
        self.highlight = None;
        self.summary = Summary::default();
        self.view = View::Log;
        self.size_order = SizeOrder::Listed;
        self.copied = None;
        self.filter.update(cx, |i, cx| i.set_text("", cx));
        self.refilter(cx);
        self.clear_log_filter(cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Status::Running(active) = &mut self.status else {
            return;
        };
        active.stopping = true;
        if let Err(e) = active.job.kill() {
            active.stopping = false;
            self.push(LineKind::Err, format!("Couldn't stop hactool: {e}"), cx);
        }
    }

    fn clear_log(&mut self, cx: &mut Context<Self>) {
        if !self.running() {
            self.reset_results(cx);
            self.status = Status::Idle;
        }
    }

    fn push(&mut self, kind: LineKind, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.append(LogLine::new(kind, text));
        self.refilter_log(cx);
    }

    /// Folds a warning or error into the previous line when it repeats it.
    fn append(&mut self, line: LogLine) {
        if matches!(line.kind, LineKind::Warn | LineKind::Err)
            && let Some(last) = self.log.last_mut()
            && last.kind == line.kind
            && last.text == line.text
        {
            last.repeats += line.repeats;
        } else {
            self.log.push(line);
        }
    }

    fn copy(&mut self, id: impl Into<SharedString>, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let id = id.into();
        self.copied = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied.as_ref() == Some(&id) {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn copy_view(&mut self, cx: &mut Context<Self>) {
        let text = match self.view {
            View::Log => {
                let lines: Vec<String> = (0..self.log_rows())
                    .map(|row| self.log[self.log_index(row)].copy_text())
                    .collect();
                lines.join("\n")
            }
            View::Summary => {
                let mut lines: Vec<String> = self
                    .summary
                    .rows
                    .iter()
                    .map(|r| format!("{}: {}", r.label, r.value))
                    .collect();
                lines.extend(self.visible_files.iter().map(|&i| {
                    let file = &self.summary.files[i];
                    let mut fields = vec![file.path.clone(), human_size(file.size)];
                    fields.extend(file.verification.map(String::from));
                    fields.join("\t")
                }));
                lines.join("\n")
            }
        };
        self.copy("view", text, cx);
    }

    fn copied_label(&self, id: &str, label: &'static str) -> &'static str {
        if self.copied.as_ref().is_some_and(|c| c.as_ref() == id) {
            "Copied"
        } else {
            label
        }
    }

    fn paste_path(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            self.show_notice("The clipboard has no text to open", cx);
            return;
        };
        self.open_path(Path::new(text.trim().trim_matches('"')), cx);
    }

    /// Opens `path` if it's a file, else says why not.
    fn open_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        if path.is_file() {
            self.set_file(path, cx);
        } else if path.is_dir() {
            self.show_notice("That's a folder; open a file inside it", cx);
        } else {
            let name = ellipsize(&path.display().to_string(), 60);
            self.show_notice(format!("No file at {name}"), cx);
        }
    }

    fn show_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.notice = Some(text.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice.as_ref() == Some(&text) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn options_summary(&self, cx: &App) -> String {
        let detected = self.file.as_ref().and_then(|f| f.detected);
        let mut parts = vec![match self.intype {
            None => "type: auto".to_string(),
            Some(t) if detected == Some(t) => format!("type: {} (detected)", t.name()),
            Some(t) => format!("type: {}", t.name()),
        }];
        let flags = [
            (self.flags.verify, "verify"),
            (self.flags.raw, "raw"),
            (self.flags.dev, "dev keys"),
            (self.flags.listromfs, "list romfs"),
            (
                !self.inputs.invalid_title_key && !self.titlekey.read(cx).text().is_empty(),
                "title key",
            ),
        ];
        parts.extend(
            flags
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, name)| name.to_string()),
        );
        if self.inputs.invalid_title_key {
            parts.push("invalid title key".into());
        }
        parts.join(" · ")
    }

    fn render_file_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = focusable(div().id("file-card"))
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(if self.compact { 44. } else { 72. }))
            .px_4()
            .rounded(px(ui::PANEL_RADIUS))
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
                    .when(!self.compact, |d| {
                        d.child(
                            div()
                                .text_size(px(ui::SMALL_TEXT))
                                .text_color(rgb(theme::MUTED))
                                .child("NSP · XCI · NCA · RomFS · KIP · NSO · save · package1/2"),
                        )
                    }),
            );
        };

        card.tooltip(tooltip(file.path.display().to_string()))
            .child(
                div()
                    .size(px(if self.compact { 28. } else { 42. }))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(rgb(theme::FIELD))
                    .text_color(rgb(theme::ACCENT))
                    .text_size(px(if self.compact { 9. } else { 11. }))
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
                            .map(ui::single_line)
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(file.name.clone()),
                    )
                    .when(!self.compact, |d| {
                        d.child(
                            div()
                                .map(ui::single_line)
                                .text_size(px(ui::SMALL_TEXT))
                                .text_color(rgb(theme::MUTED))
                                .child(file.dir.clone()),
                        )
                    }),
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
                        .pl(px(ui::FIELD_INDENT))
                        .text_size(px(ui::SMALL_TEXT))
                        .text_color(rgb(color))
                        .child(text),
                )
            })
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let options_toggle = focusable(div().id("options-toggle"))
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            // Keeps the text on the label column despite the focus-ring padding.
            .ml(px(-5.))
            .px_1()
            .rounded(px(ui::RADIUS))
            .border_1()
            .border_color(transparent_black())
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
                    .map(ui::single_line)
                    .text_size(px(ui::SMALL_TEXT))
                    .text_color(rgb(theme::MUTED))
                    .child(self.options_summary(cx)),
            );

        let actions = if self.running() {
            div().child(
                button("stop", "Stop", ButtonStyle::Secondary, true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.stop(cx))),
            )
        } else {
            div()
                .flex()
                .gap_2()
                .child(
                    button(
                        "inspect",
                        "Inspect",
                        ButtonStyle::Secondary,
                        self.can_run(false, cx),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run(false, cx))),
                )
                .child(
                    button(
                        "extract",
                        "Extract",
                        ButtonStyle::Primary,
                        self.can_run(true, cx),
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

    fn render_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let detected = self.file.as_ref().and_then(|f| f.detected);
        let choices = std::iter::once(None).chain(FileType::ALL.map(Some));
        let types = choices.enumerate().map(|(i, ty)| {
            chip(
                ("type", i),
                ty.map_or("auto", FileType::name),
                self.intype == ty,
            )
            .when(ty.is_some() && detected == ty && self.intype != ty, |c| {
                c.border_dashed().border_color(rgb(theme::ACCENT))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.intype = ty;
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
            .rounded(px(ui::PANEL_RADIUS))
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
                self.ticket_hint(cx),
                |this, cx| this.pick_path(false, |this, path, cx| this.use_ticket(&path, cx), cx),
                cx,
            ))
    }

    fn keys_hint(&self, keys: &str) -> Option<(u32, SharedString)> {
        let keyless = self
            .resolved_type()
            .filter(|t| t.inspects_without_keys())
            .map(|t| t.name().to_uppercase());
        if self.inputs.missing_keyset {
            let text = match (&keyless, &self.file) {
                (Some(f), _) => format!(
                    "Keyset file not found · Extract is blocked, but {f} can be inspected without keys"
                ),
                (None, Some(_)) => "Keyset file not found · Inspect and Extract are blocked".into(),
                (None, None) => "Keyset file not found".into(),
            };
            return Some((theme::ERR, text.into()));
        }
        if keys.is_empty() {
            return Some(match keyless {
                Some(f) => (
                    theme::SUBTLE,
                    format!("No keyset needed to inspect {f}").into(),
                ),
                None => (
                    theme::WARN,
                    "No keyset: encrypted content can't be decrypted".into(),
                ),
            });
        }
        None
    }

    fn render_occupied(&self, occupied: &Occupied, cx: &mut Context<Self>) -> impl IntoElement {
        let max = if self.compact { 16 } else { 28 };
        let name = ellipsize(&file_name(&occupied.path), max);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .when(!self.compact, |d| d.pl(px(ui::FIELD_INDENT)))
            .child(
                div()
                    .id("occupied")
                    .text_color(rgb(theme::WARN))
                    .tooltip(tooltip(occupied.path.display().to_string()))
                    .child(if self.compact {
                        format!("{name} isn't empty.")
                    } else {
                        format!("{name} already contains files.")
                    }),
            )
            .when_some(occupied.sibling.as_deref(), |d, sibling| {
                d.child(
                    button(
                        "fresh",
                        format!("Extract to {}", ellipsize(&file_name(sibling), max)),
                        ButtonStyle::Secondary,
                        true,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start(true, Destination::Sibling, cx)
                    })),
                )
            })
            .child(
                button("reuse", "Extract here anyway", ButtonStyle::Ghost, true).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start(true, Destination::Reuse, cx)
                    }),
                ),
            )
    }

    fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.log.is_empty() {
            let shortcuts = [
                (format!("{MOD_KEY}+O"), "open a file"),
                (format!("{MOD_KEY}+V"), "paste a file path"),
                (format!("{MOD_KEY}+I"), "inspect contents"),
                (format!("{MOD_KEY}+E"), "extract"),
                ("Esc".into(), "stop"),
            ];
            return panel().flex().items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(ui::SMALL_TEXT))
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

        let body = match self.view {
            View::Summary => self.render_summary(cx).into_any_element(),
            View::Log => self.render_log(cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(self.render_results_header(cx))
            .child(body)
    }

    fn render_results_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = match self.view {
            View::Summary if !self.summary.files.is_empty() => format!(
                "{} of {} files",
                self.visible_files.len(),
                self.summary.files.len()
            ),
            View::Summary if self.summary.files_unlisted() => {
                "hactool doesn't list files for archives this large; extract to see them".into()
            }
            View::Summary => String::new(),
            View::Log if self.visible_log.is_some() => {
                format!("{} of {} lines", self.log_rows(), self.log.len())
            }
            View::Log => format!("{} lines", self.log.len()),
        };
        let copy_label = match self.view {
            View::Summary => "Copy summary",
            View::Log => "Copy log",
        };
        let view_tab = |id, label, view| {
            tab(id, label, self.view == view).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.view = view;
                    cx.notify();
                },
            ))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .map(|d| {
                if self.summary.is_empty() {
                    // A lone view is a heading, not a switch.
                    d.child(
                        div()
                            .px(px(11.))
                            .text_size(px(ui::SMALL_TEXT))
                            .child("Raw output"),
                    )
                } else {
                    d.child(view_tab("view-summary", "Summary", View::Summary))
                        .child(view_tab("view-log", "Raw output", View::Log))
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .map(ui::single_line)
                    .text_size(px(ui::SMALL_TEXT))
                    .text_color(rgb(theme::MUTED))
                    .child(detail),
            )
            .child(
                button(
                    "copy-view",
                    self.copied_label("view", copy_label),
                    ButtonStyle::Ghost,
                    true,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_view(cx))),
            )
            .child(
                button("clear", "Clear", ButtonStyle::Ghost, !self.running())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_log(cx))),
            )
    }

    fn render_summary(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let metadata_row = |row: &info::InfoRow| {
            div()
                .w_full()
                .h(px(22.))
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .map(ui::single_line)
                        .text_color(rgb(theme::SUBTLE))
                        .child(row.label.clone()),
                )
                .child(div().flex_none().child(row.value.clone()))
        };

        if self.summary.files.is_empty() {
            return panel()
                .p_2()
                .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .child(
                            uniform_list(
                                "info-summary",
                                self.summary.rows.len(),
                                cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                                    this.summary.rows[range].iter().map(metadata_row).collect()
                                }),
                            )
                            .track_scroll(&self.rows_scroll)
                            .size_full(),
                        )
                        .children(self.scrollbar(
                            "rows-thumb",
                            self.rows_scroll.0.borrow().base_handle.clone(),
                            cx,
                        )),
                );
        }

        let query = self.filter.read(cx).text();
        let has_verification = self.summary.files.iter().any(|f| f.verification.is_some());
        let sort_label = match self.size_order {
            SizeOrder::Listed => "Size",
            SizeOrder::Largest => "Size ↓",
            SizeOrder::Smallest => "Size ↑",
        };

        let metadata = if self.compact {
            // Full list in the tooltip.
            let pairs: Vec<String> = self
                .summary
                .rows
                .iter()
                .map(|r| format!("{} {}", r.label, r.value))
                .collect();
            div()
                .id("info-rows")
                .flex_none()
                .px_1()
                .map(ui::single_line)
                .text_size(px(ui::SMALL_TEXT))
                .text_color(rgb(theme::SUBTLE))
                .tooltip(tooltip(pairs.join("\n")))
                .child(pairs.join(" · "))
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_none()
                .child(
                    div()
                        .id("info-rows")
                        .max_h(px(112.))
                        .overflow_y_scroll()
                        .track_scroll(&self.meta_scroll)
                        .px_1()
                        .children(self.summary.rows.iter().map(metadata_row)),
                )
                .children(self.scrollbar("meta-thumb", self.meta_scroll.clone(), cx))
                .into_any_element()
        };

        let sort = focusable(
            div()
                .id("sort-size")
                .w(px(SIZE_COL_W))
                .flex()
                .flex_none()
                .justify_end()
                .px_1()
                .rounded(px(ui::RADIUS))
                .border_1()
                .border_color(transparent_black())
                .text_size(px(ui::SMALL_TEXT))
                .text_color(rgb(theme::MUTED))
                .cursor_pointer()
                .when(self.size_order != SizeOrder::Listed, |d| {
                    d.text_color(rgb(theme::ACCENT))
                })
                .hover(|s| s.text_color(rgb(theme::TEXT))),
        )
        .child(sort_label)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.size_order = this.size_order.next();
            this.refilter(cx);
        }));

        let filter = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(self.filter.clone())
            .when(!query.is_empty(), |d| {
                d.child(
                    button("clear-filter", "Clear filter", ButtonStyle::Ghost, true)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_filter(cx))),
                )
            });

        // Compact: no column header; sorting sits beside the filter.
        let (filter, header) = if self.compact {
            (filter.child(sort), None)
        } else {
            let header = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .h(px(24.))
                .px_1()
                .border_b_1()
                .border_color(rgb(theme::BORDER))
                .text_size(px(ui::SMALL_TEXT))
                .text_color(rgb(theme::MUTED))
                .child(div().flex_1().min_w_0().child("Path"))
                .child(sort)
                .when(has_verification, |d| {
                    d.child(div().w(px(HASH_COL_W)).child("Hash"))
                })
                .child(div().w(px(COPY_COL_W)));
            (filter, Some(header))
        };

        let table = if self.visible_files.is_empty() {
            div()
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(rgb(theme::SUBTLE))
                .child(format!("No files match “{query}”"))
                .child(
                    button(
                        "clear-filter-empty",
                        "Clear filter",
                        ButtonStyle::Secondary,
                        true,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_filter(cx))),
                )
                .into_any_element()
        } else {
            let list = uniform_list(
                "files",
                self.visible_files.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    this.visible_files[range]
                        .iter()
                        .map(|&i| {
                            let file = &this.summary.files[i];
                            let copy_id: SharedString = format!("path-{i}").into();
                            let path = file.path.clone();
                            div()
                                .w_full()
                                .h(px(26.))
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_1()
                                .rounded(px(ui::RADIUS))
                                .hover(|s| s.bg(rgb(theme::FIELD)))
                                .child(path_cell(&file.path))
                                .child(
                                    div()
                                        .w(px(SIZE_COL_W))
                                        .flex()
                                        .justify_end()
                                        .px_1()
                                        .text_color(rgb(theme::SUBTLE))
                                        .child(human_size(file.size)),
                                )
                                .when(has_verification, |d| {
                                    d.child(
                                        div()
                                            .w(px(HASH_COL_W))
                                            .text_size(px(ui::SMALL_TEXT))
                                            .text_color(rgb(match file.verification {
                                                Some("GOOD") => theme::OK,
                                                Some(_) => theme::ERR,
                                                None => theme::MUTED,
                                            }))
                                            .child(file.verification.unwrap_or("—")),
                                    )
                                })
                                .child(
                                    div().w(px(COPY_COL_W)).flex().justify_end().child(
                                        button(
                                            ("copy-path", i),
                                            this.copied_label(&copy_id, "Copy path"),
                                            ButtonStyle::Ghost,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.copy(copy_id.clone(), path.clone(), cx)
                                            }),
                                        ),
                                    ),
                                )
                        })
                        .collect()
                }),
            );
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list.track_scroll(&self.files_scroll).size_full())
                .children(self.scrollbar(
                    "files-thumb",
                    self.files_scroll.0.borrow().base_handle.clone(),
                    cx,
                ))
                .into_any_element()
        };

        panel()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .when(!self.summary.rows.is_empty(), |d| d.child(metadata))
            .child(filter)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(header)
                    .child(table),
            )
    }

    /// A draggable thumb over the right edge of a scrolled area, if it overflows.
    fn scrollbar(
        &self,
        id: &'static str,
        handle: ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (top, height) = ui::scroll_thumb(&handle)?;
        Some(
            div()
                .id(id)
                .absolute()
                .top(top)
                .right(px(1.))
                .w(px(6.))
                .h(height)
                .rounded_full()
                .bg(rgb(theme::BORDER))
                .hover(|s| s.bg(rgb(theme::MUTED)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let grab = e.position.y - handle.bounds().top() - top;
                        this.scroll_drag = Some(ThumbDrag {
                            handle: handle.clone(),
                            grab,
                        });
                    }),
                ),
        )
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.filter.update(cx, |i, cx| i.set_text("", cx));
    }

    fn render_log(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.log_rows();
        let filtered = self.visible_log.is_some();
        // The list sizes its scroll width from one line. Bytes approximate the monospace width.
        let widest = (0..rows).max_by_key(|&row| self.log[self.log_index(row)].text.len());

        let filter = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(self.log_filter.clone())
            .child(
                chip("problems-only", "Warnings & errors", self.problems_only).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.problems_only = !this.problems_only;
                        this.refilter_log(cx);
                    }),
                ),
            )
            .when(filtered, |d| {
                d.child(
                    button("clear-log-filter", "Clear filter", ButtonStyle::Ghost, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.clear_log_filter(cx)),
                    ),
                )
            });

        let lines = if rows == 0 {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(rgb(theme::SUBTLE))
                .child("No lines match")
                .into_any_element()
        } else {
            uniform_list(
                "log",
                rows,
                cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                    range
                        .map(|row| {
                            let ix = this.log_index(row);
                            let line = &this.log[ix];
                            let color = match line.kind {
                                LineKind::Cmd => theme::ACCENT,
                                LineKind::Out => theme::TEXT,
                                LineKind::Warn => theme::WARN,
                                LineKind::Err => theme::ERR,
                            };
                            div()
                                .h(px(18.))
                                .flex()
                                .gap_2()
                                .px_1()
                                .whitespace_nowrap()
                                .text_color(rgb(color))
                                .when(this.highlight == Some(ix), |d| d.bg(rgb(theme::HOVER)))
                                .child(line.text.clone())
                                .when(line.repeats > 1, |d| {
                                    d.child(
                                        div()
                                            .text_color(rgb(theme::MUTED))
                                            .child(format!("×{}", line.repeats)),
                                    )
                                })
                        })
                        .collect()
                }),
            )
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(widest)
            .track_scroll(&self.log_scroll)
            .size_full()
            .into_any_element()
        };

        panel()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(filter)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(ui::SMALL_TEXT))
                    .child(lines)
                    .children(self.scrollbar(
                        "log-thumb",
                        self.log_scroll.0.borrow().base_handle.clone(),
                        cx,
                    )),
            )
            .when(rows > 0 && !self.log_at_bottom(), |d| {
                d.child(
                    div().absolute().bottom(px(10.)).right(px(16.)).child(
                        button(
                            "jump-latest",
                            "Jump to latest ↓",
                            ButtonStyle::Secondary,
                            true,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.jump_to_latest();
                                cx.notify();
                            },
                        )),
                    ),
                )
            })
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

        let (error, open) = match &self.status {
            Status::Finished {
                outcome,
                out,
                has_output,
                first_error,
                ..
            } => {
                let ok = matches!(outcome, Outcome::Ok);
                let error = first_error.filter(|_| !ok);
                let open = out.clone().filter(|_| ok || *has_output).map(|out| {
                    let label = if ok {
                        "Open folder"
                    } else {
                        "Open partial output"
                    };
                    (out, label)
                });
                (error, open)
            }
            _ => (None, None),
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .min_h(px(32.))
            .px_4()
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::PANEL))
            .text_size(px(ui::SMALL_TEXT))
            .child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(color)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(div().flex_none().text_color(rgb(theme::SUBTLE)).child(text))
                    .when_some(self.notice.clone(), |d, notice| {
                        d.child(
                            div()
                                .min_w_0()
                                .map(ui::single_line)
                                .text_color(rgb(theme::WARN))
                                .child(notice),
                        )
                    })
                    .when_some(error, |d, ix| {
                        d.child(
                            div()
                                .id("first-error")
                                .min_w_0()
                                .map(ui::single_line)
                                .text_color(rgb(theme::ERR))
                                .tooltip(tooltip(self.log[ix].text.clone()))
                                .child(self.log[ix].text.clone()),
                        )
                    }),
            )
            .when_some(error, |d, ix| {
                d.child(
                    button("show-error", "Show in log", ButtonStyle::Ghost, true).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.show_log_line(ix, cx)),
                    ),
                )
            })
            .when_some(open, |d, (out, label)| {
                d.child(
                    div()
                        .id("out-name")
                        .min_w_0()
                        .max_w(px(220.))
                        .map(ui::single_line)
                        .text_color(rgb(theme::MUTED))
                        .tooltip(tooltip(out.display().to_string()))
                        .child(file_name(&out)),
                )
                .child(
                    button("open-out", label, ButtonStyle::Ghost, true)
                        .on_click(move |_, _, cx| cx.open_with_system(&out)),
                )
            })
    }
}

/// Dims the partition prefix (e.g. `secure:/`) and truncates only the name.
fn path_cell(path: &str) -> impl IntoElement {
    let (prefix, name) = match path.rfind('/') {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    };
    div()
        .id(SharedString::from(format!("path:{path}")))
        .flex()
        .flex_1()
        .min_w_0()
        .font_family(theme::MONO_FONT)
        .text_size(px(ui::SMALL_TEXT))
        .tooltip(tooltip(path.to_string()))
        .child(
            div()
                .flex_none()
                .text_color(rgb(theme::MUTED))
                .child(prefix.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .map(ui::single_line)
                .child(name.to_string()),
        )
}

fn panel() -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .rounded(px(ui::PANEL_RADIUS))
        .bg(rgb(theme::PANEL))
        .border_1()
        .border_color(rgb(theme::BORDER))
}

impl Focusable for HactoolGui {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HactoolGui {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.compact = window.viewport_size().height < px(COMPACT_HEIGHT);
        let title: SharedString = match &self.file {
            Some(file) => format!("{} — hactool", file.name).into(),
            None => "hactool".into(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        // "Jump to latest" depends on the scroll position; refresh once a pending scroll lands.
        if self.log_scroll.0.borrow().deferred_scroll_to_item.is_some() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let keys_hint = self.keys_hint(&self.keys.read(cx).text());
        let out_text = self.out.read(cx).text();
        let occupied = self
            .occupied
            .as_ref()
            .filter(|o| o.path == Path::new(&out_text))
            .map(|o| self.render_occupied(o, cx).into_any_element());

        div()
            .key_context("HactoolGui")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenFile, _, cx| this.browse_file(cx)))
            .on_action(cx.listener(|this, _: &RunInspect, _, cx| this.run(false, cx)))
            .on_action(cx.listener(|this, _: &RunExtract, _, cx| this.run(true, cx)))
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.stop(cx)))
            .on_action(cx.listener(|this, _: &ClearLog, _, cx| this.clear_log(cx)))
            .on_action(cx.listener(|this, _: &PastePath, _, cx| this.paste_path(cx)))
            .on_action(cx.listener(|this, _: &FocusFilter, window, cx| {
                let input = match this.view {
                    View::Summary if !this.summary.files.is_empty() => &this.filter,
                    View::Log if !this.log.is_empty() => &this.log_filter,
                    _ => return,
                };
                window.focus(&input.focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| {
                ui::set_keyboard_focus(true);
                window.focus_next(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &FocusPrev, window, cx| {
                ui::set_keyboard_focus(true);
                window.focus_prev(cx);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(drag) = &this.scroll_drag else {
                    return;
                };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.scroll_drag = None;
                    return;
                }
                ui::drag_thumb(
                    &drag.handle,
                    e.position.y - drag.handle.bounds().top() - drag.grab,
                );
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.scroll_drag = None),
            )
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if ui::set_keyboard_focus(false) {
                    cx.notify();
                }
            }))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(rgb(theme::DROP_TARGET)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let paths = paths.paths();
                let path = paths.iter().find(|p| p.is_file()).or(paths.first());
                if let Some(path) = path {
                    this.open_path(path, cx);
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
                    .gap(px(if self.compact { 8. } else { 12. }))
                    .p(px(if self.compact { 12. } else { 16. }))
                    .child(self.render_file_card(cx))
                    .child(self.render_field_row(
                        "Output",
                        &self.out,
                        None,
                        |this, cx| this.browse_into(this.out.clone(), true, cx),
                        cx,
                    ))
                    .children(occupied)
                    .child(self.render_field_row(
                        "Keys",
                        &self.keys,
                        keys_hint,
                        |this, cx| this.browse_into(this.keys.clone(), false, cx),
                        cx,
                    ))
                    .child(self.render_toolbar(cx))
                    .when(self.show_options, |d| d.child(self.render_options(cx)))
                    .child(self.render_results(cx)),
            )
            .child(self.render_status(cx))
    }
}
