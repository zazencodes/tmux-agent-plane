//! The commands agents (and people) use to see and steer other agents.

use crate::index::{self, Agent, Index, Kind, State};
use crate::{sessions, tmux};
use anyhow::{Context, Result, bail};
use std::borrow::Cow;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(300);
/// How long a new agent gets to show up in the index after its shell is launched.
const SPAWN_DETECT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Placement {
    /// Split the caller's pane.
    Pane,
    /// A new window (in the caller's session when its pane is known).
    Window,
    /// A new detached session.
    Session,
}

pub(crate) fn codex_caller() -> bool {
    std::env::var_os("CODEX_THREAD_ID").is_some() || std::env::var_os("CODEX_SESSION_ID").is_some()
}

fn resolve_caller(codex: bool, pane: Option<String>) -> Result<Option<String>> {
    if codex {
        bail!(
            "cannot identify the Codex caller: CODEX_THREAD_ID/CODEX_SESSION_ID have no reliable published association to a tmux pane; Codex tool shells may inherit a stale TMUX_PANE. Use explicit agent names for targets. Self references require a caller whose pane can be identified"
        );
    }
    Ok(pane)
}

pub(crate) fn self_pane() -> Result<Option<String>> {
    resolve_caller(codex_caller(), std::env::var("TMUX_PANE").ok())
}

/// Resolve an explicit self reference, rejecting Codex's inherited pane value as well.
pub fn target_pane(target: &str) -> Result<Cow<'_, str>> {
    let inherited = std::env::var("TMUX_PANE").ok();
    if target == "self" || (codex_caller() && inherited.as_deref() == Some(target)) {
        let pane =
            self_pane()?.ok_or_else(|| anyhow::anyhow!("self requires a caller inside tmux"))?;
        return Ok(Cow::Owned(pane));
    }
    Ok(Cow::Borrowed(target))
}

fn find_agent<'a>(index: &'a Index, target: &str) -> Result<&'a Agent> {
    index::find(index, &target_pane(target)?)
}

fn display_parent(index: &Index, agent: &Agent) -> String {
    match &agent.parent {
        None if agent.parent_ended => "ended".to_string(),
        None => "-".to_string(),
        Some(pane) => index
            .agents
            .iter()
            .find(|a| &a.pane == pane)
            .map_or_else(|| pane.clone(), |a| a.name.clone()),
    }
}

pub(crate) fn home_relative(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if path.starts_with(&home) => format!("~{}", &path[home.len()..]),
        _ => path.to_string(),
    }
}

fn state_label(agent: &Agent) -> String {
    match (&agent.state, &agent.detail) {
        (State::Blocked, Some(detail)) => format!("blocked ({detail})"),
        (state, _) => state.as_str().to_string(),
    }
}

pub fn list(json: bool) -> Result<()> {
    let index = index::read()?;
    let me = if codex_caller() { None } else { self_pane()? };
    let mut ordered: Vec<&Agent> = index.agents.iter().collect();
    ordered.sort_by(|a, b| {
        a.workspace
            .cmp(&b.workspace)
            .then_with(|| crate::orchestrators::project_order(a, b))
    });
    if json {
        let agents: Vec<serde_json::Value> = ordered
            .iter()
            .map(|a| {
                let mut v = serde_json::to_value(a).expect("agent serializes");
                v["self"] = (me.as_deref() == Some(a.pane.as_str())).into();
                v
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&agents)?);
        return Ok(());
    }
    if index.agents.is_empty() {
        println!("no agents running");
        return Ok(());
    }
    // One workspace needs no column; with more, agents are grouped by workspace.
    let workspaces = index.workspaces.len() > 1;
    let rows: Vec<Vec<String>> = ordered
        .iter()
        .map(|a| {
            let mark = if me.as_deref() == Some(a.pane.as_str()) {
                "*"
            } else {
                " "
            };
            let badge = if a.orchestrator {
                " [orchestrator]"
            } else {
                ""
            };
            let mut row = vec![format!("{mark}{}{badge}", a.name)];
            if workspaces {
                row.push(a.workspace.clone());
            }
            row.extend([
                a.kind.as_str().to_string(),
                state_label(a),
                a.location.clone(),
                display_parent(&index, a),
                home_relative(&a.cwd),
                a.title.clone(),
            ]);
            row
        })
        .collect();
    let mut header = vec![" NAME"];
    if workspaces {
        header.push("WORKSPACE");
    }
    header.extend(["KIND", "STATE", "WHERE", "PARENT", "CWD", "TASK"]);
    let header: Vec<String> = header.into_iter().map(String::from).collect();
    let mut widths = vec![0; header.len()];
    for row in std::iter::once(&header).chain(&rows) {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let last = header.len() - 1;
    for row in std::iter::once(&header).chain(&rows) {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(i, (cell, &w))| {
                if i == last {
                    cell.clone()
                } else {
                    format!("{cell:<w$}")
                }
            })
            .collect();
        println!("{}", line.join("  ").trim_end());
    }
    Ok(())
}

