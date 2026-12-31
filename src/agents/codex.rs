//! Codex publishes activity and approvals in its terminal title.
use super::{Launch, Observation, ProcessTable, RawState, ScanContext};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags};
use std::path::PathBuf;

pub fn launch(task: Option<&str>, agent_args: &[String]) -> Result<Launch> {
    let mut args = agent_args.to_vec();
    args.extend(task.map(str::to_owned));
    Ok(Launch {
        command: "codex",
        args,
    })
}

pub fn resume(session_id: &str) -> Launch {
    Launch {
        command: "codex",
        args: vec!["resume".into(), session_id.into()],
    }
}

// Codex bounds title segments to 32 characters. Resolve its published UUID prefix against
// its native thread database; ambiguous prefixes must never reopen another conversation.
fn thread_id(title: &str, database: impl FnOnce() -> Result<Connection>) -> Result<Option<String>> {
    let token = title
        .split(" | ")
        .map(|part| part.trim_start_matches(|c: char| !c.is_ascii_hexdigit()))
        .find(|part| {
            uuid_prefix(part.trim_end_matches("...")) && (part.len() == 36 || part.ends_with("..."))
        });
    let Some(token) = token else { return Ok(None) };
    if token.len() == 36 && !token.ends_with("...") {
        return Ok(Some(token.to_owned()));
    }
    let prefix = token.trim_end_matches("...");
    let db = database()?;
    let mut statement = db.prepare("SELECT id FROM threads WHERE id GLOB ?1 LIMIT 2")?;
    let ids = statement
        .query_map([format!("{prefix}*")], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    match ids.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(id.clone())),
        _ => bail!("ambiguous Codex terminal-title thread id {prefix}"),
    }
}

fn uuid_prefix(value: &str) -> bool {
    (29..=36).contains(&value.len())
        && value.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

fn database() -> Result<Connection> {
    let home = match std::env::var_os("CODEX_HOME") {
        Some(home) => PathBuf::from(home),
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".codex"),
    };
    let path = std::fs::read_dir(&home)
        .with_context(|| format!("reading {}", home.display()))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|entry| entry.path())
        .filter_map(|path| {
            let version = path
                .file_name()?
                .to_str()?
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse::<u32>()
                .ok()?;
            Some((version, path))
        })
        .max_by_key(|(version, _)| *version)
        .context("Codex thread database is missing")?
        .1;
    Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {}", path.display()))
}

pub fn scan(context: &ScanContext<'_>) -> Result<Vec<Observation>> {
    let mut found = Vec::new();
    for pane in context.panes {
        let Some(pid) = agent_pid(context.processes, pane.pid) else {
            continue;
        };
        let (state, detail) = codex_state(&pane.title);
        found.push(Observation {
            pane_id: pane.id.clone(),
            pid,
            state,
            detail,
            title: clean_title(&pane.title)
                .split(" | ")
                .filter(|part| !uuid_prefix(part.trim_end_matches("...")))
                .collect::<Vec<_>>()
                .join(" | "),
            session_id: thread_id(&pane.title, database)?,
            preserve_title: state == RawState::Blocked,
            completed_turns: None,
            completion_epoch: None,
        });
    }
    Ok(found)
}

/// The pane's Codex agent process. Codex starts helper `codex` children; only the outermost
/// process is the agent. A `codex` run by a Claude Code session in the same pane is that
/// session's tool. Several top-level `codex` processes (parallel one-off runs) identify no agent.
pub fn agent_pid(processes: &ProcessTable, pane_pid: i32) -> Option<i32> {
    let all: Vec<_> = processes
        .descendants_named(pane_pid, "codex")
        .into_iter()
        .filter(|p| !processes.has_ancestor_named(p.pid, pane_pid, "claude"))
        .collect();
    let outermost: Vec<_> = all
        .iter()
        .filter(|p| {
            !all.iter()
                .any(|a| a.pid != p.pid && processes.is_descendant(p.pid, a.pid))
        })
        .collect();
    match outermost.as_slice() {
        [agent] => Some(agent.pid),
        _ => None,
    }
}

fn clean_title(title: &str) -> String {
    title
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim()
        .to_string()
}

fn codex_state(title: &str) -> (RawState, Option<String>) {
    if title.contains("Action Required") {
        return (RawState::Blocked, Some("action required".to_string()));
    }
    let spinning = title
        .chars()
        .next()
        .is_some_and(|c| ('\u{2800}'..='\u{28FF}').contains(&c));
    if spinning {
        (RawState::Working, None)
    } else {
        (RawState::Idle, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_titles() {
        assert_eq!(codex_state("⠼ Fix tests | repo").0, RawState::Working);
        assert_eq!(codex_state("[ ! ] Action Required").0, RawState::Blocked);
        assert_eq!(codex_state("[ . ] Action Required").0, RawState::Blocked);
        assert_eq!(codex_state("Fix tests | repo").0, RawState::Idle);
    }
}
