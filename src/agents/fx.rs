//! fx's live session roster, `fx sessions --live --all --json`, joined to tmux by process id.
use super::{Launch, Observation, RawState, ScanContext};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::process::Command;

/// Normalize before merging defaults so a one-off model also overrides saved effort.
pub fn normalize_model_args(args: &mut [String]) -> Result<()> {
    let mut flags = args.iter_mut().peekable();
    while let Some(arg) = flags.next() {
        match arg.as_str() {
            "--" => break,
            "-m" => *arg = "--model".into(),
            "--model" => {}
            _ if arg.starts_with("-m=") => arg.replace_range(..2, "--model"),
            _ if arg.starts_with("--model=") => {}
            _ => continue,
        }
        let value = arg
            .split_once('=')
            .map(|(_, value)| value)
            .or_else(|| flags.peek().map(|next| next.as_str()));
        ensure!(
            value.is_some_and(|id| !id.trim().is_empty() && !id.starts_with('-')),
            "fx requires a model ID after --model or -m (see fx models)"
        );
    }
    Ok(())
}

pub fn launch(task: Option<&str>, agent_args: &[String]) -> Result<Launch> {
    let mut args = agent_args.to_vec();
    if let Some(task) = task {
        ensure!(!task.trim().is_empty(), "fx task is blank");
        args.extend(["--".into(), task.into()]);
    }
    Ok(Launch {
        command: "fx",
        args,
    })
}

/// fx resumes a saved session by id.
pub fn resume(session_id: &str) -> Launch {
    Launch {
        command: "fx",
        args: vec!["--resume".into(), session_id.into()],
    }
}

