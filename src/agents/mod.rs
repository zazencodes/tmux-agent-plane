//! Agent adapters own their published signals and interactive launch syntax.
pub mod agy;
pub mod claude;
pub mod codex;
pub mod devin;
pub mod fx;
pub mod grok;
pub mod opencode;
pub mod pi;

use crate::index::State;
use crate::tmux::Pane;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawState {
    Working,
    Blocked,
    Idle,
}
impl From<RawState> for State {
    fn from(state: RawState) -> Self {
        match state {
            RawState::Working => Self::Working,
            RawState::Blocked => Self::Blocked,
            RawState::Idle => Self::Idle,
        }
    }
}

pub struct Observation {
    pub pane_id: String,
    /// The agent's own process. Parent links are bound to it, so they end with the agent.
    pub pid: i32,
    pub state: RawState,
    pub detail: Option<String>,
    pub title: String,
    pub session_id: Option<String>,
    pub preserve_title: bool,
    /// Monotonic completed turns within completion_epoch, when available.
    pub completed_turns: Option<u64>,
    /// Stable publisher lifetime for the monotonic completion counter.
    pub completion_epoch: Option<String>,
}

/// An interactive agent command line: `args` holds the agent arguments and then the task.
#[derive(Debug)]
pub struct Launch {
    pub command: &'static str,
    pub args: Vec<String>,
}
pub struct Adapter {
    pub scan: fn(&ScanContext<'_>) -> Result<Vec<Observation>>,
    /// Builds the command from an optional task and verbatim agent arguments.
    pub launch: fn(Option<&str>, &[String]) -> Result<Launch>,
    /// Reopens a recorded conversation by its published session id.
    pub resume: fn(&str) -> Launch,
}
pub struct ScanContext<'a> {
    pub panes: &'a [Pane],
    pub processes: &'a ProcessTable,
}

#[derive(Debug)]
pub struct Process {
    pub pid: i32,
    pub parent: i32,
    /// BSD executable path on macOS; kernel comm name on Linux.
    pub executable: String,
    /// Published command line, flattened without shell parsing. Empty when it cannot be read:
    /// a kernel thread, another user's process, or one that is exiting.
    pub argv: String,
}
/// Live processes only. An exited process awaiting its parent's wait has lost its command line.
pub struct ProcessTable {
    pub processes: HashMap<i32, Process>,
}
impl ProcessTable {
    pub fn load() -> Result<Self> {
        #[cfg(target_os = "linux")]
        {
            Self::load_proc(std::path::Path::new("/proc"))
        }
        #[cfg(target_os = "macos")]
        {
            Self::load_bsd_ps()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        bail!("process snapshots require macOS or Linux")
    }
    #[cfg(target_os = "macos")]
    fn load_bsd_ps() -> Result<Self> {
        // BSD ps pads comm to this header's width, preserving paths containing spaces.
        // procps does not: Linux reads /proc and never uses this layout. An exec path is at
        // most 1023 bytes, and ps escapes each control byte in it as up to 4 characters
        // (a tab prints as \011), so 4096 columns always hold it.
        let exe_header = "E".repeat(4096);
        let format = format!("pid=PID,ppid=PPID,stat=STAT,comm={exe_header},args=ARGV");
        let out = Command::new("ps")
            .args(["-A", "-ww", "-o", &format])
            .output()
            .context("failed to execute ps")?;
        if !out.status.success() {
            bail!("ps failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Self::parse_bsd_ps(&String::from_utf8(out.stdout).context("ps output is not UTF-8")?)
    }
    #[cfg(target_os = "macos")]
    fn parse_bsd_ps(output: &str) -> Result<Self> {
        let mut lines = output.lines();
        let header = lines.next().context("ps output has no header")?;
        let exe = header.find("EEE").context("ps executable header missing")?;
        let argv = header.find("ARGV").context("ps argument header missing")?;
        let mut processes = HashMap::new();
        for line in lines {
            let ids = line
                .get(..exe)
                .context("short ps row")?
                .split_whitespace()
                .collect::<Vec<_>>();
            if ids.len() != 3 {
                bail!("invalid ps identity columns");
            }
            // Z is a zombie; the E flag means the process is exiting.
            if ids[2].starts_with('Z') || ids[2].contains('E') {
                continue;
            }
            let executable = line
                .get(exe..argv)
                .context("short ps executable column")?
                .trim_end()
                .to_string();
            if executable.len() >= argv - exe - 1 {
                bail!("ps executable column truncated");
            }
            // BSD ps prints "(comm)" when it cannot read the arguments, in any process state.
            let args = line.get(argv..).unwrap_or("");
            let unreadable = args.starts_with('(') && args.ends_with(')');
            let process = Process {
                pid: ids[0].parse()?,
                parent: ids[1].parse()?,
                executable,
                argv: if unreadable { "" } else { args }.to_string(),
            };
            processes.insert(process.pid, process);
        }
        Ok(Self { processes })
    }
    #[cfg(target_os = "linux")]
    fn load_proc(root: &std::path::Path) -> Result<Self> {
        let mut processes = HashMap::new();
        for entry in std::fs::read_dir(root).context("listing proc process records")? {
            let entry = entry.context("reading proc process entry")?;
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<i32>().ok())
                .filter(|pid| *pid > 0)
            else {
                continue;
            };
            match read_proc_process(&entry.path(), pid) {
                Ok(Some(process)) => {
                    processes.insert(pid, process);
                }
                Ok(None) => {} // The process changed identity while its files were read.
                Err(error)
                    if error.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        e.kind() == std::io::ErrorKind::NotFound
                            || e.raw_os_error() == Some(libc::ESRCH)
                    }) => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("reading proc process {pid}"));
                }
            }
        }
        Ok(Self { processes })
    }
    pub fn descendants_named(&self, root: i32, name: &str) -> Vec<&Process> {
        self.processes
            .values()
            .filter(|p| {
                !p.argv.is_empty()
                    && p.executable.rsplit('/').next() == Some(name)
                    && self.is_descendant(p.pid, root)
            })
            .collect()
    }
    /// Whether a process named `name` sits between `pid` and `root`, exclusive of both.
    pub fn has_ancestor_named(&self, pid: i32, root: i32, name: &str) -> bool {
        let mut current = self.processes.get(&pid).map(|p| p.parent);
        for _ in 0..=self.processes.len() {
            let Some(id) = current else { return false };
            if id == root {
                return false;
            }
            let Some(process) = self.processes.get(&id) else {
                return false;
            };
            if process.executable.rsplit('/').next() == Some(name) {
                return true;
            }
            current = Some(process.parent);
        }
        false
    }
    pub fn is_descendant(&self, pid: i32, root: i32) -> bool {
        let mut current = pid;
        for _ in 0..=self.processes.len() {
            if current == root {
                return true;
            }
            let Some(process) = self.processes.get(&current) else {
                return false;
            };
            if process.parent == current {
                return false;
            }
            current = process.parent;
        }
        false
    }
}

