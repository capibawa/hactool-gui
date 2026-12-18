mod form;
mod results;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    Along, App, Axis, ClickEvent, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle,
    Focusable, FontWeight, KeyBinding, ListHorizontalSizingBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathPromptOptions, Pixels, ScrollHandle, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px, relative, rgb,
    transparent_black, uniform_list,
};

use crate::archive;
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
        FocusFilter,
        CopyLine,
        PageUp,
        PageDown,
        ScrollTop,
        ScrollBottom
    ]
);

/// Window height below which the layout tightens.
const COMPACT_HEIGHT: f32 = 560.;
/// The results area keeps this much; the options panel scrolls instead.
const RESULTS_MIN_H: f32 = 120.;

/// Shown after one Esc during an extraction; a second Esc while it shows stops.
const CONFIRM_STOP: &str = "Press Esc again to stop extracting. Files written so far are kept.";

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
        // Text fields bind these too, and theirs win while one is focused.
        KeyBinding::new(secondary!("c"), CopyLine, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("home", ScrollTop, ctx),
        KeyBinding::new("end", ScrollBottom, ctx),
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
    /// Files saved so far, by hactool's "Saving" lines.
    saved: u64,
    /// Files the extraction will save, when the archive's header says.
    total: Option<u64>,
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
    /// The scrollbar's element id, so it stays wide while dragged.
    id: &'static str,
    handle: ScrollHandle,
    axis: Axis,
    /// Where the pointer grabbed the thumb, from its start.
    grab: Pixels,
}

