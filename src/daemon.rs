//! The watcher: once a second, detect agents, track done/seen, write the index,
//! update the status bar and notify on transitions.

use crate::agents::{ProcessTable, RawState};
use crate::detect::{self, Detected};
use crate::diagnostics::{self, Active, Batch, Issue};
use crate::fit::Fit;
use crate::index::{self, Agent, Index, RecentEvent, State, WindowView, Workspace};
use crate::links;
use crate::popup::{self, Announcements};
use crate::tmux;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const TICK: Duration = Duration::from_secs(1);

/// tmux option holding the status bar segment. Put `#{@agent_plane_status}` in `status-right`.
const STATUS_OPTION: &str = "@agent_plane_status";

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

/// Set by `wake` to end the wait between ticks early.
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Called by the lifecycle worker's signal/control handlers.
pub fn request_shutdown() {
    SHUTDOWN.store(true, Ordering::Relaxed);
}

/// Run the next tick now, for a change people wait to see, such as turning the global keys off.
pub fn wake() {
    let (woken, wait) = &WAKE;
    *woken.lock().unwrap_or_else(|e| e.into_inner()) = true;
    wait.notify_one();
}

/// Wait out the tick, or until `wake`.
fn wait_tick() {
    let (woken, wait) = &WAKE;
    let guard = woken.lock().unwrap_or_else(|e| e.into_inner());
    let (mut guard, _) = wait
        .wait_timeout_while(guard, TICK, |woken| !*woken)
        .unwrap_or_else(|e| e.into_inner());
    *guard = false;
}

/// Persist and surface a fatal daemon/lifecycle error without desktop notification recursion.
pub fn report_fatal(error: &anyhow::Error) -> Result<()> {
    let path = diagnostics::log_path()?;
    let reason = format!("{error:#}");
    let persistence = diagnostics::record("fatal", &reason);
    let _ = tmux::run(&[
        "set-option",
        "-g",
        STATUS_OPTION,
        "#[fg=#f38ba8]⚠ daemon stopped; see daemon.log#[default] ",
    ]);
    // Each session's own status would hide the global one.
    if let Ok(sessions) = tmux::run(&["list-sessions", "-F", "#{session_id}"]) {
        let unset: Vec<_> = sessions
            .lines()
            .map(|id| {
                (
                    id.to_owned(),
                    ["set-option", "-u", "-t", id, STATUS_OPTION]
                        .map(String::from)
                        .to_vec(),
                )
            })
            .collect();
        let _ = tmux::for_each(&unset);
    }
    if let Ok(clients) = tmux::clients() {
        for client in clients {
            // The popup outlives the exiting daemon and is shown at once: nothing will retry it.
            let _ = popup::show(
                &client.name,
                &format!(
                    "tmux-agent-plane stopped: {reason}; log: {}",
                    path.display()
                ),
            );
        }
    }
    persistence
}

pub fn run() -> Result<()> {
    let path = diagnostics::log_path()?;
    if let Err(error) = run_inner() {
        return match report_fatal(&error) {
            Ok(()) => Err(error.context(format!("daemon stopped; see {}", path.display()))),
            Err(log_error) => Err(error.context(format!(
                "daemon stopped; could not persist reason to {}: {log_error:#}",
                path.display()
            ))),
        };
    }
    Ok(())
}

fn assign_project_slots(agents: &mut [Agent], previous: &HashMap<String, Agent>) {
    use std::collections::{BTreeMap, BTreeSet};
    let mut projects = BTreeMap::new();
    for a in agents.iter() {
        projects.insert((a.workspace.clone(), a.session.clone()), None);
    }
    let mut used = HashMap::<String, BTreeSet<usize>>::new();
    for a in previous.values() {
        if let Some(slot) = a.project_slot
            && let Some(entry) = projects.get_mut(&(a.workspace.clone(), a.session.clone()))
        {
            *entry = Some(slot);
            used.entry(a.workspace.clone()).or_default().insert(slot);
        }
    }
    for ((workspace, _), slot) in &mut projects {
        slot.get_or_insert_with(|| {
            let taken = used.entry(workspace.clone()).or_default();
            let free = (0..).find(|i| !taken.contains(i)).unwrap();
            taken.insert(free);
            free
        });
    }
    for a in agents {
        a.project_slot = projects[&(a.workspace.clone(), a.session.clone())];
    }
}

