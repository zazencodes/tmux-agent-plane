//! Pi's opt-in extension publishes atomic live status snapshots, never session history.
use super::{Launch, Observation, RawState, ScanContext};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;

/// The publisher refreshes each second. Expiry is an error, never an idle signal.
const STALE_AFTER_MS: u64 = 5_000;

pub fn launch(task: Option<&str>, agent_args: &[String]) -> Result<Launch> {
    let mut args = agent_args.to_vec();
    // End option parsing so tasks beginning with '-' remain interactive messages.
    args.extend(task.into_iter().flat_map(|s| ["--".into(), s.into()]));
    Ok(Launch {
        command: "pi",
        args,
    })
}

/// Pi reopens a session by id.
pub fn resume(session_id: &str) -> Launch {
    Launch {
        command: "pi",
        args: vec!["--session".into(), session_id.into()],
    }
}

pub fn scan(context: &ScanContext<'_>) -> Result<Vec<Observation>> {
    scan_directory(
        context,
        &crate::index::state_dir()?.join("pi"),
        crate::index::now_ms,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Status {
    version: u32,
    pid: i32,
    pane_id: String,
    session_id: String,
    completion_epoch: String,
    state: String,
    detail: Option<String>,
    title: String,
    completed_turns: u64,
    updated_at: u64,
}

fn scan_directory(
    context: &ScanContext<'_>,
    directory: &Path,
    now: impl Fn() -> u64,
) -> Result<Vec<Observation>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", directory.display())),
    };
    let mut observations = Vec::new();
    let mut occupied = HashSet::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let pid: i32 = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("Pi status filename is not UTF-8")?
            .parse()
            .with_context(|| format!("invalid Pi status filename {}", path.display()))?;
        // The filename lets us ignore even malformed files left by dead processes.
        if !context.processes.processes.contains_key(&pid) {
            continue;
        }
        let panes: Vec<_> = context
            .panes
            .iter()
            .filter(|p| context.processes.is_descendant(pid, p.pid))
            .collect();
        // A different tmux server can have the same pane ID. PID ancestry is authoritative.
        if panes.is_empty() {
            continue;
        }
        let process = &context.processes.processes[&pid];
        // An exiting process loses its command line before it leaves the process table.
        if process.argv.is_empty() {
            continue;
        }
        if process.argv.trim() != "pi" {
            bail!("live Pi status PID {pid} is not an interactive Pi process");
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let status: Status = serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid live Pi status {}", path.display()))?;
        if status.version != 1
            || status.pid != pid
            || status.session_id.is_empty()
            || status.completion_epoch.is_empty()
        {
            bail!("invalid live Pi identity/version in {}", path.display());
        }
        if panes.len() != 1 || panes[0].id != status.pane_id {
            bail!(
                "Pi PID {pid} does not uniquely match published pane {}",
                status.pane_id
            );
        }
        if !occupied.insert(status.pane_id.clone()) {
            bail!("multiple live Pi sessions in pane {}", status.pane_id);
        }
        let now = now();
        if status.updated_at > now || now - status.updated_at > STALE_AFTER_MS {
            bail!("stale or future live Pi status in {}", path.display());
        }
        let state = match status.state.as_str() {
            "working" => RawState::Working,
            "blocked" => RawState::Blocked,
            "idle" => RawState::Idle,
            other => bail!("unknown live Pi state {other:?} in {}", path.display()),
        };
        observations.push(Observation {
            pane_id: status.pane_id,
            pid,
            state,
            detail: status.detail,
            title: status.title,
            session_id: Some(status.session_id),
            completed_turns: Some(status.completed_turns),
            completion_epoch: Some(status.completion_epoch),
            preserve_title: false,
        });
    }
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{Process, ProcessTable};
    use crate::tmux::Pane;

    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const WORKING: &str = include_str!("../../tests/fixtures/pi/working.json");
    const BLOCKED: &str = include_str!("../../tests/fixtures/pi/blocked.json");
    const IDLE: &str = include_str!("../../tests/fixtures/pi/idle.json");

    struct Fixture {
        directory: PathBuf,
        panes: Vec<Pane>,
        processes: ProcessTable,
    }
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!(
                    "pi-fixture-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            std::fs::create_dir_all(&directory).unwrap();
            let pane = Pane {
                id: "%1".into(),
                pid: 100,
                session: "test".into(),
                session_id: "$1".into(),
                workspace: "main".into(),
                window: "@1".into(),
                window_index: 1,
                pane_index: 0,
                cwd: "/same/cwd".into(),
                title: "Ignored title".into(),
                active: false,
                viewed: false,
                sidebar: false,
                name: String::new(),
                parent: String::new(),
                orchestrator_role: String::new(),
                placed: false,
                task: false,
            };
            let process = Process {
                pid: 101,
                parent: 100,
                executable: "/usr/bin/node".into(),
                argv: "pi".into(),
            };
            Self {
                directory,
                panes: vec![pane],
                processes: ProcessTable {
                    processes: HashMap::from([(101, process)]),
                },
            }
        }
        fn write(&self, pid: i32, data: &str) {
            std::fs::write(self.directory.join(format!("{pid}.json")), data).unwrap();
        }
        fn scan(&self, now: u64) -> Result<Vec<Observation>> {
            scan_directory(
                &ScanContext {
                    panes: &self.panes,
                    processes: &self.processes,
                },
                &self.directory,
                || now,
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
    }

    #[test]
    fn published_states_and_durable_completion_count() {
        let f = Fixture::new();
        for (data, state, count) in [
            (WORKING, RawState::Working, 0),
            (BLOCKED, RawState::Blocked, 0),
            (IDLE, RawState::Idle, 2),
        ] {
            f.write(101, data);
            let observations = f.scan(10000).unwrap();
            assert_eq!(observations.len(), 1);
            let o = &observations[0];
            assert_eq!(o.state, state);
            assert_eq!(o.completed_turns, Some(count));
            assert_eq!(o.completion_epoch.as_deref(), Some("101-instance"));
            assert_eq!(o.session_id.as_deref(), Some("native-session"));
            assert_eq!(o.title, "Review parser");
            assert_eq!(
                o.detail.as_deref(),
                (state == RawState::Blocked).then_some("Allow command?")
            );
        }
    }
}
