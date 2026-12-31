//! Devin CLI's native session locks and SQLite message chain.
use super::{Launch, Observation, RawState, ScanContext};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub fn launch(task: Option<&str>, agent_args: &[String]) -> Result<Launch> {
    let mut args = agent_args.to_vec();
    if let Some(task) = task {
        ensure!(!task.trim().is_empty(), "devin task is blank");
        args.extend(["--".into(), task.into()]);
    }
    Ok(Launch {
        command: "devin",
        args,
    })
}

/// Devin reopens a session by id.
pub fn resume(session_id: &str) -> Launch {
    Launch {
        command: "devin",
        args: vec!["--resume".into(), session_id.into()],
    }
}

pub fn scan(context: &ScanContext<'_>) -> Result<Vec<Observation>> {
    if !context
        .processes
        .processes
        .values()
        .any(|p| is_devin(&p.executable))
    {
        return Ok(Vec::new());
    }
    scan_directory(context, &data_directory()?)
}

fn data_directory() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".local/share")
        }
    };
    Ok(base.join("devin/cli"))
}

fn is_devin(executable: &str) -> bool {
    executable.rsplit('/').next() == Some("devin")
}

/// An open session: its lock names the process that holds it.
struct Session {
    id: String,
    pane_id: String,
    /// The terminal UI. It outlives the session process, which `/new` replaces.
    pid: i32,
    /// Seconds since the epoch. Turns written earlier belong to a previous process.
    opened_at: i64,
}

fn scan_directory(context: &ScanContext<'_>, directory: &Path) -> Result<Vec<Observation>> {
    let sessions = open_sessions(context, &directory.join("session_locks"))?;
    if sessions.is_empty() {
        return Ok(Vec::new());
    }
    let path = directory.join("sessions.db");
    let database = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening {}", path.display()))?;
    sessions
        .into_iter()
        .map(|session| {
            let row: Option<(Option<String>, Option<i64>)> = database
                .query_row(
                    "SELECT title, main_chain_id FROM sessions WHERE id = ?1",
                    [&session.id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            // Devin records a session with its first message.
            let (title, head) = row.unwrap_or_default();
            let (state, detail) = match head {
                Some(head) => session_state(&database, &session.id, head, session.opened_at)
                    .with_context(|| format!("reading Devin session {}", session.id))?,
                None => (RawState::Idle, None),
            };
            Ok(Observation {
                pane_id: session.pane_id,
                pid: session.pid,
                state,
                detail,
                title: title.unwrap_or_else(|| "New session".into()),
                session_id: Some(session.id),
                preserve_title: false,
                completed_turns: None,
                completion_epoch: None,
            })
        })
        .collect()
}

fn open_sessions(context: &ScanContext<'_>, directory: &Path) -> Result<Vec<Session>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", directory.display())),
    };
    let mut sessions: Vec<Session> = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "lock") {
            continue;
        }
        let (holder, modified) = match std::fs::read_to_string(&path)
            .and_then(|holder| Ok((holder, std::fs::metadata(&path)?.modified()?)))
        {
            Ok(lock) => lock,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        // A lock is created empty, then filled in.
        if holder.trim().is_empty() {
            continue;
        }
        let holder: i32 = holder
            .trim()
            .parse()
            .with_context(|| format!("invalid Devin session lock {}", path.display()))?;
        // Locks outlive killed processes. The terminal UI runs each session in a child
        // `devin`; print mode and editor servers have no such parent.
        let table = &context.processes.processes;
        let Some(ui) = table
            .get(&holder)
            .filter(|p| is_devin(&p.executable))
            .and_then(|p| table.get(&p.parent))
            .filter(|p| is_devin(&p.executable))
        else {
            continue;
        };
        let Some(pane) = context
            .panes
            .iter()
            .find(|pane| context.processes.is_descendant(ui.pid, pane.pid))
        else {
            continue;
        };
        let session = Session {
            id: path
                .file_stem()
                .and_then(|id| id.to_str())
                .context("Devin session lock name is not UTF-8")?
                .into(),
            pane_id: pane.id.clone(),
            pid: ui.pid,
            opened_at: i64::try_from(modified.duration_since(UNIX_EPOCH)?.as_secs())?,
        };
        // Changing session can briefly leave both locks. The newer one is in front.
        match sessions.iter_mut().find(|s| s.pid == session.pid) {
            Some(existing) if existing.opened_at < session.opened_at => *existing = session,
            Some(_) => {}
            None => sessions.push(session),
        }
    }
    Ok(sessions)
}

/// The parts of a stored message that say whose move it is.
struct Message {
    parent: Option<i64>,
    created_at: i64,
    role: String,
    stopped: bool,
    calls_tools: bool,
    /// The turn ended here: the user canceled the tool or refused its permission prompt.
    declined: bool,
}

fn message(database: &Connection, session: &str, node: i64) -> Result<Message> {
    database
        .query_row(
            "SELECT parent_node_id, created_at, chat_message ->> '$.role',
                chat_message ->> '$.content' = '[Work stopped by user]',
                COALESCE(json_array_length(chat_message, '$.tool_calls'), 0) > 0,
                COALESCE(chat_message ->> '$.metadata.extensions.\"chisel/tool_failure\".reason' = 'Canceled'
                    OR chat_message ->> '$.metadata.extensions.\"chisel/tool_failure\".reason.Rejected.interactive', 0)
             FROM message_nodes WHERE session_id = ?1 AND node_id = ?2",
            (session, node),
            |row| {
                Ok(Message {
                    parent: row.get(0)?,
                    created_at: row.get(1)?,
                    role: row.get(2)?,
                    stopped: row.get::<_, Option<bool>>(3)?.unwrap_or(false),
                    calls_tools: row.get(4)?,
                    declined: row.get(5)?,
                })
            },
        )
        .with_context(|| format!("reading message {node}"))
}