fn run_inner() -> Result<()> {
    let dir = index::state_dir()?;
    std::fs::create_dir_all(&dir).context("creating daemon state directory")?;
    let lock = File::create(dir.join("daemon.lock")).context("opening daemon lock")?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::WouldBlock {
            diagnostics::record("daemon", "watcher skipped: daemon.lock is already owned")?;
            return Ok(());
        }
        return Err(error).context("locking daemon index");
    }
    diagnostics::record("daemon", "active")?;
    let previous = index::read_any()?;
    let mut workspaces = crate::workspaces::Tracker::start(previous.as_ref());
    let mut cleanup =
        crate::cleanup::Runtime::restore(previous.as_ref().and_then(|i| i.cleanup.clone()));
    let mut order = previous.as_ref().map_or_else(Vec::new, |i| i.order.clone());
    let mut last_agent = previous.as_ref().and_then(|i| i.last_agent.clone());
    let mut prev: HashMap<String, Agent> = previous
        .map(|i| i.agents.into_iter().map(|a| (a.pane.clone(), a)).collect())
        .unwrap_or_default();
    let mut presentation = Presentation::default();
    let mut active = Active::default();
    let mut notifications = Notifications::default();
    let mut recent_event: Option<RecentEvent> = None;
    // Diagnostic announcements use only tmux and are never sent through notification retry.
    let mut announcements = Announcements::default();
    // Optional naming runs outside tmux and never blocks this loop.
    let mut auto_name = None;
    let mut fit = Fit::default();
    let mut placer = crate::projects::Placer::default();
    let mut tasks = crate::tasks::Tracker::default();
    let mut roster = crate::restore::Recorder::start()?;

    loop {
        if SHUTDOWN.load(Ordering::Relaxed) {
            return Ok(());
        }
        // Stamp the index before reading anything, so `updated_at` never postdates what it says:
        // a sidebar compares it with the moment of a key press.
        let now = index::now_ms();
        let mut snapshot = tmux::snapshot().context("listing tmux panes")?;
        // First, so every session and agent below has its workspace.
        let workspace = workspaces.tick(&mut snapshot);
        let tmux::Snapshot {
            panes,
            geometry,
            keys,
            ..
        } = snapshot;
        let before = prev.clone();
        // A shared process-table failure invalidates the whole scan and is fatal.
        let processes = ProcessTable::load().context("loading process table")?;
        let detected = detect::detect_with(&panes, &processes);
        let pids: HashMap<String, i32> = detected
            .values
            .iter()
            .map(|d| (d.pane.id.clone(), d.pid))
            .collect();
        let batch = fold(&mut prev, detected, &panes, now);
        let mut agents = batch.values;
        assign_project_slots(&mut agents, &before);
        let mut issues = batch.issues;
        issues.extend(workspace.issues);
        issues.extend(links::resolve(&mut agents, &pids, &panes, |pane, link| {
            match link {
                Some(link) => tmux::run(&["set-option", "-p", "-t", pane, links::OPTION, link]),
                None => tmux::run(&["set-option", "-pu", "-t", pane, links::OPTION]),
            }
            .map(drop)
        }));
        for agent in &agents {
            if let Some(kept) = prev.get_mut(&agent.pane) {
                kept.project_slot = agent.project_slot;
                kept.parent.clone_from(&agent.parent);
                kept.parent_ended = agent.parent_ended;
            }
        }
        issues.extend(crate::orchestrators::resolve(&mut agents, &panes, &issues));
        issues.extend(crate::autoname::tick(&mut auto_name, &agents, &panes, now));
        issues.extend(cleanup.tick()?);
        order = next_order(order, &agents, &panes);
        last_agent = last_used(last_agent, &before, &agents, &panes);
        recent_event = recent_event.filter(|event| event.is_live(now));
        for agent in &agents {
            if let Some(message) = transition_message(
                before.get(&agent.pane).filter(|a| a.kind == agent.kind),
                agent,
            ) {
                recent_event = RecentEvent::new(agent, now);
                notifications.push(&agent.name, &message);
            }
        }
        if !notifications.pending.is_empty() {
            match crate::autoname_config::read() {
                Ok(config) => issues.extend(notifications.deliver(&config)),
                Err(error) => issues.push(Issue::new("notification:config", error)),
            }
        }
        // A failed popup is retried while its client is idle. Its failure never announces itself.
        issues.extend(announcements.deliver());
        let mut tasks = tasks.tick(&panes, &processes, now);
        issues.extend(tasks.issues);
        issues.extend(workspaces.label_tasks(&mut tasks.values));
        let clean = !issues
            .iter()
            .any(|i| i.component.starts_with("scan:") || i.component.starts_with("advance:"));
        issues.extend(
            crate::history::RECORDER
                .lock()
                .unwrap()
                .tick(&agents, clean, now),
        );
        let restore = roster.tick(&agents, &panes, &geometry, &tasks.values, clean, now);
        issues.extend(restore.issues);
        let views = windows(&panes);
        issues.extend(fit.tick(&views, &geometry));
        // Index persistence remains fatal and independent of status presentation.
        index::write(&Index {
            updated_at: now,
            agents: agents.clone(),
            recent_event: recent_event.clone(),
            windows: views,
            order: order.clone(),
            last_agent: last_agent.clone(),
            tasks: tasks.values,
            pending_restore: restore.pending,
            global_keys: keys.clone(),
            workspaces: workspace.workspaces.clone(),
            workspace: workspace.current.clone(),
            cleanup: cleanup.status.clone(),
        })
        .context("writing agent index")?;
        // Last, so everything above saw one consistent placement of the agents.
        issues.extend(placer.tick(&agents, &panes)?);
        // Use the last diagnostic snapshot for presentation, then fold this attempt's issues
        // exactly once. A new fault/recovery reaches the status on the next tick.
        let segments = status_segments(
            &(active.status() + &crate::restore::status(restore.pending) + &keys_status(&keys)),
            &agents,
            &workspace.workspaces,
            &workspace.current,
        );
        issues.extend(presentation.update(&segments));
        let changes = active.update(&issues)?;
        let changes: Vec<_> = changes
            .into_iter()
            .filter(|message| !message.starts_with("diagnostics:tmux:"))
            .collect();
        if !changes.is_empty() {
            announcements.push(format!(
                "tmux-agent-plane: {}; log: {}",
                changes.join("; "),
                diagnostics::log_path()?.display()
            ))?;
        }
        wait_tick();
    }
}

