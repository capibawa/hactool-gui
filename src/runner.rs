use std::borrow::Cow;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gpui::SharedString;

use crate::filetype::FileType;

pub const HACTOOL_FLAG: &str = "--hactool";

#[derive(Clone, Copy, PartialEq)]
pub enum LineKind {
    Cmd,
    Out,
    Warn,
    Err,
}

pub struct LogLine {
    pub text: SharedString,
    pub kind: LineKind,
    /// How many consecutive identical lines this one stands for.
    pub repeats: usize,
}

impl LogLine {
    pub fn new(kind: LineKind, text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            kind,
            repeats: 1,
        }
    }

    /// The text as copied, with the repeat count.
    pub fn copy_text(&self) -> String {
        match self.repeats {
            1 => self.text.to_string(),
            n => format!("{} (×{n})", self.text),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Flags {
    pub raw: bool,
    pub verify: bool,
    pub dev: bool,
    pub listromfs: bool,
}

pub struct Request<'a> {
    pub file: &'a Path,
    pub keys: &'a str,
    pub out: Option<&'a Path>,
    /// Resolved from auto; `None` leaves hactool to assume NCA.
    pub intype: Option<FileType>,
    pub titlekey: &'a str,
    pub flags: Flags,
}

/// `path` spelled so Windows lifts its 260-character limit for hactool; unchanged elsewhere.
fn verbatim(path: &Path) -> String {
    let text = path.display().to_string();
    if !cfg!(windows)
        || !path.is_absolute()
        || text.starts_with(r"\\?\")
        || text.starts_with(r"\\.\")
    {
        return text;
    }
    match text.strip_prefix(r"\\") {
        Some(unc) => format!(r"\\?\UNC\{unc}"),
        None => format!(r"\\?\{text}"),
    }
}

/// Undoes `verbatim` in text shown to the user.
fn unverbatim(text: &str) -> Cow<'_, str> {
    if cfg!(windows) && text.contains(r"\\?\") {
        text.replace(r"\\?\UNC\", r"\\").replace(r"\\?\", "").into()
    } else {
        text.into()
    }
}

pub fn build_args(req: &Request) -> Vec<String> {
    let mut args = vec![if req.out.is_some() { "-x" } else { "-i" }.to_string()];
    args.push("--suppresskeys".into());
    if !req.keys.is_empty() {
        args.push(format!("--keyset={}", verbatim(Path::new(req.keys))));
    }
    if let Some(ty) = req.intype {
        args.push(format!("--intype={}", ty.name()));
    }
    if !req.titlekey.is_empty() {
        args.push(format!("--titlekey={}", req.titlekey));
    }
    for (on, flag) in [
        (req.flags.raw, "-r"),
        (req.flags.verify, "-y"),
        (req.flags.dev, "-d"),
        (req.flags.listromfs, "--listromfs"),
    ] {
        if on {
            args.push(flag.into());
        }
    }

    if let Some(out) = req.out {
        let stem = req
            .file
            .file_stem()
            .map_or("out".into(), |s| s.to_string_lossy());
        let opt = |name: &str, path: PathBuf| format!("--{name}={}", verbatim(&path));
        match req.intype {
            Some(FileType::Nca) => {
                args.push(opt("exefsdir", out.join("exefs")));
                args.push(opt("romfsdir", out.join("romfs")));
            }
            Some(FileType::Npdm) => args.push(opt("json", out.join(format!("{stem}.json")))),
            Some(FileType::Kip1) => {
                args.push(opt("json", out.join(format!("{stem}.json"))));
                args.push(opt("uncompressed", out.join(format!("{stem}.kip1"))));
            }
            Some(FileType::Nso0) => args.push(opt("uncompressed", out.join(format!("{stem}.nso")))),
            Some(FileType::Nax0) => args.push(opt("plaintext", out.join(format!("{stem}.dec")))),
            Some(FileType::Keygen) => {}
            _ => args.push(opt("outdir", out.to_path_buf())),
        }
    }

    // Last: our getopt doesn't permute.
    args.push(verbatim(req.file));
    args
}

pub fn display_command(args: &[String]) -> String {
    let quoted: Vec<String> = args
        .iter()
        .map(|a| {
            let a = unverbatim(a);
            if a.starts_with("--titlekey=") {
                "--titlekey=[redacted]".into()
            } else if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.into_owned()
            }
        })
        .collect();
    format!("hactool {}", quoted.join(" "))
}

pub struct Job {
    child: Child,
    lines: Arc<Mutex<Vec<LogLine>>>,
    closed_streams: Arc<AtomicUsize>,
}

impl Job {
    pub fn spawn(args: &[String]) -> io::Result<Job> {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg(HACTOOL_FLAG)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn()?;
        let lines: Arc<Mutex<Vec<LogLine>>> = Default::default();
        let closed_streams = Arc::new(AtomicUsize::new(0));
        let keyset_given = args.iter().any(|a| a.starts_with("--keyset="));
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        pump(stdout, false, keyset_given, &lines, &closed_streams);
        pump(stderr, true, keyset_given, &lines, &closed_streams);
        Ok(Job {
            child,
            lines,
            closed_streams,
        })
    }

    pub fn take_lines(&self) -> Vec<LogLine> {
        std::mem::take(&mut *self.lines.lock().unwrap())
    }

    /// Exit status, once all output has been read.
    pub fn try_finish(&mut self) -> Option<io::Result<ExitStatus>> {
        if self.closed_streams.load(Ordering::SeqCst) < 2 {
            return None;
        }
        Some(self.child.wait())
    }

    pub fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Nowhere to report a failure; the child exits with the app anyway.
        let _ = self.kill();
    }
}

pub fn first_error(lines: &[LogLine]) -> Option<usize> {
    lines.iter().position(|l| l.kind == LineKind::Err)
}

fn diagnostic(line: &str) -> &str {
    if line.starts_with("[WARN]: Invalid title.keys content:") {
        "[WARN]: Invalid entry in title.keys"
    } else if line.starts_with("[WARN]: Failed to match key ") {
        "[WARN]: Unrecognized key in keyset"
    } else if line.starts_with("Key (") && line.ends_with(" hex digits!") {
        "Invalid hexadecimal key in keyset or arguments"
    } else {
        line
    }
}

fn pump(
    r: impl Read + Send + 'static,
    stderr: bool,
    keyset_given: bool,
    lines: &Arc<Mutex<Vec<LogLine>>>,
    closed: &Arc<AtomicUsize>,
) {
    let (lines, closed) = (lines.clone(), closed.clone());
    std::thread::spawn(move || {
        let mut reader = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    let text = format!("Couldn't read hactool's output: {e}");
                    lines
                        .lock()
                        .unwrap()
                        .push(LogLine::new(LineKind::Err, text));
                    break;
                }
            }
            let line = String::from_utf8_lossy(&buf);
            let text = diagnostic(&unverbatim(line.trim_end())).to_string();
            buf.clear();
            // hactool warns about ~/.switch/prod.keys even when --keyset was given.
            if keyset_given
                && text.starts_with("[WARN] ")
                && text.ends_with(".keys does not exist.")
            {
                continue;
            }
            let kind = if text.contains("[WARN]") {
                LineKind::Warn
            } else if stderr || text.starts_with("Error:") {
                LineKind::Err
            } else {
                LineKind::Out
            };
            lines.lock().unwrap().push(LogLine::new(kind, text));
        }
        closed.fetch_add(1, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_key_only_reaches_the_child() {
        let key = "abcdef0123456789abcdef0123456789";
        let args = build_args(&Request {
            file: Path::new("example.nca"),
            keys: "",
            out: None,
            intype: None,
            titlekey: key,
            flags: Flags::default(),
        });
        assert!(args.contains(&format!("--titlekey={key}")));
        assert!(args.iter().any(|arg| arg == "--suppresskeys"));
        let display = display_command(&args);
        assert!(display.contains("--titlekey=[redacted]"));
        assert!(!display.contains(key));
        let warning = format!("[WARN]: Invalid title.keys content: dummy, (value {key})");
        assert!(!diagnostic(&warning).contains(key));
    }

    #[cfg(windows)]
    #[test]
    fn passes_windows_paths_verbatim_but_shows_them_plain() {
        let args = build_args(&Request {
            file: Path::new(r"C:\games\x.nsp"),
            keys: r"C:\keys\prod.keys",
            out: Some(Path::new(r"C:\games\x_out")),
            intype: Some(FileType::Pfs0),
            titlekey: "",
            flags: Flags::default(),
        });
        assert!(args.contains(&r"--keyset=\\?\C:\keys\prod.keys".to_string()));
        assert!(args.contains(&r"--outdir=\\?\C:\games\x_out".to_string()));
        assert_eq!(args.last().unwrap(), r"\\?\C:\games\x.nsp");
        assert!(!display_command(&args).contains(r"\\?\"));
        assert_eq!(
            verbatim(Path::new(r"\\server\share\x")),
            r"\\?\UNC\server\share\x"
        );
        assert_eq!(
            unverbatim(r"Saving a to \\?\UNC\server\share\x..."),
            r"Saving a to \\server\share\x..."
        );
    }
}