/// An agent's pane, or any pane by id: an agent that has not started yet (a trust prompt,
/// say) is not in the index but can still be read and answered.
fn pane_of(target: &str) -> Result<String> {
    let resolved = target_pane(target)?;
    let target = resolved.as_ref();
    let index = index::read()?;
    match find_agent(&index, target) {
        Ok(agent) => Ok(agent.pane.clone()),
        Err(_) if target.starts_with('%') => {
            Ok(
                tmux::run(&["display-message", "-p", "-t", target, "#{pane_id}"])?
                    .trim()
                    .to_string(),
            )
        }
        Err(e) => Err(e),
    }
}

pub fn read(target: &str, lines: u32) -> Result<()> {
    let screen = tmux::capture(&pane_of(target)?, false, Some(lines))?;
    println!("{}", screen.trim_end());
    Ok(())
}

pub fn send(
    target: &str,
    text: &str,
    answer: bool,
    wait: bool,
    timeout: Option<u64>,
) -> Result<()> {
    let index = index::read()?;
    let agent = find_agent(&index, target)?.clone();
    // Validate before loading a buffer or sending any input to the pane.
    match (agent.state, answer) {
        (State::Blocked, false) => bail!(
            "{} ({}) is waiting on a question or permission. Read it with `tmux-agent-plane read {}`; then answer with `tmux-agent-plane keys {} ...` or deliberately `tmux-agent-plane send {} --answer <text>`. Status messages must wait",
            agent.name,
            agent.pane,
            agent.name,
            agent.name,
            agent.name
        ),
        (State::Blocked, true) | (_, false) => {}
        (_, true) => bail!(
            "--answer requires a blocked target; {} ({}) is {}. Read it before deciding what to send",
            agent.name,
            agent.pane,
            agent.state.as_str()
        ),
    }
    let before = agent.completions;
    let sent_at = index::now_ms();
    paste(&agent.pane, text)?;
    if wait {
        let done = wait_for(&agent.pane, timeout, |a| {
            a.completions > before
                || (a.state == State::Blocked
                    && a.state_since >= sent_at
                    && (agent.state != State::Blocked || a.state_since > agent.state_since))
        })?;
        print_settled(&done);
    }
    Ok(())
}

/// Bracketed paste, then Enter, so multi-line prompts arrive as one message.
fn paste(pane: &str, text: &str) -> Result<()> {
    let buffer = format!("tmux-agent-plane-{}", std::process::id());
    tmux::run_with_stdin(&["load-buffer", "-b", &buffer, "-"], text)?;
    tmux::run(&["paste-buffer", "-p", "-d", "-b", &buffer, "-t", pane])?;
    // Agents read a paste and an Enter that arrive together as one paste.
    std::thread::sleep(Duration::from_millis(300));
    tmux::run(&["send-keys", "-t", pane, "Enter"])?;
    Ok(())
}

/// Names are one word, unique, and never look like a pane id.
pub(crate) fn check_name(index: &Index, name: &str, pane: Option<&str>) -> Result<()> {
    if name.is_empty() || name.chars().any(char::is_whitespace) || name.starts_with('%') {
        bail!("agent names are one word, without spaces, not starting with %: {name:?}");
    }
    if let Some(other) = index
        .agents
        .iter()
        .find(|a| a.name == name && Some(a.pane.as_str()) != pane)
    {
        bail!(
            "{name:?} is already the name of the agent in {}",
            other.pane
        );
    }
    Ok(())
}