/// One record per window, read from its active pane: tmux keeps exactly one per window.
fn windows(panes: &[tmux::Pane]) -> Vec<WindowView> {
    panes
        .iter()
        .filter(|pane| pane.active)
        .map(|pane| WindowView {
            id: pane.window.clone(),
            active_pane: pane.id.clone(),
            viewed: pane.viewed,
            sidebar: panes
                .iter()
                .find(|p| p.window == pane.window && p.sidebar)
                .map(|p| p.id.clone()),
            workspace: pane.workspace.clone(),
        })
        .collect()
}

/// Rows never move: arrivals append. A live pane keeps its place while its agent is away, so an
/// agent withdrawn by a brief scan fault returns to the same row.
fn next_order(mut order: Vec<String>, agents: &[Agent], panes: &[tmux::Pane]) -> Vec<String> {
    order.retain(|pane| panes.iter().any(|p| &p.id == pane));
    for agent in agents {
        if !order.contains(&agent.pane) {
            order.push(agent.pane.clone());
        }
    }
    order
}

/// The agent a client arrived at most recently. Several clients take turns by arrival, so one
/// staying put never takes it back from another that has moved.
fn last_used(
    last: Option<String>,
    before: &HashMap<String, Agent>,
    agents: &[Agent],
    panes: &[tmux::Pane],
) -> Option<String> {
    let visible = || agents.iter().filter(|a| a.visible);
    visible()
        .find(|a| !before.get(&a.pane).is_some_and(|b| b.visible))
        .map(|a| a.pane.clone())
        .or_else(|| last.filter(|pane| panes.iter().any(|p| &p.id == pane)))
        .or_else(|| visible().next().map(|a| a.pane.clone()))
}

/// The status bar text for each session (`Some(id)`), and the global text (`None`) a session
/// shows until it has a workspace.
type Segments = Vec<(Option<String>, String)>;

