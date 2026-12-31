//! Antigravity CLI's live presence descriptors and native SQLite state.
use super::{Launch, Observation, RawState, ScanContext};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn launch(task: Option<&str>, agent_args: &[String]) -> Result<Launch> {
    let mut args = agent_args.to_vec();
    if let Some(task) = task {
        ensure!(!task.trim().is_empty(), "agy task is blank");
        args.extend(["--prompt-interactive".into(), task.into()]);
    }
    Ok(Launch {
        command: "agy",
        args,
    })
}

/// Antigravity reopens a conversation by id.
pub fn resume(session_id: &str) -> Launch {
    Launch {
        command: "agy",
        args: vec!["--conversation".into(), session_id.into()],
    }
}

pub fn scan(context: &ScanContext<'_>) -> Result<Vec<Observation>> {
    let candidates: Vec<_> = context
        .panes
        .iter()
        .flat_map(|pane| {
            context
                .processes
                .descendants_named(pane.pid, "agy")
                .into_iter()
                .map(move |process| (pane, process))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut interactive = Vec::new();
    for (pane, process) in candidates {
        if let Some(argv) = process_argv(process.pid)?
            && let Some(options) = interactive_argv(&argv)?
        {
            interactive.push((pane, process, options));
        }
    }
    if interactive.is_empty() {
        return Ok(Vec::new());
    }
    let data = data_directory(Path::new(
        &std::env::var_os("HOME").context("HOME is not set")?,
    ));
    let mut trusted = Vec::new();
    for (pane, process, options) in interactive {
        // The initial prompt can complete behind the folder trust modal.
        // Presence, summaries and steps cannot establish workspace trust.
        if workspace_trusted(&data, Path::new(&pane.cwd), &options)? {
            trusted.push((pane, process));
        }
    }
    if trusted.is_empty() {
        return Ok(Vec::new());
    }
    let presence = data.join("presence");
    let summaries_path = data.join("conversation_summaries.db");
    match presence.try_exists().and_then(|exists| {
        if exists {
            summaries_path.try_exists()
        } else {
            Ok(false)
        }
    }) {
        Ok(false) => return Ok(Vec::new()),
        Ok(true) => {}
        Err(error) => return Err(error).context("checking Antigravity presence directory"),
    }
    let pids = trusted
        .iter()
        .map(|(_, process)| process.pid.to_string())
        .collect::<Vec<_>>()
        .join(",");
    // -b never stats mounted volumes, which waits on sleeping external drives; -w drops the
    // warnings that brings. parse_presence keeps only descriptors in the presence directory.
    let output = Command::new("lsof")
        .args(["-b", "-w", "-nP", "-Fpfan", "-a", "-p", &pids])
        .output()
        .context("running lsof for Antigravity presence (lsof is required)")?;
    // lsof exits 1 when a requested process has no matching descriptor (including exits
    // during the snapshot); records for the other selected processes are still valid.
    if !output.stderr.is_empty() || !(output.status.success() || output.status.code() == Some(1)) {
        bail!(
            "lsof Antigravity presence failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let sessions = parse_presence(
        &String::from_utf8(output.stdout).context("lsof output is not UTF-8")?,
        &presence,
    )?;
    if sessions.is_empty() {
        return Ok(Vec::new());
    }
    let summaries = open_database(&summaries_path)?;
    let mut found = Vec::new();
    for (pane, process) in trusted {
        let Some(ids) = sessions.get(&process.pid) else {
            continue;
        };
        ensure!(
            ids.len() == 1,
            "ambiguous Antigravity conversations for PID {} in pane {}",
            process.pid,
            pane.id
        );
        let id = &ids[0];
        let summary: Option<(String, String, i64, String)> = summaries
            .query_row(
                "SELECT status, title, not_fully_idle, project_id FROM conversation_summaries WHERE conversation_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        // A trusted session can still be initializing its conversation.
        let Some((status, title, not_fully_idle, project_id)) = summary else {
            continue;
        };
        // Resume and /fork can select a project without a --project argument.
        // Its folders cannot safely inherit the process cwd's saved trust.
        if project_id != "default-cli-project" {
            continue;
        }
        ensure!(
            matches!(not_fully_idle, 0 | 1),
            "invalid Antigravity not_fully_idle flag {not_fully_idle}"
        );
        let steps = open_database(&data.join("conversations").join(format!("{id}.db")))?;
        let (state, detail) = session_state(&status, not_fully_idle == 1, &steps)?;
        ensure!(
            !found
                .iter()
                .any(|item: &Observation| item.pane_id == pane.id),
            "multiple interactive Antigravity sessions in pane {}",
            pane.id
        );
        found.push(Observation {
            pane_id: pane.id.clone(),
            pid: process.pid,
            state,
            detail,
            title,
            session_id: Some(id.clone()),
            preserve_title: false,
            completed_turns: None,
            completion_epoch: None,
        });
    }
    Ok(found)
}

fn open_database(path: &Path) -> Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening live Antigravity database {}", path.display()))
}

fn data_directory(home: &Path) -> PathBuf {
    home.join(".gemini/antigravity-cli")
}

#[derive(Default, Debug)]
struct InteractiveOptions {
    settings: Option<Vec<u8>>,
    selected_project: bool,
}

#[derive(Default, Deserialize)]
struct TrustSettings {
    #[serde(default, rename = "trustedWorkspaces")]
    trusted_workspaces: Vec<PathBuf>,
}

fn workspace_trusted(data: &Path, cwd: &Path, options: &InteractiveOptions) -> Result<bool> {
    // Explicit projects can select folders outside the process cwd. Their trust
    // cannot be established from these local records, so keep them untracked.
    if options.selected_project {
        return Ok(false);
    }
    let settings_path = data.join("settings.json");
    let settings = match std::fs::read(&settings_path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
            .with_context(|| format!("reading Antigravity settings {}", settings_path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("reading Antigravity trust settings"),
    };
    ensure!(
        settings.is_object(),
        "Antigravity settings must be an object"
    );
    if let Some(argument) = &options.settings {
        let argument = std::str::from_utf8(argument)
            .context("Antigravity --settings argument is not UTF-8")?;
        let bytes = if argument.trim_start().starts_with('{') {
            argument.as_bytes().to_vec()
        } else {
            let path = cwd.join(argument);
            std::fs::read(&path).with_context(|| {
                format!("reading Antigravity --settings file {}", path.display())
            })?
        };
        let overlay: serde_json::Value =
            serde_json::from_slice(&bytes).context("reading Antigravity session settings")?;
        ensure!(
            overlay.is_object(),
            "Antigravity --settings must be an object"
        );
        if overlay.get("trustedWorkspaces").is_some() {
            let trust: TrustSettings = serde_json::from_value(overlay)
                .context("reading Antigravity session trustedWorkspaces")?;
            // An explicit grant establishes startup trust. An override excluding
            // cwd can force trust even when disk settings contain cwd. Subsequent
            // acceptance changes the CLI's in-memory value, not its argv. That
            // value is unavailable in these records, so it stays untracked.
            return Ok(trust
                .trusted_workspaces
                .iter()
                .any(|path| path.as_os_str() == cwd.as_os_str()));
        }
    }
    let settings: TrustSettings =
        serde_json::from_value(settings).context("reading Antigravity trustedWorkspaces")?;
    // Native 1.4.12 matches exact folders, including when the cwd is a child of
    // an already-trusted folder. Do not infer trust from a path prefix.
    Ok(settings
        .trusted_workspaces
        .iter()
        .any(|path| path.as_os_str() == cwd.as_os_str()))
}

// ps flattens argument boundaries. Read the OS's actual argv so a prompt containing
// "--print" cannot be confused with the CLI's non-interactive mode flag.
#[cfg(target_os = "macos")]
fn process_argv(pid: i32) -> Result<Option<Vec<Vec<u8>>>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut length = 0;
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(None);
        }
        return Err(error).context("reading Antigravity argv size");
    }
    let mut buffer = vec![0u8; length];
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(None);
        }
        return Err(error).context("reading Antigravity argv");
    }
    buffer.truncate(length);
    parse_procargs(&buffer).map(Some)
}

