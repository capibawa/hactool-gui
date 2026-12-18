use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gpui::SharedString;

pub const HACTOOL_FLAG: &str = "--hactool";

pub const TYPES: &[&str] = &[
    "auto", "nca", "xci", "pfs0", "romfs", "hfs0", "npdm", "pk11", "pk21", "ini1", "kip1", "nso0",
    "nax0", "save", "keygen",
];

pub fn guess_type(path: &Path) -> usize {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let name = match ext.as_str() {
        "nsp" => "pfs0",
        "kip" => "kip1",
        "nso" => "nso0",
        "ini" => "ini1",
        e => e,
    };
    TYPES.iter().position(|t| *t == name).unwrap_or(0)
}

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
    pub intype: usize,
    pub titlekey: &'a str,
    pub flags: Flags,
}

pub fn build_args(req: &Request) -> Vec<String> {
    let mut args = vec![if req.out.is_some() { "-x" } else { "-i" }.to_string()];
    args.push("--suppresskeys".into());
    if !req.keys.is_empty() {
        args.push(format!("--keyset={}", req.keys));
    }
    if req.intype != 0 {
        args.push(format!("--intype={}", TYPES[req.intype]));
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
        let opt = |name: &str, path: PathBuf| format!("--{name}={}", path.display());
        let ty = match req.intype {
            0 => guess_type(req.file),
            t => t,
        };
        match TYPES[ty] {
            "nca" => {
                args.push(opt("exefsdir", out.join("exefs")));
                args.push(opt("romfsdir", out.join("romfs")));
            }
            "npdm" => args.push(opt("json", out.join(format!("{stem}.json")))),
            "kip1" => {
                args.push(opt("json", out.join(format!("{stem}.json"))));
                args.push(opt("uncompressed", out.join(format!("{stem}.kip1"))));
            }
            "nso0" => args.push(opt("uncompressed", out.join(format!("{stem}.nso")))),
            "nax0" => args.push(opt("plaintext", out.join(format!("{stem}.dec")))),
            "keygen" => {}
            _ => args.push(opt("outdir", out.to_path_buf())),
        }
    }

    // Last: our getopt doesn't permute.
    args.push(req.file.display().to_string());
    args
}

pub fn display_command(args: &[String]) -> String {
    let quoted: Vec<String> = args
        .iter()
        .map(|a| {
            if a.starts_with("--titlekey=") {
                "--titlekey=[redacted]".into()
            } else if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.clone()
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
    pub fn spawn(args: &[String], cwd: Option<&Path>) -> io::Result<Job> {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg(HACTOOL_FLAG)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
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

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.kill();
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
        while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            let text = diagnostic(String::from_utf8_lossy(&buf).trim_end()).to_string();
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
            lines.lock().unwrap().push(LogLine {
                text: text.into(),
                kind,
            });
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
            intype: 0,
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
}