/// Status writes and client refreshes are presentation; none can invalidate tracking.
#[derive(Default)]
struct Presentation {
    completed: Option<Segments>,
}

impl Presentation {
    fn update(&mut self, segments: &Segments) -> Vec<Issue> {
        self.update_with(
            segments,
            set_status,
            || Ok(tmux::clients()?.into_iter().map(|c| c.name).collect()),
            |client| tmux::run(&["refresh-client", "-S", "-t", client]).map(|_| ()),
        )
    }

    fn update_with(
        &mut self,
        segments: &Segments,
        mut set_status: impl FnMut(&Segments) -> Result<()>,
        mut clients: impl FnMut() -> Result<Vec<String>>,
        mut refresh: impl FnMut(&str) -> Result<()>,
    ) -> Vec<Issue> {
        // Only what changed is written.
        let changed: Segments = segments
            .iter()
            .filter(|segment| {
                self.completed
                    .as_ref()
                    .is_none_or(|completed| !completed.contains(segment))
            })
            .cloned()
            .collect();
        if changed.is_empty() {
            return Vec::new();
        }
        let mut issues = Vec::new();
        if let Err(error) = set_status(&changed) {
            issues.push(Issue::new("presentation:status", error));
        }
        match clients() {
            Ok(clients) => {
                for client in clients {
                    if let Err(error) = refresh(&client) {
                        issues.push(Issue::new(format!("presentation:refresh:{client}"), error));
                    }
                }
            }
            Err(error) => issues.push(Issue::new("presentation:clients", error)),
        }
        // An incomplete attempt is retried even when the requested segments stay unchanged.
        self.completed = issues.is_empty().then(|| segments.clone());
        issues
    }
}

/// The global text, then each session's, in one tmux process each.
fn set_status(segments: &Segments) -> Result<()> {
    let mut sessions = Vec::new();
    for (session, segment) in segments {
        match session {
            None => tmux::run(&["set-option", "-g", STATUS_OPTION, segment]).map(drop)?,
            Some(id) => sessions.push((
                id.clone(),
                ["set-option", "-t", id, STATUS_OPTION, segment]
                    .map(String::from)
                    .to_vec(),
            )),
        }
    }
    tmux::for_each(&sessions)
}

/// Retain last good counters/unseen state only internally while their live pane is faulted.
/// The public batch contains exclusively agents observed successfully on this tick.
fn fold(
    previous: &mut HashMap<String, Agent>,
    mut batch: Batch<Detected>,
    panes: &[tmux::Pane],
    now: u64,
) -> Batch<Agent> {
    batch.values.sort_by(|a, b| {
        (&a.pane.session, a.pane.window_index, a.pane.pane_index).cmp(&(
            &b.pane.session,
            b.pane.window_index,
            b.pane.pane_index,
        ))
    });
    let mut result = Batch {
        values: Vec::new(),
        issues: batch.issues,
    };
    let mut next = HashMap::new();
    for d in batch.values {
        let pane = d.pane.id.clone();
        let kind = d.kind;
        let before = previous.get(&pane).filter(|a| a.kind == kind);
        match advance(before, d, now) {
            Ok(agent) => {
                next.insert(pane, agent.clone());
                result.values.push(agent);
            }
            Err(error) => {
                result.issues.push(Issue::new(
                    format!("advance:{}:{pane}", kind.as_str()),
                    error,
                ));
                if let Some(before) = before {
                    next.insert(pane, before.clone());
                }
            }
        }
    }
    for (pane, agent) in previous.drain() {
        if panes.iter().any(|p| p.id == pane)
            && result.issues.iter().any(|e| {
                e.component == format!("scan:{}", agent.kind.as_str())
                    || e.component == format!("scan:{}:{pane}", agent.kind.as_str())
            })
        {
            next.entry(pane).or_insert(agent);
        }
    }
    *previous = next;
    result
}