/// Name an agent. The name lives in its pane, so it lasts as long as the pane.
pub fn set_name(target: &str, name: &str) -> Result<Agent> {
    let index = index::read()?;
    let agent = find_agent(&index, target)?.clone();
    check_name(&index, name, Some(&agent.pane))?;
    tmux::run(&[
        "set-option",
        "-p",
        "-t",
        &agent.pane,
        "@agent-plane-name",
        name,
    ])?;
    Ok(agent)
}

pub fn rename(target: &str, name: &str) -> Result<()> {
    let agent = set_name(target, name)?;
    println!("{} ({}) is now {name}", agent.name, agent.pane);
    Ok(())
}

pub fn keys(target: &str, keys: &[String]) -> Result<()> {
    let pane = pane_of(target)?;
    let mut args = vec!["send-keys", "-t", pane.as_str()];
    args.extend(keys.iter().map(String::as_str));
    tmux::run(&args)?;
    Ok(())
}

/// Show an agent on the user's screen. Viewing it marks a `done` agent seen.
pub fn focus(target: &str) -> Result<()> {
    let index = index::read()?;
    let agent = find_agent(&index, target)?;
    tmux::jump(&agent.session, &agent.window, &agent.pane)
}

/// Close an agent's pane, ending the agent and its shell.
pub fn kill(target: &str) -> Result<()> {
    let index = index::read()?;
    let agent = find_agent(&index, target)?;
    kill_pane(&agent.pane)?;
    println!("killed {} ({})", agent.name, agent.pane);
    Ok(())
}

pub fn move_agent(target: &str, session: &str) -> Result<()> {
    let index = index::read()?;
    let agent = find_agent(&index, target)?;
    let location = sessions::move_agent(agent, session)?;
    println!("{} {} {location}", agent.name, agent.pane);
    Ok(())
}

/// The single close operation shared by the CLI and the sidebar's confirmed action.
/// tmux removes a window/session naturally only when its last pane/window is gone.
pub fn kill_pane(pane: &str) -> Result<()> {
    tmux::run(&["kill-pane", "-t", pane]).map(drop)
}

pub fn wait(target: &str, timeout: Option<u64>) -> Result<()> {
    let index = index::read()?;
    let pane = find_agent(&index, target)?.pane.clone();
    let done = wait_for(&pane, timeout, |a| a.state != State::Working)?;
    print_settled(&done);
    Ok(())
}

fn print_settled(agent: &Agent) {
    println!("{} {}: {}", agent.name, state_label(agent), agent.title);
}

fn wait_for(pane: &str, timeout: Option<u64>, settled: impl Fn(&Agent) -> bool) -> Result<Agent> {
    let deadline = timeout.map(|s| Instant::now() + Duration::from_secs(s));
    loop {
        let index = index::read()?;
        let Some(agent) = index.agents.iter().find(|a| a.pane == pane) else {
            bail!("agent in pane {pane} exited");
        };
        if settled(agent) {
            return Ok(agent.clone());
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            bail!(
                "timed out after {}s; {} is {}",
                timeout.expect("deadline implies timeout"),
                agent.name,
                state_label(agent)
            );
        }
        std::thread::sleep(POLL);
    }
}

pub struct Spawn {
    pub kind: Kind,
    pub placement: Placement,
    pub session: Option<String>,
    /// The workspace a new session joins.
    pub workspace: Option<String>,
    pub cwd: Option<PathBuf>,
    pub name: Option<String>,
    /// Optional known Codex caller name. Other callers are identified by their pane.
    pub parent: Option<String>,
    pub task: Option<String>,
    pub agent_args: Vec<String>,
    pub wait: bool,
    pub timeout: Option<u64>,
}