struct Notice {
    text: SharedString,
    /// Errors stay until dismissed; other notices fade.
    error: bool,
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
    options_scroll: ScrollHandle,
    scroll_drag: Option<ThumbDrag>,
    /// Log line the user selected or jumped to.
    highlight: Option<usize>,
    /// Which copy button last succeeded, for feedback.
    copied: Option<SharedString>,
    /// Shown in the status bar.
    notice: Option<Notice>,
    compact: bool,
    /// What the window title was last set to.
    window_title: SharedString,
    status: Status,
    /// Validity of the keyset and title key fields.
    inputs: KeyInputs,
    /// The keyset path in the settings file, so only a change is written; `None` when that
    /// file couldn't be read or written, so it's left alone.
    saved_keys: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl HactoolGui {
    pub fn new(window: &mut Window, initial: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        theme::follow(window.appearance());
        let (saved_keys, settings_error) = match config::saved_keys() {
            Ok(saved) => (Some(saved.unwrap_or_default()), None),
            Err(e) => (None, Some(e)),
        };
        let keys = match saved_keys.as_deref() {
            Some(saved) if !saved.is_empty() => saved.to_string(),
            _ => config::default_keys(),
        };
        let keys = cx.new(|cx| TextInput::new(cx, "Path to prod.keys", keys));
        let out = cx.new(|cx| TextInput::new(cx, "Folder to extract to", ""));
        let titlekey = cx.new(|cx| TextInput::new(cx, "32 hex digits, for Rights ID titles", ""));
        let filter = cx.new(|cx| TextInput::new(cx, "Filter by name or extension, e.g. .nca", ""));
        let log_filter = cx.new(|cx| TextInput::new(cx, "Filter lines", ""));
        let subscriptions = vec![
            cx.observe(&keys, |this, _, cx| this.keys_changed(cx)),
            cx.observe(&titlekey, |this, _, cx| this.check_inputs(cx)),
            cx.observe(&out, |_, _, cx| cx.notify()),
            cx.observe(&filter, |this, _, cx| this.refilter(cx)),
            cx.observe(&log_filter, |this, _, cx| this.refilter_log(cx)),
            // The system's light or dark mode, as it changes.
            cx.observe_window_appearance(window, |_, window, _| {
                if theme::follow(window.appearance()) {
                    window.refresh();
                }
            }),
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
            options_scroll: ScrollHandle::new(),
            scroll_drag: None,
            highlight: None,
            copied: None,
            notice: None,
            compact: false,
            window_title: "hactool".into(),
            status: Status::Idle,
            inputs: KeyInputs::default(),
            saved_keys,
            _subscriptions: subscriptions,
        };
        this.check_inputs(cx);
        if let Some(e) = settings_error {
            this.show_error(format!("Couldn't read saved settings: {e}"), cx);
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

    /// Remembers the keyset once it names a file, or is cleared; a half-typed path isn't.
    fn keys_changed(&mut self, cx: &mut Context<Self>) {
        self.check_inputs(cx);
        let keys = self.keys.read(cx).text();
        let Some(saved) = &self.saved_keys else {
            return;
        };
        if keys == *saved || self.inputs.missing_keyset {
            return;
        }
        match config::save_keys(&keys) {
            Ok(()) => self.saved_keys = Some(keys),
            Err(e) => {
                self.saved_keys = None;
                self.show_error(format!("Couldn't save the keyset path: {e}"), cx);
            }
        }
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
        // A hidden selection would be copied unseen.
        if let (Some(ix), Some(visible)) = (self.highlight, &self.visible_log)
            && visible.binary_search(&ix).is_err()
        {
            self.highlight = None;
        }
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

    /// Refuses to change the file mid-run, which would put the old run's results under it.
    fn busy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.running() {
            self.show_notice("Stop hactool before changing the file", cx);
        }
        self.running()
    }

    /// Returns whether the file was opened.
    fn set_file(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        if self.busy(cx) {
            return false;
        }
        self.occupied = None;
        if self.notice.as_ref().is_some_and(|n| !n.error) {
            self.notice = None;
        }
        self.reset_results(cx);
        self.status = Status::Idle;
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
        true
    }

    fn clear_file(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        self.occupied = None;
        self.file = None;
        self.intype = None;
        if self.auto_out.take() == Some(self.out.read(cx).text()) {
            self.out.update(cx, |i, cx| i.set_text("", cx));
        }
        self.forget_ticket(cx);
        self.reset_results(cx);
        self.status = Status::Idle;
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
            many => {
                self.ticket = TicketNote::Ambiguous(many.len());
                // Its hint is in the options panel.
                self.show_options = true;
            }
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
        if !matches!(self.ticket, TicketNote::Found { .. }) {
            self.show_options = true;
        }
        cx.notify();
    }

    /// Asks for a file, or a folder when `directory`; `ok_label` names what the pick is for.
    fn pick_path(
        &self,
        directory: bool,
        ok_label: &'static str,
        on_pick: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: Some(ok_label.into()),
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
                Ok(Err(e)) => this.show_error(format!("Couldn't open the file dialog: {e}"), cx),
                Err(_) => this.show_error("The file dialog closed unexpectedly", cx),
            });
        })
        .detach();
    }

    fn browse_file(&mut self, cx: &mut Context<Self>) {
        if !self.busy(cx) {
            self.pick_path(
                false,
                "Open",
                |this, path, cx| {
                    this.set_file(&path, cx);
                },
                cx,
            );
        }
    }

    fn browse_into(
        &mut self,
        input: Entity<TextInput>,
        directory: bool,
        ok_label: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.pick_path(
            directory,
            ok_label,
            move |_, path, cx| input.update(cx, |i, cx| i.set_text(path.display().to_string(), cx)),
            cx,
        );
    }

    /// Why Inspect, or Extract when `extract`, can't start now.
    fn blocker(&self, extract: bool, cx: &App) -> Option<&'static str> {
        if self.file.is_none() {
            Some("Open a file first")
        } else if self.running() {
            Some("hactool is already running")
        } else if extract && self.resolved_type().is_some_and(|t| !t.extracts()) {
            Some("BOOT0 has nothing to extract; Inspect shows the keys derived from it")
        } else if !self.inputs.allows(self.resolved_type(), extract) {
            Some(if self.inputs.missing_keyset {
                "The keyset file wasn't found"
            } else {
                "The title key under Options isn't valid"
            })
        } else if extract && self.out.read(cx).text().is_empty() {
            Some("Choose an output folder")
        } else {
            None
        }
    }

    fn can_run(&self, extract: bool, cx: &App) -> bool {
        self.blocker(extract, cx).is_none()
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
                    if matches!(destination, Destination::Sibling) {
                        // So the field names where the files went, and the next run checks it.
                        let shown = prepared.path.display().to_string();
                        if self.auto_out.as_ref() == Some(&requested.display().to_string()) {
                            self.auto_out = Some(shown.clone());
                        }
                        self.out.update(cx, |i, cx| i.set_text(shown, cx));
                    }
                    out = Some(prepared.path);
                    created_out = prepared.created;
                }
                Ok(None) => {
                    // Extract again while the choice is up would otherwise change nothing.
                    if self.occupied.as_ref().is_some_and(|o| o.path == requested) {
                        self.show_notice(
                            format!(
                                "{} isn't empty; choose an option beside it, or Cancel",
                                file_name(&requested)
                            ),
                            cx,
                        );
                    }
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
                        format!("Couldn't prepare {}: {e}", requested.display()),
                        cx,
                    );
                    self.status = Status::failed(&self.log);
                    return;
                }
            }
        }
        self.occupied = None;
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

        let job = match Job::spawn(&args) {
            Ok(job) => job,
            Err(e) => {
                self.push(LineKind::Err, format!("Couldn't start hactool: {e}"), cx);
                self.status = Status::failed(&self.log);
                return;
            }
        };
        let total = out
            .is_some()
            .then(|| intype.and_then(|ty| archive::file_count(&file, ty)))
            .flatten();
        self.status = Status::Running(ActiveJob {
            job,
            start: Instant::now(),
            out,
            created_out,
            stopping: false,
            saved: 0,
            total,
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
        active.saved += lines
            .iter()
            .filter(|l| l.kind == LineKind::Out && l.text.starts_with("Saving "))
            .count() as u64;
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
        self.dismiss_notice(CONFIRM_STOP);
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
        let max = handle.max_offset().y;
        // A wheel moves the offset at once, even past the ends; layout clamps it only after
        // render. A log with nothing to scroll is always at its end.
        max <= px(0.) || handle.offset().y + max <= px(1.)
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

    /// Esc stops at once, except an extraction, which asks for a second press first.
    fn stop_from_keyboard(&mut self, cx: &mut Context<Self>) {
        let Status::Running(active) = &self.status else {
            return;
        };
        let confirmed = self
            .notice
            .as_ref()
            .is_some_and(|n| n.text.as_ref() == CONFIRM_STOP);
        if active.out.is_some() && !active.stopping && !confirmed {
            self.show_notice(CONFIRM_STOP, cx);
        } else {
            self.stop(cx);
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.dismiss_notice(CONFIRM_STOP);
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

    /// The selected log line, while the log is shown.
    fn selected_line(&self) -> Option<&LogLine> {
        self.highlight
            .filter(|_| self.view == View::Log)
            .map(|ix| &self.log[ix])
    }

    fn copy_line(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_line().map(LogLine::copy_text) {
            self.copy("view", text, cx);
        }
    }

    fn copy_view(&mut self, cx: &mut Context<Self>) {
        if self.selected_line().is_some() {
            return self.copy_line(cx);
        }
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
        let text = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .unwrap_or_default();
        // Explorer's "Copy as path" puts each in quotes, one per line.
        let paths: Vec<PathBuf> = text
            .lines()
            .map(|line| line.trim().trim_matches('"'))
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            self.show_notice("The clipboard has no path to open", cx);
        } else {
            self.open_paths(&paths, cx);
        }
    }

    /// Opens the first file of `paths`, saying when others were skipped: one file is open at a
    /// time.
    fn open_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some(path) = paths.iter().find(|p| p.is_file()).or(paths.first()) else {
            return;
        };
        if self.open_path(path, cx) && paths.len() > 1 {
            self.show_notice(
                format!(
                    "Opened {} and skipped {}",
                    file_name(path),
                    ui::count(paths.len() as u64 - 1, "other item")
                ),
                cx,
            );
        }
    }

    /// Opens `path` if it's a file, else says why not. Returns whether it opened.
    fn open_path(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        if path.is_file() {
            return self.set_file(path, cx);
        }
        if path.is_dir() {
            self.show_notice("That's a folder; open a file inside it", cx);
        } else {
            let name = ellipsize(&path.display().to_string(), 60);
            self.show_notice(format!("No file at {name}"), cx);
        }
        false
    }

    /// A passing message, such as why a paste was ignored.
    fn show_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.notice = Some(Notice {
            text: text.clone(),
            error: false,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice.as_ref().is_some_and(|n| n.text == text) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A failure the user should read, kept until dismissed.
    fn show_error(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: true,
        });
        cx.notify();
    }

    fn dismiss_notice(&mut self, text: &str) {
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.text.as_ref() == text)
        {
            self.notice = None;
        }
    }

    /// The list the scroll keys move.
    fn results_scroll(&self) -> Option<ScrollHandle> {
        if self.log.is_empty() {
            return None;
        }
        let list = match self.view {
            View::Log => &self.log_scroll,
            View::Summary if !self.summary.files.is_empty() => &self.files_scroll,
            View::Summary => &self.rows_scroll,
        };
        Some(list.0.borrow().base_handle.clone())
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.filter.update(cx, |i, cx| i.set_text("", cx));
    }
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
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.stop_from_keyboard(cx)))
            .on_action(cx.listener(|this, _: &CopyLine, _, cx| this.copy_line(cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| {
                this.results_scroll().inspect(|h| ui::scroll_pages(h, -0.9));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| {
                this.results_scroll().inspect(|h| ui::scroll_pages(h, 0.9));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ScrollTop, _, cx| {
                this.results_scroll()
                    .inspect(|h| ui::scroll_to_edge(h, false));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ScrollBottom, _, cx| {
                this.results_scroll()
                    .inspect(|h| ui::scroll_to_edge(h, true));
                cx.notify();
            }))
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
                    cx.notify();
                    return;
                }
                let axis = drag.axis;
                ui::drag_thumb(
                    &drag.handle,
                    axis,
                    e.position.along(axis) - drag.handle.bounds().origin.along(axis) - drag.grab,
                );
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scroll_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if ui::set_keyboard_focus(false) {
                    cx.notify();
                }
            }))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(rgb(theme::colors().drop_target)))
            .on_drop(
                cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    this.open_paths(paths.paths(), cx)
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::colors().bg))
            .text_color(rgb(theme::colors().text))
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
                        "Browse",
                        |this, cx| this.browse_into(this.out.clone(), true, "Extract here", cx),
                        cx,
                    ))
                    .children(occupied)
                    .child(self.render_field_row(
                        "Keyset",
                        &self.keys,
                        keys_hint,
                        "Browse",
                        |this, cx| this.browse_into(this.keys.clone(), false, "Use keyset", cx),
                        cx,
                    ))
                    .child(self.render_toolbar(cx))
                    .when(self.show_options, |d| d.child(self.render_options(cx)))
                    .child(self.render_results(cx)),
            )
            .child(self.render_status(cx))
    }
}