/// Fold one tick of detection into an agent's record.
///
/// A turn that ends while nobody is looking makes the agent `Done`; it becomes `Idle` once its
/// pane is on screen.
fn advance(before: Option<&Agent>, d: Detected, now: u64) -> Result<Agent> {
    let was_working = before.is_some_and(|a| a.state == State::Working);
    let completed = match (d.completed_turns, d.completion_epoch.as_deref()) {
        (Some(current), Some(epoch)) if !epoch.is_empty() => match before
            .filter(|a| a.completion_epoch == d.completion_epoch)
            .and_then(|a| a.reported_completions)
        {
            Some(previous) => current
                .checked_sub(previous)
                .context("agent completion counter regressed within a publisher lifetime")?,
            None => current,
        },
        (None, None) => u64::from(was_working && d.state == RawState::Idle),
        _ => bail!("agent completion counter requires a nonempty publisher epoch"),
    };
    let completions = before
        .map_or(0, |a| a.completions)
        .checked_add(completed)
        .context("agent completion count overflowed")?;
    let unseen = before.is_some_and(|a| a.state == State::Done) || completed > 0;
    let state = match State::from(d.state) {
        State::Idle if unseen && !d.pane.visible() => State::Done,
        other => other,
    };
    // Some agents temporarily replace their task title while waiting.
    let title = match before {
        Some(a) if d.preserve_title => a.title.clone(),
        _ => d.title,
    };
    let visible = d.pane.visible();
    let name = if d.pane.name.is_empty() {
        format!("{}-{}", d.kind.as_str(), d.pane.id.trim_start_matches('%'))
    } else {
        d.pane.name.clone()
    };
    Ok(Agent {
        name,
        location: d.pane.location(),
        pane: d.pane.id,
        kind: d.kind,
        state,
        detail: d.detail,
        title,
        workspace: d.pane.workspace,
        session: d.pane.session,
        window: d.pane.window,
        cwd: d.pane.cwd,
        // Set from the pane's link by `links::resolve`, once the tick has every agent.
        parent: None,
        parent_ended: false,
        orchestrator: false,
        process_id: d.pid,
        session_id: d.session_id,
        state_since: match before {
            Some(a) if a.state == state => a.state_since,
            _ => now,
        },
        completions,
        reported_completions: d.completed_turns,
        completion_epoch: d.completion_epoch,
        project_slot: None,
        visible,
    })
}

fn transition_message(before: Option<&Agent>, agent: &Agent) -> Option<String> {
    let before = before?;
    // Durable publishers can complete another turn between polls while still unseen/Done.
    // Footer and desktop delivery share this policy so neither loses that completion.
    let completed_again = agent.state == State::Done && agent.completions > before.completions;
    if (before.state == agent.state && !completed_again) || agent.visible {
        return None;
    }
    match agent.state {
        State::Done => Some(format!("finished: {}", agent.title)),
        State::Blocked => Some(format!(
            "needs you: {}",
            agent.detail.as_deref().unwrap_or(&agent.title)
        )),
        State::Working | State::Idle => None,
    }
}

struct Notification {
    name: String,
    message: String,
}
#[derive(Default)]
struct Notifications {
    pending: Vec<Notification>,
}
impl Notifications {
    fn push(&mut self, name: &str, message: &str) {
        self.pending.push(Notification {
            name: name.into(),
            message: message.into(),
        });
    }
    fn deliver(&mut self, config: &crate::autoname_config::Config) -> Vec<Issue> {
        if config.mute_desktop_notifications {
            self.pending.clear();
            return Vec::new();
        }
        self.deliver_with(|n| system_notification(&n.name, &n.message))
    }
    fn deliver_with(&mut self, mut send: impl FnMut(&Notification) -> Result<()>) -> Vec<Issue> {
        let mut issues = Vec::new();
        self.pending.retain(|notification| {
            if let Err(error) = send(notification) {
                issues.push(Issue::new("notification:desktop", error));
                true
            } else {
                false
            }
        });
        issues
    }
}