#[cfg(target_os = "macos")]
fn parse_procargs(data: &[u8]) -> Result<Vec<Vec<u8>>> {
    let count = i32::from_ne_bytes(
        data.get(..4)
            .context("short KERN_PROCARGS2 header")?
            .try_into()?,
    );
    ensure!(count > 0, "empty Antigravity argv");
    let data = &data[4..];
    let end = data
        .iter()
        .position(|&byte| byte == 0)
        .context("unterminated executable path")?;
    let data = &data[end..];
    let start = data
        .iter()
        .position(|&byte| byte != 0)
        .context("missing KERN_PROCARGS2 argv")?;
    let args: Vec<_> = data[start..]
        .split(|&byte| byte == 0)
        .take(count as usize)
        .map(<[u8]>::to_vec)
        .collect();
    ensure!(
        args.len() == count as usize,
        "truncated KERN_PROCARGS2 argv"
    );
    Ok(args)
}

#[cfg(target_os = "linux")]
fn process_argv(pid: i32) -> Result<Option<Vec<Vec<u8>>>> {
    let data = match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("reading Antigravity argv"),
    };
    if data.is_empty() {
        return Ok(None); // Exited zombie.
    }
    ensure!(data.last() == Some(&0), "unterminated Antigravity argv");
    Ok(Some(
        data[..data.len() - 1]
            .split(|&byte| byte == 0)
            .map(<[u8]>::to_vec)
            .collect(),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_argv(_pid: i32) -> Result<Option<Vec<Vec<u8>>>> {
    bail!("Antigravity tracking supports macOS and Linux")
}

fn interactive_argv(argv: &[Vec<u8>]) -> Result<Option<InteractiveOptions>> {
    let mut options = InteractiveOptions::default();
    let mut args = argv.iter().skip(1);
    while let Some(arg) = args.next() {
        let flag = arg
            .split(|&byte| byte == b'=')
            .next()
            .expect("split has first item");
        match flag {
            b"--" => break,
            b"--print" | b"--prompt" | b"-p" | b"--help" | b"-h" | b"-help" | b"--version"
            | b"-version" | b"-v" | b"-V" => return Ok(None),
            b"--add-dir"
            | b"--agent"
            | b"--conversation"
            | b"--effort"
            | b"--input-format"
            | b"--json-schema"
            | b"--log-file"
            | b"--mode"
            | b"--model"
            | b"--output-format"
            | b"--print-timeout"
            | b"--project"
            | b"--prompt-interactive"
            | b"-i"
            | b"--settings" => {
                let value = if let Some(offset) = arg.iter().position(|&byte| byte == b'=') {
                    &arg[offset + 1..]
                } else {
                    args.next()
                        .context("Antigravity CLI flag missing its value")?
                };
                if flag == b"--settings" {
                    options.settings = Some(value.to_vec());
                } else if flag == b"--project" {
                    options.selected_project = true;
                }
            }
            b"--continue"
            | b"-c"
            | b"--dangerously-skip-permissions"
            | b"--disable-slash-commands"
            | b"--remote-control"
            | b"--sandbox" => {}
            b"--new-project" => options.selected_project = true,
            b"agent" | b"agents" | b"changelog" | b"help" | b"install" | b"mcp" | b"mic-serve"
            | b"models" | b"plugin" | b"plugins" | b"remote-control" | b"update" => {
                return Ok(None);
            }
            _ if arg.starts_with(b"-p") => return Ok(None),
            _ if arg.starts_with(b"-") => bail!(
                "unknown Antigravity interactive option {:?}",
                String::from_utf8_lossy(arg)
            ),
            _ => {} // Positional initial prompt, as one OS argument.
        }
    }
    Ok(Some(options))
}

fn parse_presence(output: &str, directory: &Path) -> Result<HashMap<i32, Vec<String>>> {
    let mut sessions: HashMap<i32, Vec<String>> = HashMap::new();
    let mut pid = None;
    let mut access = "";
    for line in output.lines() {
        let (tag, value) = line.split_at_checked(1).context("empty lsof field")?;
        match tag {
            "p" => {
                pid = Some(value.parse::<i32>().context("invalid lsof PID")?);
                access = "";
            }
            "f" => access = "",
            "a" => access = value,
            "n" => {
                let path = Path::new(value);
                // Native directory watchers also open files read-only; only the session's
                // read/write presence descriptor identifies its selected conversation.
                if access != "u"
                    || path.parent() != Some(directory)
                    || path.extension().is_none_or(|ext| ext != "lock")
                {
                    continue;
                }
                let id = path
                    .file_stem()
                    .and_then(|id| id.to_str())
                    .context("invalid Antigravity presence filename")?;
                ensure!(
                    id.len() == 36
                        && id.bytes().enumerate().all(|(i, byte)| {
                            if [8, 13, 18, 23].contains(&i) {
                                byte == b'-'
                            } else {
                                byte.is_ascii_hexdigit()
                            }
                        }),
                    "unknown Antigravity presence filename: {id:?}"
                );
                let ids = sessions
                    .entry(pid.context("lsof filename before PID")?)
                    .or_default();
                if !ids.iter().any(|existing| existing == id) {
                    ids.push(id.to_string());
                }
            }
            other => bail!("unknown lsof presence field {other:?}"),
        }
    }
    Ok(sessions)
}

fn validate_summary(status: &str) -> Result<()> {
    match status {
        "CASCADE_RUN_STATUS_IDLE"
        | "CASCADE_RUN_STATUS_RUNNING"
        | "CASCADE_RUN_STATUS_BUSY"
        | "CASCADE_RUN_STATUS_CANCELING" => Ok(()),
        other => bail!("unknown Antigravity conversation status {other:?}"),
    }
}

fn current_state(steps: &Connection) -> Result<(RawState, Option<String>)> {
    let mut statement = steps.prepare(
        "SELECT status, step_payload FROM steps
         WHERE idx >= COALESCE((SELECT MAX(idx) FROM steps WHERE step_type = 14), 0)
         ORDER BY idx",
    )?;
    let current = statement
        .query_map([], |row| {
            Ok((row.get::<_, i32>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (mut state, detail) = active_state(&current)?;
    if state == RawState::Idle {
        let response: Option<(i32, Vec<u8>)> = steps
            .query_row(
                "SELECT status, step_payload FROM steps WHERE step_type = 15
             AND idx >= COALESCE((SELECT MAX(idx) FROM steps WHERE step_type = 14), 0)
             ORDER BY idx DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        // Completed tool calls still owe a model response between native DB updates.
        if let Some((3, payload)) = response
            && let Some(response) = protobuf_bytes(&payload, 20)?
            && protobuf_fields(response)?
                .iter()
                .any(|(field, _)| *field == 7)
            && !current
                .last()
                .is_some_and(|(status, _)| matches!(status, 6 | 12))
        {
            state = RawState::Working;
        }
    }
    Ok((state, detail))
}

fn session_state(
    status: &str,
    not_fully_idle: bool,
    steps: &Connection,
) -> Result<(RawState, Option<String>)> {
    validate_summary(status)?;
    let (mut state, detail) = current_state(steps)?;
    // 1.5.9 summaries can say fully idle during generation or tool execution.
    // Current-turn steps take priority; summaries also include background tasks.
    if state == RawState::Idle && (status != "CASCADE_RUN_STATUS_IDLE" || not_fully_idle) {
        state = RawState::Working;
    }
    Ok((state, detail))
}

fn active_state(steps: &[(i32, Vec<u8>)]) -> Result<(RawState, Option<String>)> {
    let mut waiting = None;
    let mut working = false;
    for (status, payload) in steps {
        match status {
            // Native CortexStepStatus values from Antigravity CLI 1.5.9's descriptor.
            1 | 2 | 8 | 11 => working = true,
            3 | 4 | 5 | 6 | 7 | 12 => {}
            9 => waiting = Some(waiting_detail(payload)?),
            other => bail!("unknown Antigravity step status {other}"),
        }
    }
    Ok(match waiting {
        Some(detail) => (RawState::Blocked, Some(detail.to_string())),
        None if working => (RawState::Working, None),
        None => (RawState::Idle, None),
    })
}

/// Step.requested_interaction is protobuf field 56. The database's permissions column
/// does not contain pending requests. Decode only this native field; skip other fields.
fn waiting_detail(payload: &[u8]) -> Result<&'static str> {
    let interaction = protobuf_bytes(payload, 56)?
        .context("Antigravity WAITING without requested interaction")?;
    let fields = protobuf_fields(interaction)?;
    ensure!(
        fields.len() == 1,
        "ambiguous Antigravity requested interaction"
    );
    ensure!(
        fields[0].1.is_some(),
        "Antigravity requested interaction is not a message"
    );
    match fields[0].0 {
        21 => Ok("permission required"),
        22 => Ok("question"),
        other => bail!("unknown Antigravity requested interaction {other}"),
    }
}

fn protobuf_bytes(data: &[u8], field: u64) -> Result<Option<&[u8]>> {
    let mut found = None;
    for (number, value) in protobuf_fields(data)? {
        if number == field {
            ensure!(
                found.is_none(),
                "duplicate Antigravity protobuf field {field}"
            );
            found = Some(value.context("Antigravity interaction is not a message")?);
        }
    }
    Ok(found)
}

type ProtobufField<'a> = (u64, Option<&'a [u8]>);

fn protobuf_fields(mut data: &[u8]) -> Result<Vec<ProtobufField<'_>>> {
    let mut result = Vec::new();
    while !data.is_empty() {
        let key = varint(&mut data)?;
        ensure!(key >> 3 != 0, "invalid Antigravity protobuf field zero");
        let mut value = None;
        let length = match key & 7 {
            0 => {
                varint(&mut data)?;
                0
            }
            1 => 8,
            2 => {
                let length = usize::try_from(varint(&mut data)?)?;
                value = Some(
                    data.get(..length)
                        .context("truncated Antigravity protobuf message")?,
                );
                length
            }
            5 => 4,
            wire => bail!("unsupported Antigravity protobuf wire type {wire}"),
        };
        data = data
            .get(length..)
            .context("truncated Antigravity protobuf value")?;
        result.push((key >> 3, value));
    }
    Ok(result)
}

fn varint(data: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..70).step_by(7) {
        let (&byte, rest) = data
            .split_first()
            .context("truncated Antigravity protobuf varint")?;
        *data = rest;
        ensure!(
            shift != 63 || byte < 2,
            "overflowing Antigravity protobuf varint"
        );
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    bail!("overflowing Antigravity protobuf varint")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct WaitingFixture {
        name: String,
        summary: String,
        status: i32,
        interaction_hex: String,
    }

    fn fixtures() -> Vec<WaitingFixture> {
        serde_json::from_str(include_str!("../../tests/fixtures/agy/waiting.json")).unwrap()
    }

    fn unhex(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn live_question_and_permission_requests_are_blocked() {
        for fixture in fixtures() {
            validate_summary(&fixture.summary).unwrap();
            let state = active_state(&[(fixture.status, unhex(&fixture.interaction_hex))]).unwrap();
            assert_eq!(state.0, RawState::Blocked, "{}", fixture.name);
            let mixed = [
                (8, vec![]),
                (fixture.status, unhex(&fixture.interaction_hex)),
            ];
            assert_eq!(active_state(&mixed).unwrap().0, RawState::Blocked);

            assert_eq!(
                state.1.as_deref(),
                Some(if fixture.name == "question" {
                    "question"
                } else {
                    "permission required"
                })
            );
        }
    }
}