pub fn spawn(mut s: Spawn) -> Result<()> {
    s.agent_args = crate::autoname_config::read()?.spawn_args(s.kind, s.agent_args)?;
    // Validate the interactive launch before creating a pane or contacting tmux.
    if matches!(s.kind, Kind::Agy | Kind::Fx)
        && s.task.as_deref().is_none_or(|task| task.trim().is_empty())
    {
        bail!(
            "{} publishes no state until its first turn; give spawn a task",
            s.kind.as_str()
        );
    }
    let launch = (s.kind.adapter().launch)(s.task.as_deref(), &s.agent_args)?;
    validate_session_placement(s.placement, s.session.as_deref())?;
    if s.workspace.is_some() && !matches!(s.placement, Placement::Session) {
        bail!("--workspace names the workspace of a new session; it requires --in session");
    }
    let index = index::read()?;
    if let Some(name) = &s.name {
        check_name(&index, name, None)?;
    }
    let cwd = match s.cwd {
        Some(dir) => dir,
        None => std::env::current_dir()?,
    };
    let cwd = cwd.canonicalize()?;
    let cwd = cwd.to_str().expect("cwd is UTF-8");
    let me = if codex_caller() {
        if matches!(s.placement, Placement::Pane) {
            bail!(
                "cannot identify the Codex caller's pane for --in pane; use --in window or --in session"
            );
        }
        None
    } else {
        self_pane()?
    };
    let parent = spawn_parent(
        codex_caller(),
        me.as_deref(),
        s.parent.as_deref(),
        &index.agents,
    )?;

    if codex_caller() && parent.is_none() {
        eprintln!(
            "caller identity unavailable; spawning an independent agent with no recorded parent"
        );
    }

    // Pass the command as argv to an interactive login shell. Shell startup finishes
    // before -c is evaluated; no terminal input can race startup or hit its line limit.
    let destination = if matches!(s.placement, Placement::Window) {
        s.session
            .as_deref()
            .map(sessions::destination)
            .transpose()?
    } else {
        None
    };
    let shell = tmux::default_shell(destination.as_deref().or(me.as_deref()))?;
    let command = shell_launch(&shell, launch.command, &launch.args);
    let shell_args = [shell.as_str(), "-ilc", command.as_str()];
    let pane = match (s.placement, &me) {
        (Placement::Pane, None) => {
            bail!("--in pane splits the caller's pane, so it must run inside tmux")
        }
        (Placement::Pane, Some(me)) => tmux::run(&[
            "split-window",
            "-d",
            "-h",
            "-P",
            "-F",
            "#{pane_id}",
            "-c",
            cwd,
            "-t",
            me,
            shell_args[0],
            shell_args[1],
            shell_args[2],
        ])?,
        (Placement::Window, _) => {
            // `session_id:` puts the window at the next free index of the caller's session.
            let session = match (destination, &me) {
                (Some(id), _) => Some(format!("{id}:")),
                (None, Some(me)) => Some(format!(
                    "{}:",
                    tmux::run(&["display-message", "-p", "-t", me, "#{session_id}"])?.trim()
                )),
                (None, None) => None,
            };
            let mut args = vec!["new-window", "-d", "-P", "-F", "#{pane_id}", "-c", cwd];
            if let Some(session) = &session {
                args.extend(["-t", session]);
            }
            if let Some(name) = &s.name {
                args.extend(["-n", name]);
            }
            args.extend(shell_args);
            tmux::run(&args)?
        }
        (Placement::Session, _) => {
            // A new session joins the workspace of the agent starting it, or the one named.
            let creator = parent
                .as_ref()
                .and_then(|pane| index.agents.iter().find(|a| &a.pane == pane));
            let workspace = crate::workspaces::for_new(s.workspace.as_deref(), creator, &index)?;
            let mut args = vec![
                "new-session",
                "-d",
                "-P",
                "-F",
                "#{session_id} #{pane_id}",
                "-c",
                cwd,
            ];
            if let Some(name) = s.session.as_ref().or(s.name.as_ref()) {
                args.extend(["-s", name]);
            }
            args.extend(shell_args);
            let created = tmux::run(&args)?;
            let (session, pane) = created
                .trim()
                .split_once(' ')
                .with_context(|| format!("unexpected new-session output {created:?}"))?;
            crate::workspaces::assign(session, &workspace)?;
            pane.to_owned()
        }
    };
    let pane = pane.trim().to_string();
    tmux::mark_placed(&pane)?;

    let explicit_name = s.name.is_some();
    let name = s
        .name
        .unwrap_or_else(|| format!("{}-{}", s.kind.as_str(), pane.trim_start_matches('%')));
    // An unset option preserves default-name provenance for optional AI naming.
    if explicit_name {
        tmux::run(&["set-option", "-p", "-t", &pane, "@agent-plane-name", &name])?;
    }
    if let Some(parent) = &parent {
        tmux::run(&[
            "set-option",
            "-p",
            "-t",
            &pane,
            crate::links::OPTION,
            parent,
        ])?;
    }

    let started = Instant::now();
    let agent = loop {
        // The shell can launch before pane metadata is set. Wait for the daemon
        // to publish the assigned identity, not its earlier default-name snapshot.
        if let Some(agent) = index::read()?.agents.into_iter().find(|a| {
            a.pane == pane
                && a.name == name
                && parent
                    .as_ref()
                    .is_none_or(|parent| a.parent.as_ref() == Some(parent))
        }) {
            break agent;
        }
        let dead = tmux::run(&["display-message", "-p", "-t", &pane, "#{pane_dead}"])
            .with_context(|| {
                format!("spawn shell or agent exited in pane {pane} before detection")
            })?;
        if dead.trim() == "1" {
            bail!("spawn shell or agent exited in pane {pane} before detection");
        }
        if started.elapsed() > SPAWN_DETECT_TIMEOUT {
            bail!(
                "{} did not start in pane {pane} within {}s. It may be showing a prompt such as \
                 folder trust: see it with `tmux-agent-plane read {pane}` and answer with \
                 `tmux-agent-plane keys {pane} ...`",
                s.kind.as_str(),
                SPAWN_DETECT_TIMEOUT.as_secs()
            );
        }
        std::thread::sleep(POLL);
    };
    println!("{} {} {}", agent.name, agent.pane, agent.location);

    if s.wait {
        let has_task = s.task.is_some();
        let done = wait_for(&pane, s.timeout, |a| {
            if has_task {
                a.completions >= 1 || a.state == State::Blocked
            } else {
                a.state != State::Working
            }
        })?;
        print_settled(&done);
    }
    Ok(())
}