#[cfg(target_os = "macos")]
fn system_notification(name: &str, message: &str) -> Result<()> {
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        quote(message),
        quote(name)
    );
    let output = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .context("failed to execute osascript")?;
    if !output.status.success() {
        bail!(
            "osascript notification failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn system_notification(name: &str, message: &str) -> Result<()> {
    let output = Command::new("notify-send")
        .args([name, message])
        .output()
        .context("failed to execute notify-send")?;
    if !output.status.success() {
        bail!(
            "notify-send failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// While the global keys are off, say so and how to turn them back on.
fn keys_status(keys: &tmux::GlobalKeys) -> String {
    if !keys.off {
        return String::new();
    }
    match &keys.toggle {
        Some(key) => {
            format!("#[fg=#f9e2af]Agent Plane keys off · prefix {key} to enable#[default] ")
        }
        None => "#[fg=#f9e2af]Agent Plane keys off#[default] ".into(),
    }
}

/// Every session's status bar shows its own workspace: `global` (faults, restore, keys), the
/// workspace's name once there is more than one, then the states of its agents. A session without
/// a workspace yet shows the one you are in.
fn status_segments(
    global: &str,
    agents: &[Agent],
    workspaces: &[Workspace],
    current: &str,
) -> Segments {
    let segment = |workspace: &str| {
        let mut segment = global.to_owned();
        if workspaces.len() > 1 {
            segment += &format!("#[fg=#89b4fa]{}#[default] ", workspace.replace('#', "##"));
        }
        let here: Vec<Agent> = agents
            .iter()
            .filter(|a| a.workspace == workspace)
            .cloned()
            .collect();
        segment + &status_segment(&here)
    };
    let mut segments = vec![(None, segment(current))];
    for workspace in workspaces {
        let text = segment(&workspace.name);
        segments.extend(
            workspace
                .sessions
                .iter()
                .map(|s| (Some(s.id.clone()), text.clone())),
        );
    }
    segments
}

pub fn status_segment(agents: &[Agent]) -> String {
    let count = |s: State| agents.iter().filter(|a| a.state == s).count();
    [
        (State::Blocked, "#f38ba8", "◆"),
        (State::Done, "#a6e3a1", "✓"),
        (State::Working, "#cba6f7", "●"),
        (State::Idle, "#6c7086", "○"),
    ]
    .iter()
    .filter_map(|&(state, colour, icon)| match count(state) {
        0 => None,
        n => Some(format!("#[fg={colour}]{icon} {n}")),
    })
    .collect::<Vec<_>>()
    .join(" ")
        + if agents.is_empty() { "" } else { "#[default] " }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Kind;

    use crate::tmux::Pane;

    fn observation(state: RawState, visible: bool) -> Detected {
        let pane = Pane {
            id: "%1".into(),
            pid: 1,
            session: "s".into(),
            session_id: "$1".into(),
            workspace: "main".into(),
            window: "@1".into(),
            window_index: 1,
            pane_index: 1,
            cwd: "/tmp".into(),
            title: "Task".into(),
            active: visible,
            viewed: visible,
            sidebar: false,
            name: String::new(),
            parent: String::new(),
            orchestrator_role: String::new(),
            placed: false,
            task: false,
        };
        Detected {
            pane,
            pid: 1,
            kind: Kind::Claude,
            state,
            detail: None,
            title: "Task".into(),
            session_id: None,
            preserve_title: false,
            completed_turns: None,
            completion_epoch: None,
        }
    }

    fn tick(before: Option<&Agent>, state: RawState, visible: bool) -> Agent {
        advance(before, observation(state, visible), 0).unwrap()
    }

    #[test]
    fn unseen_finish_is_done_until_viewed() {
        let a = tick(None, RawState::Working, false);
        let a = tick(Some(&a), RawState::Idle, false);
        assert_eq!((a.state, a.completions), (State::Done, 1));
        let a = tick(Some(&a), RawState::Idle, false);
        assert_eq!(a.state, State::Done);
        let a = tick(Some(&a), RawState::Idle, true);
        assert_eq!(a.state, State::Idle);
        let a = tick(Some(&a), RawState::Idle, false);
        assert_eq!((a.state, a.completions), (State::Idle, 1));
    }

    #[test]
    fn notifies_on_done_and_blocked_only_when_unseen() {
        let working = tick(None, RawState::Working, false);
        let done = tick(Some(&working), RawState::Idle, false);
        assert!(transition_message(Some(&working), &done).is_some());
        let blocked = tick(Some(&working), RawState::Blocked, false);
        assert!(transition_message(Some(&working), &blocked).is_some());
        let watched = tick(Some(&working), RawState::Blocked, true);
        assert!(transition_message(Some(&working), &watched).is_none());
    }
}