/// `head` ends the main conversation; subagents keep their own chains in the same table.
fn session_state(
    database: &Connection,
    session: &str,
    head: i64,
    opened_at: i64,
) -> Result<(RawState, Option<String>)> {
    let mut last = message(database, session, head)?;
    // Context added by Devin itself sits on top of the message it accompanies.
    while last.role == "system" && !last.stopped {
        let Some(parent) = last.parent else {
            return Ok((RawState::Idle, None));
        };
        last = message(database, session, parent)?;
    }
    // A turn cut off by a crash stays unfinished in a resumed session.
    if last.created_at < opened_at {
        return Ok((RawState::Idle, None));
    }
    let working = match last.role.as_str() {
        "system" => false,
        "user" => true,
        "assistant" => last.calls_tools,
        "tool" => !last.declined,
        other => anyhow::bail!("unknown Devin message role {other:?}"),
    };
    if !working {
        return Ok((RawState::Idle, None));
    }
    // A response joins the main conversation once its tools finish; until then it is a
    // child of the head. These tools wait on the user for as long as they run.
    let waiting: Option<String> = database
        .query_row(
            "SELECT call.value ->> '$.name' FROM json_each((
                SELECT chat_message FROM message_nodes
                WHERE session_id = ?1 AND parent_node_id = ?2
                ORDER BY node_id DESC LIMIT 1), '$.tool_calls') AS call
             WHERE call.value ->> '$.name' IN ('ask_user_question', 'exit_plan_mode') LIMIT 1",
            (session, head),
            |row| row.get(0),
        )
        .optional()?;
    Ok(match waiting.as_deref() {
        Some("exit_plan_mode") => (RawState::Blocked, Some("plan approval".into())),
        Some(_) => (RawState::Blocked, Some("question".into())),
        None => (RawState::Working, None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Devin's own schema for the columns the adapter reads.
    fn database() -> Connection {
        let database = Connection::open_in_memory().unwrap();
        database
            .execute_batch(
                "CREATE TABLE message_nodes (session_id TEXT, node_id INTEGER,
                    parent_node_id INTEGER, chat_message TEXT, created_at INTEGER);",
            )
            .unwrap();
        database
    }
    fn add(database: &Connection, node: i64, parent: Option<i64>, message: Value) {
        database
            .execute(
                "INSERT INTO message_nodes VALUES ('s', ?1, ?2, ?3, 100)",
                (node, parent, message.to_string()),
            )
            .unwrap();
    }
    fn calls(name: &str) -> Value {
        json!({"role":"assistant","content":"","tool_calls":[{"id":"c","name":name}],
            "metadata":{"finish_reason":"tool_calls"}})
    }
    fn failed(reason: Value) -> Value {
        json!({"role":"tool","content":"","metadata":{"extensions":
            {"chisel/tool_failure":{"reason":reason}}}})
    }

    #[test]
    fn the_end_of_the_main_conversation_gives_the_state() {
        use RawState::{Blocked, Idle, Working};
        let user = json!({"role":"user","content":"go","metadata":{}});
        let tool = json!({"role":"tool","content":"ok","metadata":{}});
        let context = json!({"role":"system","content":"skills","metadata":{}});
        for (head, child, expected) in [
            (user.clone(), None, Working),
            (user.clone(), Some(calls("exec")), Working),
            (user.clone(), Some(calls("ask_user_question")), Blocked),
            (user, Some(calls("exit_plan_mode")), Blocked),
            (context, None, Working),
            (tool, None, Working),
            (failed(json!("Timeout")), None, Working),
            (
                failed(json!({"Rejected":{"interactive":false}})),
                None,
                Working,
            ),
            (failed(json!({"Rejected":{"interactive":true}})), None, Idle),
            (failed(json!("Canceled")), None, Idle),
            (
                json!({"role":"assistant","content":"done","metadata":{"finish_reason":"stop"}}),
                None,
                Idle,
            ),
            (
                json!({"role":"system","content":"[Work stopped by user]"}),
                None,
                Idle,
            ),
        ] {
            let database = database();
            add(&database, 1, None, json!({"role":"user","content":"go"}));
            add(&database, 2, Some(1), head.clone());
            if let Some(child) = child {
                add(&database, 3, Some(2), child);
            }
            // A subagent's chain never decides the state.
            add(&database, 4, None, calls("ask_user_question"));
            let (state, detail) = session_state(&database, "s", 2, 100).unwrap();
            assert_eq!(state, expected, "{head}");
            assert_eq!(detail.is_some(), expected == Blocked);
            // The same turn, left behind by a process that died.
            assert_eq!(session_state(&database, "s", 2, 101).unwrap().0, Idle);
        }
        let database = database();
        add(
            &database,
            1,
            None,
            json!({"role":"system","content":"skills"}),
        );
        assert_eq!(session_state(&database, "s", 1, 0).unwrap().0, Idle);
        add(&database, 2, None, json!({"role":"judge","content":""}));
        assert!(session_state(&database, "s", 2, 0).is_err());
    }
}