/// Start an interactive agent in a new background window of an existing session, for a person to
/// work in. Returns the window and pane ids.
/// The pane of the agent a spawn records as its parent. A caller that is not an agent (a shell)
/// records none. Codex can supply a known name with `--parent`, or delegate independently.
fn spawn_parent(
    codex: bool,
    me: Option<&str>,
    named: Option<&str>,
    agents: &[Agent],
) -> Result<Option<String>> {
    match (codex, named) {
        (true, None) => Ok(None),
        (true, Some(name)) => {
            let Some(agent) = agents.iter().find(|a| a.name == name) else {
                bail!("--parent {name}: no agent has that name");
            };
            if agent.kind != Kind::Codex {
                bail!(
                    "--parent {name} is a {} agent, but the caller is Codex",
                    agent.kind.as_str()
                );
            }
            Ok(Some(agent.pane.clone()))
        }
        (false, Some(_)) => {
            bail!("--parent is only for Codex callers: this caller's pane already identifies it")
        }
        (false, None) => Ok(me
            .filter(|me| agents.iter().any(|a| a.pane == *me))
            .map(str::to_string)),
    }
}

pub fn open_agent_window(kind: Kind, session: &str, cwd: &str) -> Result<(String, String)> {
    let args = crate::autoname_config::read()?.launch_args(kind);
    let launch = (kind.adapter().launch)(None, &args)?;
    let cwd = std::path::Path::new(cwd).canonicalize()?;
    let cwd = cwd.to_str().expect("cwd is UTF-8");
    let shell = tmux::default_shell(Some(session))?;
    let command = shell_launch(&shell, launch.command, &launch.args);
    let target = format!("{session}:");
    let output = tmux::run(&[
        "new-window",
        "-d",
        "-P",
        "-F",
        "#{window_id} #{pane_id}",
        "-c",
        cwd,
        "-t",
        &target,
        &shell,
        "-ilc",
        &command,
    ])?;
    let (window, pane) = output
        .trim()
        .split_once(' ')
        .context("unexpected new-window output")?;
    tmux::mark_placed(pane)?;
    Ok((window.to_string(), pane.to_string()))
}

fn validate_session_placement(placement: Placement, session: Option<&str>) -> Result<()> {
    if let Some(session) = session {
        match placement {
            Placement::Pane => bail!("--session requires --in window or --in session"),
            Placement::Session => sessions::validate_name(session)?,
            Placement::Window => {}
        }
    }
    Ok(())
}

/// Keep the command name literal so interactive aliases/functions apply. Arguments
/// are shell data, and after the agent returns a fresh login shell owns the terminal.
pub(crate) fn shell_launch(shell: &str, command: &str, args: &[String]) -> String {
    let mut script = command_line(command, args);
    script.push_str("\nexec ");
    script.push_str(&shell_quote(shell));
    script.push_str(" -il");
    script
}