pub fn scan(context: &ScanContext<'_>) -> Result<Vec<Observation>> {
    // Do not run fx when this server has no fx panes.
    if !context.panes.iter().any(|pane| {
        context
            .processes
            .processes
            .values()
            .any(|p| is_fx(&p.executable) && context.processes.is_descendant(p.pid, pane.pid))
    }) {
        return Ok(Vec::new());
    }
    let output = Command::new("fx")
        .args(["sessions", "--live", "--all", "--json"])
        .output()
        .context("failed to execute fx sessions")?;
    if !output.status.success() {
        bail!(
            "fx sessions failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    observations(&output.stdout, context)
}

fn is_fx(executable: &str) -> bool {
    executable
        .rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("fx"))
}

#[derive(Deserialize)]
struct Roster {
    kind: String,
    sessions: Vec<LiveSession>,
}

#[derive(Deserialize)]
struct LiveSession {
    id: String,
    title: String,
    state: String,
    pid: i32,
    updated_at_ms: u64,
}

fn observations(json: &[u8], context: &ScanContext<'_>) -> Result<Vec<Observation>> {
    let roster: Roster = serde_json::from_slice(json).context("parsing fx live sessions")?;
    ensure!(
        roster.kind == "live_sessions",
        "unexpected fx sessions kind {:?}",
        roster.kind
    );
    let mut found: Vec<(Observation, u64)> = Vec::new();
    for session in roster.sessions {
        let state = match session.state.as_str() {
            "working" => RawState::Working,
            "idle" => RawState::Idle,
            other => bail!("unknown fx session state {other:?} for {}", session.id),
        };
        // Another tmux server's fx, or one outside tmux, has no pane here.
        let Some(pane) = context
            .panes
            .iter()
            .find(|pane| context.processes.is_descendant(session.pid, pane.pid))
        else {
            continue;
        };
        let observation = Observation {
            pane_id: pane.id.clone(),
            pid: session.pid,
            state,
            detail: None,
            title: session.title,
            session_id: Some(session.id),
            preserve_title: false,
            completed_turns: None,
            completion_epoch: None,
        };
        // One process with several instances is one agent: its busiest, newest conversation.
        let rank = |o: &Observation, updated| (o.state == RawState::Working, updated);
        match found.iter_mut().find(|(o, _)| o.pid == session.pid) {
            Some(existing) => {
                if rank(&observation, session.updated_at_ms) > rank(&existing.0, existing.1) {
                    *existing = (observation, session.updated_at_ms);
                }
            }
            None => found.push((observation, session.updated_at_ms)),
        }
    }
    Ok(found.into_iter().map(|(o, _)| o).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{Process, ProcessTable};
    use crate::tmux::Pane;
    use serde_json::json;
    use std::collections::HashMap;

    fn pane(id: &str, pid: i32) -> Pane {
        Pane {
            id: id.into(),
            pid,
            session: "s".into(),
            session_id: "$1".into(),
            workspace: "main".into(),
            window: "@1".into(),
            window_index: 1,
            pane_index: 1,
            cwd: "/tmp".into(),
            title: "fx v0.0.21 | tmp".into(),
            active: false,
            viewed: false,
            sidebar: false,
            name: String::new(),
            parent: String::new(),
            orchestrator_role: String::new(),
            placed: false,
            task: false,
        }
    }

    fn process(pid: i32, parent: i32, executable: &str) -> (i32, Process) {
        (
            pid,
            Process {
                pid,
                parent,
                executable: executable.into(),
                argv: executable.into(),
            },
        )
    }

    fn session(id: &str, state: &str, pid: i32, updated: u64) -> serde_json::Value {
        json!({"id":id,"title":format!("{id} title"),"workspace_root":"/tmp",
            "saved_model":"m","state":state,"pid":pid,"created_at_ms":1,
            "updated_at_ms":updated,"agents":[]})
    }

    #[test]
    fn live_sessions_join_panes_by_process_and_pick_the_busiest_instance() {
        let panes = [pane("%1", 10), pane("%2", 20)];
        let processes = ProcessTable {
            processes: HashMap::from([
                process(10, 1, "/bin/zsh"),
                process(11, 10, "/Users/a/.local/bin/fx"),
                process(20, 1, "FX"),
            ]),
        };
        let context = ScanContext {
            panes: &panes,
            processes: &processes,
        };
        let roster = json!({"kind":"live_sessions","count":4,"sessions":[
            session("newer-idle", "idle", 11, 9),
            session("busy", "working", 11, 2),
            session("solo", "idle", 20, 1),
            session("elsewhere", "working", 99, 1),
        ]});
        let found = observations(roster.to_string().as_bytes(), &context).unwrap();
        assert_eq!(found.len(), 2);
        let first = found.iter().find(|o| o.pane_id == "%1").unwrap();
        assert_eq!(first.session_id.as_deref(), Some("busy"));
        assert_eq!(first.state, RawState::Working);
        assert_eq!(first.title, "busy title");
        assert_eq!(first.pid, 11);
        let second = found.iter().find(|o| o.pane_id == "%2").unwrap();
        assert_eq!(second.state, RawState::Idle);
        assert!(is_fx("FX") && is_fx("/x/fx") && !is_fx("/x/fxx"));
    }

    #[test]
    fn unknown_states_and_shapes_fail_loudly() {
        let panes = [pane("%1", 10)];
        let processes = ProcessTable {
            processes: HashMap::from([process(10, 1, "fx")]),
        };
        let context = ScanContext {
            panes: &panes,
            processes: &processes,
        };
        let unknown = json!({"kind":"live_sessions","sessions":[session("a","unknown",10,1)]});
        assert!(observations(unknown.to_string().as_bytes(), &context).is_err());
        let other = json!({"kind":"sessions","sessions":[]});
        assert!(observations(other.to_string().as_bytes(), &context).is_err());
        assert!(observations(b"not json", &context).is_err());
    }

    #[test]
    fn launch_puts_agent_args_before_the_task() {
        let args = ["--model".to_string(), "m".to_string()];
        let launch = launch(Some("fix it"), &args).unwrap();
        assert_eq!(launch.command, "fx");
        assert_eq!(launch.args, ["--model", "m", "--", "fix it"]);
        assert!(super::launch(Some("  "), &[]).is_err());
        assert_eq!(resume("abc").args, ["--resume", "abc"]);
    }
}