/// Field 2 is parenthesized and may itself contain spaces, newlines and parentheses.
/// Fields after its final ')' are numeric except the single-character process state.
#[cfg(target_os = "linux")]
#[derive(PartialEq, Eq)]
struct ProcIdentity {
    pid: i32,
    parent: i32,
    name: String,
    started: u64,
    exited: bool,
}
#[cfg(target_os = "linux")]
fn parse_proc_stat(stat: &str, expected_pid: i32) -> Result<ProcIdentity> {
    let (pid, rest) = stat.split_once(" (").context("proc stat command missing")?;
    let (name, tail) = rest
        .rsplit_once(')')
        .context("proc stat command unterminated")?;
    let fields: Vec<_> = tail.split_whitespace().collect();
    let pid: i32 = pid.parse().context("invalid proc stat pid")?;
    if pid != expected_pid || fields.len() < 20 || fields[0].len() != 1 {
        bail!("invalid proc stat identity");
    }
    Ok(ProcIdentity {
        pid,
        parent: fields[1].parse().context("invalid proc stat parent")?,
        name: name.to_owned(),
        // starttime is field 22; the suffix starts at field 3 (state).
        started: fields[19].parse().context("invalid proc stat starttime")?,
        exited: matches!(fields[0], "Z" | "X" | "x"),
    })
}
#[cfg(target_os = "linux")]
fn read_proc_process(path: &std::path::Path, pid: i32) -> Result<Option<Process>> {
    let read_identity = || -> Result<ProcIdentity> {
        parse_proc_stat(
            &std::fs::read_to_string(path.join("stat")).context("reading proc stat")?,
            pid,
        )
    };
    let before = read_identity()?;
    let bytes = std::fs::read(path.join("cmdline")).context("reading proc cmdline")?;
    let after = read_identity()?;
    // Reject detected PID reuse, comm changes or reparenting between reads.
    // Command-line bytes may still change within one process lifetime, as with ps.
    if before != after || after.exited {
        return Ok(None);
    }
    let argv = std::str::from_utf8(&bytes)
        .context("proc cmdline is not UTF-8")?
        .trim_end_matches('\0')
        .replace('\0', " ");
    Ok(Some(Process {
        pid,
        parent: after.parent,
        executable: after.name,
        argv,
    }))
}