/// The command name literal, so interactive aliases and functions apply; arguments as shell data.
pub(crate) fn command_line(command: &str, args: &[String]) -> String {
    let mut line = command.to_owned();
    for arg in args {
        line.push(' ');
        line.push_str(&shell_quote(arg));
    }
    line
}

pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_session_placement_is_unambiguous() {
        assert!(validate_session_placement(Placement::Pane, Some("api")).is_err());
        assert!(validate_session_placement(Placement::Window, Some("existing.name")).is_ok());
        assert!(validate_session_placement(Placement::Session, Some("new.name")).is_err());
        assert!(validate_session_placement(Placement::Session, Some("new-api")).is_ok());
    }
    #[test]
    fn launch_arguments_round_trip_through_shell() {
        // Exercise the generated shell program, including newlines, command
        // substitution syntax, empty arguments and a task beyond terminal line limits.
        let args = vec![
            String::new(),
            "quotes '\" $HOME $(exit 37) `exit 38`; | & <> \\ \t\nnext line\n".into(),
            "é漢🙂".repeat(3000),
        ];
        let script = shell_launch("/usr/bin/true", "printf '%s\\0'", &args);
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success());
        let expected: Vec<u8> = args
            .iter()
            .flat_map(|arg| arg.bytes().chain(std::iter::once(0)))
            .collect();
        assert_eq!(output.stdout, expected);
    }

    #[test]
    fn agent_args_reach_every_kind_verbatim_before_the_task() {
        use clap::ValueEnum;
        let agent_args = vec![
            "-c".to_string(),
            "model_reasoning_effort=\"medium\"".into(),
            "it's $HOME".into(),
        ];
        for kind in Kind::value_variants() {
            let launch = (kind.adapter().launch)(Some("-task"), &agent_args).unwrap();
            assert_eq!(launch.args[..agent_args.len()], agent_args[..]);
            assert_eq!(launch.args.last().unwrap(), "-task");
            let script = shell_launch("/usr/bin/true", "printf '%s\\0'", &launch.args);
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &script])
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(output.status.success());
            let expected: Vec<u8> = launch
                .args
                .iter()
                .flat_map(|arg| arg.bytes().chain(std::iter::once(0)))
                .collect();
            assert_eq!(output.stdout, expected);
        }
    }

    #[test]
    fn spawn_records_proven_or_explicit_parents_and_allows_independent_codex() {
        let mut lead = crate::links::tests::agent("%1");
        lead.name = "lead".into();
        let mut reviewer = crate::links::tests::agent("%2");
        reviewer.name = "reviewer".into();
        reviewer.kind = Kind::Codex;
        let mut other = crate::links::tests::agent("%3");
        other.name = "other-codex".into();
        other.kind = Kind::Codex;
        let agents = [lead, reviewer, other];
        let parent = |codex, me, named| spawn_parent(codex, me, named, &agents);
        assert_eq!(
            parent(false, Some("%1"), None).unwrap().as_deref(),
            Some("%1")
        );
        // A shell is not an agent, and outside tmux there is no caller.
        assert_eq!(parent(false, Some("%9"), None).unwrap(), None);
        assert_eq!(parent(false, None, None).unwrap(), None);
        assert!(parent(false, Some("%1"), Some("lead")).is_err());
        assert_eq!(
            parent(true, None, Some("reviewer")).unwrap().as_deref(),
            Some("%2")
        );
        assert_eq!(parent(true, None, None).unwrap(), None);
        // Even a real indexed pane inherited from a shared server proves no parent.
        assert_eq!(parent(true, Some("%2"), None).unwrap(), None);
        assert!(parent(true, None, Some("lead")).is_err());
        assert!(parent(true, None, Some("nobody")).is_err());
    }

    #[test]
    fn codex_never_uses_inherited_tmux_pane() {
        assert!(resolve_caller(true, Some("%14".into())).is_err());
        assert!(resolve_caller(true, None).is_err());
        assert_eq!(
            resolve_caller(false, Some("%7".into())).unwrap(),
            Some("%7".into())
        );
        assert_eq!(resolve_caller(false, None).unwrap(), None);
    }
}
