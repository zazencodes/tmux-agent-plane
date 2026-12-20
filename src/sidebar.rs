//! A narrow, always-on agent list in a pane down the side of a window.

mod history;
mod project_move;
mod project_rename;
mod restore;
mod tasks;
mod workspace_menu;

use crate::agents::{ProcessTable, RawState, ScanContext};
use crate::commands;
use crate::index::{self, Agent, Index, Kind, RecentEvent, State, WindowView, Workspace};
use crate::lifecycle;
use crate::navigation::{CLIENT_FORMAT, Client, guard_destination, parse_client};
use crate::tmux;
use crate::ui::family;
use crate::ui::{
    LAVENDER, OVERLAY1, SUBTEXT, SURFACE0, SURFACE2, TEXT, age, colour, daemon_down, fill,
    fill_viewport, group_colour, hints, icon, list_title, marked, message, name_style, no_agents,
    panel, rank, rows_shown, search_matches, state_style, task, truncate,
};
use anyhow::{Context, Result, bail};
use nucleo_matcher::Matcher;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};
use ratatui::{DefaultTerminal, Frame, Terminal};
use std::collections::{BTreeMap, HashSet};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

pub(crate) const WIDTH: &str = "38";
/// How often a sidebar reads the index. Reading a file spawns nothing; the daemon rewrites it
/// once a second.
const REFRESH: Duration = Duration::from_millis(500);
/// How often a sidebar checks whether the daemon has written the index, which it reads at once.
/// A move made outside the sidebar, such as the agent keys, shows without waiting for REFRESH.
const WATCH: Duration = Duration::from_millis(100);
/// Pane option marking a sidebar pane, so the toggle finds it.
const MARK: &str = "@agent-plane-sidebar";
/// Global option set while the sidebar is open, in every window of every session.
const OPEN: &str = "@agent-plane-sidebar-open";

/// Where a list's keys come from: a sidebar knows its own pane, the popup is told its client.
#[derive(Clone, Copy)]
pub(crate) enum Origin<'a> {
    Sidebar(&'a str),
    Popup(&'a str),
}

impl Origin<'_> {
    fn is_sidebar(self, pane: &str) -> bool {
        matches!(self, Origin::Sidebar(own) if own == pane)
    }
}

/// The sidebar key: close the sidebar everywhere when it is open, wherever you are; otherwise
/// open it everywhere and move into this window's.
pub fn toggle(window: &str) -> Result<()> {
    let _lock = Lock::take()?;
    crate::bindings::require_enabled()?;
    if is_open()? {
        return close_locked();
    }
    enter_locked(window)
}

/// The in key: move into this window's sidebar, opening it everywhere if it is closed. From
/// inside the sidebar this changes nothing.
pub fn enter(window: &str) -> Result<()> {
    let _lock = Lock::take()?;
    enter_locked(window)
}

fn enter_locked(window: &str) -> Result<()> {
    if !is_open()? {
        crate::bindings::require_enabled()?;
        tmux::run(&["set-option", "-g", OPEN, "1"])?;
        let pane = add(window)?;
        tmux::run(&["select-pane", "-t", &pane])?;
        return add_everywhere();
    }
    let pane = add(window)?;
    tmux::run(&["select-pane", "-t", &pane]).map(drop)
}

/// Run by the plugin's hook when a window is created: add the sidebar to it while open, so its
/// agent has its final width before anyone looks at it.
pub fn follow(window: &str) -> Result<()> {
    let _lock = Lock::take()?;
    if !is_open()? {
        return Ok(());
    }
    match add(window) {
        Ok(_) => Ok(()),
        Err(error) => {
            // A window can close as soon as it opens, and a failed hook would open tmux's view
            // mode over the pane on screen. Any other failure is real.
            let windows = tmux::run(&["list-windows", "-a", "-F", "#{window_id}"])?;
            if windows.lines().any(|id| id == window) {
                return Err(error);
            }
            Ok(())
        }
    }
}

fn is_open() -> Result<bool> {
    Ok(tmux::run(&["show-option", "-gqv", OPEN])?.trim() == "1")
}

fn add_everywhere() -> Result<()> {
    let panes = tmux::run(&[
        "list-panes",
        "-a",
        "-F",
        &format!("#{{window_id}} #{{{MARK}}}"),
    ])?;
    let mut windows = BTreeMap::new();
    for line in panes.lines() {
        let (window, mark) = line.split_once(' ').context("invalid sidebar inventory")?;
        *windows.entry(window).or_insert(false) |= mark == "1";
    }
    for (window, has_sidebar) in windows {
        if !has_sidebar {
            create(window)?;
        }
    }
    Ok(())
}

/// The window's sidebar pane, added without moving you when the window has none.
fn add(window: &str) -> Result<String> {
    // enter/follow hold the sidebar lock across creation and the open-state check.
    let panes = tmux::run(&[
        "list-panes",
        "-t",
        window,
        "-F",
        &format!("#{{pane_id}} #{{{MARK}}}"),
    ])?;
    if let Some(pane) = panes.lines().find_map(|line| line.strip_suffix(" 1")) {
        return Ok(pane.to_string());
    }
    create(window)
}

fn create(window: &str) -> Result<String> {
    let pane = tmux::run(&[
        "split-window",
        "-h",
        "-b",
        "-f",
        "-d",
        "-l",
        WIDTH,
        "-t",
        window,
        "-P",
        "-F",
        "#{pane_id}",
        "tmux-agent-plane sidebar",
    ])?;
    let pane = pane.trim().to_string();
    tmux::run(&["set-option", "-p", "-t", &pane, MARK, "1"])?;
    Ok(pane)
}

/// Close the sidebar in every window.
fn close() -> Result<()> {
    let _lock = Lock::take()?;
    crate::bindings::require_enabled()?;
    close_locked()
}

fn close_locked() -> Result<()> {
    tmux::run(&["set-option", "-gu", OPEN])?;
    let panes = tmux::run(&[
        "list-panes",
        "-a",
        "-F",
        &format!("#{{pane_id}} #{{{MARK}}}"),
    ])?;
    let mut panes: Vec<&str> = panes
        .lines()
        .filter_map(|line| line.strip_suffix(" 1"))
        .collect();
    // From `q`, this process runs in one of them: kill that pane last, or it dies halfway.
    let own = std::env::var("TMUX_PANE").ok();
    panes.sort_by_key(|pane| (Some(*pane) == own.as_deref(), *pane));
    panes.dedup();
    // Keep each command queue within tmux's message limit on large servers.
    for batch in panes.chunks(64) {
        let mut commands = Vec::new();
        for pane in batch {
            if !commands.is_empty() {
                commands.push(";");
            }
            commands.extend(["kill-pane", "-t", *pane]);
        }
        tmux::run(&commands)?;
    }
    Ok(())
}

/// An exclusive lock on a file in the state directory, released on drop.
pub(crate) struct Lock(std::fs::File);

impl Lock {
    pub(crate) fn take() -> Result<Lock> {
        let dir = index::state_dir()?;
        std::fs::create_dir_all(&dir)?;
        let file = std::fs::File::create(dir.join("sidebar.lock"))?;
        // SAFETY: flock on a file descriptor we own.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Lock(file))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

pub fn run() -> Result<()> {
    let mut terminal = ratatui::init();
    // Clicks reach the sidebar wherever tmux sends them on, as they do with `mouse on`.
    let result = execute!(std::io::stdout(), EnableMouseCapture)
        .map_err(anyhow::Error::from)
        .and_then(|()| event_loop(&mut terminal));
    let released = execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result?;
    Ok(released?)
}

#[derive(Default)]
pub(crate) struct Navigation {
    /// `d`: the state rows must be in.
    pub(crate) filter: Option<State>,
    /// `m`: show only project orchestrators.
    pub(crate) orchestrators: bool,
    /// `f`: the text filter, which hides rows that do not match.
    pub(crate) query: String,
    pub(crate) pane: Option<String>,
    /// The text filter while it is being typed.
    pub(crate) search: Option<SearchEdit>,
    /// `/`: the Vim-style search, which moves the selection and hides nothing.
    pub(crate) pattern: String,
    /// The search while it is being typed.
    pub(crate) jump: Option<SearchEdit>,
    pub(crate) order: Vec<String>,
    /// `p`: the selected agent's family, drawn below the list or in place of the preview.
    pub(crate) family: bool,
    /// The first `g` of a `gg` jump. Any other command cancels it.
    first_g: bool,
}

/// What Esc restores: the text and selection from before the edit.
pub(crate) struct SearchEdit {
    query: String,
    pane: Option<String>,
}

/// Esc, or Ctrl-C.
fn cancels(key: KeyEvent) -> bool {
    key.code == KeyCode::Esc
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
}

pub(crate) struct Rename {
    pane: String,
    pub(crate) name: String,
}

fn kill_accepts(key: KeyEvent) -> bool {
    key.modifiers.is_empty() && matches!(key.code, KeyCode::Enter | KeyCode::Char('y'))
}

pub(crate) struct KillConfirmation {
    agent: Agent,
    codex_pid: Option<i32>,
    client: String,
    client_pid: String,
    client_session: String,
    client_window: String,
    ends_sessions: Vec<String>,
}

/// `z` pins the workspace and names the background command that will judge it.
pub(crate) struct CleanupConfirmation {
    workspace: String,
    command: String,
}

/// How long a finished cleanup's result stays in the footer.
const CLEANUP_RESULT_MS: u64 = 15_000;

/// The kinds offered by the new-agent picker, in display order.
const NEW_AGENT_KINDS: [Kind; 7] = [
    Kind::Claude,
    Kind::Codex,
    Kind::Agy,
    Kind::Pi,
    Kind::Opencode,
    Kind::Grok,
    Kind::Fx,
];

/// The project is pinned when `c` is pressed; rows moving underneath cannot retarget it.
pub(crate) struct NewAgent {
    session: String,
    cwd: String,
    selected: usize,
}

/// Changes in task/state/turn or native identity require a new deliberate confirmation.
fn same_action_target(before: &Agent, current: &Agent) -> bool {
    before.pane == current.pane
        && before.window == current.window
        && before.session == current.session
        && before.kind == current.kind
        && before.name == current.name
        && before.session_id == current.session_id
        && before.completion_epoch == current.completion_epoch
        && before.state == current.state
        && before.state_since == current.state_since
        && before.completions == current.completions
        && before.reported_completions == current.reported_completions
        && before.title == current.title
        && before.detail == current.detail
}

/// Read the native signal again at confirmation, rather than trusting a one-tick-old index.
/// Codex can omit its optional conversation id, so pin its live process PID too.
fn action_identity(agent: &Agent) -> Result<Option<i32>> {
    let panes = tmux::list_panes()?;
    let pane = panes
        .iter()
        .find(|p| p.id == agent.pane && p.window == agent.window && p.session == agent.session)
        .context("agent exited; action cancelled")?;
    if pane.name != agent.name
        && !(pane.name.is_empty()
            && agent.name
                == format!(
                    "{}-{}",
                    agent.kind.as_str(),
                    pane.id.trim_start_matches('%')
                ))
    {
        bail!("agent renamed; refresh and confirm again");
    }
    let processes = ProcessTable::load()?;
    let observations = (agent.kind.adapter().scan)(&ScanContext {
        panes: &panes,
        processes: &processes,
    })?;
    let observation = observations
        .iter()
        .find(|observation| observation.pane_id == agent.pane)
        .context("agent exited or changed; refresh and confirm again")?;
    let raw_state = match agent.state {
        State::Working => RawState::Working,
        State::Blocked => RawState::Blocked,
        State::Done | State::Idle => RawState::Idle,
    };
    if observation.state != raw_state
        || observation.session_id != agent.session_id
        || observation.completion_epoch != agent.completion_epoch
        || observation.completed_turns != agent.reported_completions
        || observation.detail != agent.detail
        || (!observation.preserve_title && observation.title != agent.title)
    {
        bail!("agent state/identity changed; refresh and confirm again");
    }
    if agent.kind == index::Kind::Codex {
        let pid = crate::agents::codex::agent_pid(&processes, pane.pid)
            .context("agent process changed; refresh and confirm again")?;
        Ok(Some(pid))
    } else {
        if agent.session_id.is_none() {
            bail!("agent has no native identity; action cancelled");
        }
        Ok(None)
    }
}

/// Include the layout hook closing the lone sidebar, and every session linking this window.
/// Refuse to remove the session the client will still be in, even indirectly. A sidebar moves to
/// the next row before it kills, so `leaving` says the client gets out first.
fn ending_sessions(agent: &Agent, client: &Client, leaving: bool) -> Result<Vec<String>> {
    let panes = tmux::run(&[
        "list-panes",
        "-t",
        &agent.window,
        "-F",
        "#{pane_id}\x1f#{@agent-plane-sidebar}",
    ])?;
    if !window_will_end(&agent.pane, &panes)? {
        return Ok(Vec::new());
    }
    let windows = tmux::run(&[
        "list-windows",
        "-a",
        "-F",
        "#{session_id}\x1f#{session_name}\x1f#{window_id}",
    ])?;
    let stays_in = (!leaving).then_some(client.session.as_str());
    session_endings(&agent.window, stays_in, &windows)
}

fn window_will_end(target: &str, panes: &str) -> Result<bool> {
    let mut found = false;
    let mut remaining = Vec::new();
    for line in panes.lines() {
        let (pane, sidebar) = line
            .split_once('\x1f')
            .context("unexpected pane context while checking kill")?;
        if pane == target {
            found = true;
        } else {
            remaining.push(sidebar == "1");
        }
    }
    if !found {
        bail!("agent exited; kill cancelled");
    }
    Ok(remaining.is_empty() || remaining == [true])
}

fn session_endings(window: &str, stays_in: Option<&str>, windows: &str) -> Result<Vec<String>> {
    let mut sessions: BTreeMap<String, (String, HashSet<String>)> = BTreeMap::new();
    for line in windows.lines() {
        let fields: Vec<_> = line.split('\x1f').collect();
        if fields.len() != 3 {
            bail!("unexpected window context: {line:?}");
        }
        let (name, windows) = sessions
            .entry(fields[0].into())
            .or_insert_with(|| (fields[1].into(), HashSet::new()));
        if name != fields[1] {
            bail!("session identity changed while checking kill");
        }
        windows.insert(fields[2].into());
    }
    let mut ending = Vec::new();
    for (id, (name, windows)) in sessions {
        if windows.len() == 1 && windows.contains(window) {
            if stays_in == Some(id.as_str()) {
                bail!("would end your attached session; kill refused");
            }
            ending.push(name);
        }
    }
    ending.sort();
    Ok(ending)
}

/// The agent list and its actions: the sidebar's own state, and the picker popup's model.
#[derive(Default)]
pub(crate) struct Sidebar {
    // Auto-naming setup is local UI state; it never performs periodic work.
    pub(crate) auto_name: crate::autoname_setup::Setup,
    pub(crate) help: crate::sidebar_help::Help,
    /// `u`: cycles the quota summary, its details and hidden; sidebar only.
    pub(crate) quota: crate::quota::view::View,
    pub(crate) all_agents: Vec<Agent>,
    pub(crate) agents: Vec<Agent>,
    pub(crate) navigation: Navigation,
    matcher: Matcher,
    /// The picker starts on the top row; a sidebar starts on what wants attention.
    pub(crate) opens_on_top: bool,
    /// `c` took the client to its new agent, so a popup has nothing left to show.
    pub(crate) left: bool,
    recent_event: Option<RecentEvent>,
    pub(crate) list: ListState,
    /// Rows the list showed when last drawn; Ctrl-D/U and PageDown/PageUp move half of them.
    pub(crate) page_rows: usize,
    pub(crate) error: Option<String>,
    /// Enter asked for a daemon restart, which runs once the screen says so.
    pub(crate) restarting: bool,
    /// Why the last restart failed, until the daemon is back.
    pub(crate) restart_failure: Option<String>,
    pub(crate) editing: Option<Rename>,
    pub(crate) notice: Option<String>,
    killing: Option<KillConfirmation>,
    cleaning: Option<CleanupConfirmation>,
    /// The last cleanup of this list's workspace, from the index.
    cleanup: Option<crate::cleanup::Status>,
    new_agent: Option<NewAgent>,
    /// Hide successfully closed panes until the daemon has removed them from the index.
    closed: HashSet<String>,
    /// A client is viewing this sidebar with the keyboard in it: its selection is theirs.
    steering: bool,
    /// The agent active in this sidebar's window, shown in bold. Known while the window is hidden,
    /// so it is right the moment a client arrives.
    in_use: Option<String>,
    /// When a key last reached this sidebar, which proves the keyboard is here.
    pressed_at: u64,
    /// Background tasks below the agents (sidebar only).
    pub(crate) tasks: tasks::Section,
    /// Agents from before tmux restarted, and `b` (sidebar only).
    pub(crate) restore: restore::Restore,
    pub(crate) history: history::History,
    /// The plugin's global keys, from the index: the footer says when they are off.
    pub(crate) global_keys: crate::tmux::GlobalKeys,
    /// The workspace whose agents and tasks this list shows, once known: a sidebar's window's,
    /// the picker's client's.
    pub(crate) workspace: Option<String>,
    /// Every workspace, for the title and `w`.
    pub(crate) workspaces: Vec<Workspace>,
    /// Every agent in every workspace, for `w`'s marks.
    pub(crate) everyone: Vec<Agent>,
    /// The session the picker's client shows, whose workspace it lists.
    pub(crate) client_session: Option<String>,
    /// `w`: the workspaces.
    pub(crate) menu: workspace_menu::Menu,
    /// `e`: the selected agent's project, being renamed.
    project_rename: Option<project_rename::ProjectRename>,
    /// `v`: the selected agent, being moved to another project.
    project_move: Option<project_move::ProjectMove>,
    /// The agent drawn on each screen row of the last frame, for clicks. Empty while anything
    /// but the plain list is on screen.
    clickable: Vec<(u16, usize)>,
}

impl Navigation {
    /// Only a deliberate d skips categories. Refreshing must never change the filter.
    fn cycle_filter(&mut self, matches: &[Agent]) {
        let cycle = [
            None,
            Some(State::Blocked),
            Some(State::Done),
            Some(State::Working),
            Some(State::Idle),
        ];
        let current = cycle
            .iter()
            .position(|state| *state == self.filter)
            .unwrap();
        self.filter = (1..=cycle.len())
            .map(|step| cycle[(current + step) % cycle.len()])
            .find(|state| state.is_none() || matches.iter().any(|a| Some(a.state) == *state))
            .unwrap(); // All is always available, including an empty index/query.
    }
}

impl Sidebar {
    /// Highlight the agent in use. A client steering this sidebar owns its selection, which
    /// starts from the last agent used. A window with an agent active needs no fresh data on
    /// arrival: its active pane cannot change while it is hidden.
    fn follow(&mut self, window: Option<&WindowView>, last_agent: Option<&str>, own: &str) {
        let in_use = window
            .map(|w| w.active_pane.as_str())
            .filter(|active| *active != own && self.all_agents.iter().any(|a| a.pane == *active));
        self.in_use = in_use.map(str::to_string);
        let steering = window.is_some_and(|w| w.viewed && w.active_pane == own);
        let task = window
            .map(|w| w.active_pane.as_str())
            .filter(|active| self.task_row(active).is_some());
        let target = if in_use.is_some() {
            in_use
        } else if task.is_some() {
            task
        } else if steering && self.steering {
            None
        } else {
            last_agent
        };
        self.steering = steering;
        let position = target.and_then(|pane| {
            self.agents
                .iter()
                .position(|a| a.pane == pane)
                .or_else(|| self.task_row(pane))
        });
        if position.is_some() {
            self.select(position);
        }
    }

    /// A key proves the client is in this sidebar, ahead of the daemon seeing it there.
    pub(crate) fn pressed(&mut self, now: u64) {
        self.pressed_at = now;
        self.steering = true;
    }

    /// This sidebar is about to move the client: Enter lands in the agent, a preview keeps the
    /// keyboard here.
    fn switching(&mut self, focus: bool) {
        self.in_use = self
            .selected()
            .filter(|_| focus)
            .map(|agent| agent.pane.clone());
    }

    pub(crate) fn refresh(&mut self, origin: Origin<'_>) {
        match index::read() {
            Ok(index) => self.apply(index, origin),
            Err(e) => {
                self.all_agents.clear();
                self.everyone.clear();
                self.tasks.clear();
                self.restore.pending = 0;
                self.recent_event = None;
                self.error = Some(e.to_string());
                self.rebuild();
            }
        }
    }

    fn apply(&mut self, index: Index, origin: Origin<'_>) {
        // A session without a workspace, such as the tasks session or one created this second,
        // shows the workspace you are in.
        let workspace = match origin {
            Origin::Sidebar(own) => index
                .windows
                .iter()
                .find(|w| w.sidebar.as_deref() == Some(own))
                .map(|w| w.workspace.as_str())
                .filter(|w| !w.is_empty()),
            Origin::Popup(_) => self
                .client_session
                .as_deref()
                .and_then(|session| index.workspace_of(session)),
        }
        .unwrap_or(&index.workspace);
        self.workspace = Some(workspace.to_owned());
        let here = |w: &String| self.workspace.as_ref() == Some(w);
        self.closed
            .retain(|pane| index.agents.iter().any(|a| &a.pane == pane));
        self.everyone = index.agents;
        self.all_agents = self
            .everyone
            .iter()
            .filter(|a| !self.closed.contains(&a.pane) && here(&a.workspace))
            .cloned()
            .collect();
        self.recent_event = index.recent_event.filter(|e| here(&e.workspace));
        self.cleanup = index.cleanup.filter(|c| here(&c.workspace));
        self.tasks.apply(
            index
                .tasks
                .into_iter()
                .filter(|t| here(&t.definition.workspace))
                .collect(),
        );
        self.workspaces = index.workspaces;
        self.restore.pending = index.pending_restore;
        self.global_keys = index.global_keys;
        self.error = None;
        self.restart_failure = None;
        self.navigation.order = index.order;
        self.rebuild();
        // An index stamped before the last key cannot know the keyboard is here.
        if let Origin::Sidebar(own) = origin
            && index.updated_at > self.pressed_at
        {
            let window = index
                .windows
                .iter()
                .find(|w| w.sidebar.as_deref() == Some(own));
            self.follow(window, index.last_agent.as_deref(), own);
        }
    }

    pub(crate) fn rebuild(&mut self) {
        self.tasks.only_agents = self.navigation.orchestrators;
        let mut listed: Vec<Agent> = self
            .navigation
            .order
            .iter()
            .filter_map(|pane| self.all_agents.iter().find(|a| &a.pane == pane))
            .filter(|a| self.navigation.filter.is_none_or(|state| a.state == state))
            .filter(|a| !self.navigation.orchestrators || a.orchestrator)
            .cloned()
            .collect();
        // Sessions by name: a stable sort keeps the list's order within each.
        listed.sort_by(crate::orchestrators::project_order);
        self.agents = rank(&mut self.matcher, &self.navigation.query, &listed);
        crate::orchestrators::pin(&mut self.agents);
        let selected = self
            .navigation
            .pane
            .as_ref()
            .and_then(|pane| {
                self.agents
                    .iter()
                    .position(|a| &a.pane == pane)
                    .or_else(|| self.task_row(pane))
            })
            // Search results put the best match on the top row.
            .or_else(|| {
                [State::Blocked, State::Done]
                    .into_iter()
                    .filter(|_| !self.opens_on_top && self.navigation.query.is_empty())
                    .find_map(|state| self.agents.iter().position(|a| a.state == state))
            })
            .or_else(|| (self.row_count() > 0).then_some(0));
        self.select(selected);
        if self
            .editing
            .as_ref()
            .is_some_and(|edit| !self.agents.iter().any(|a| a.pane == edit.pane))
        {
            self.editing = None;
            self.notice = Some("agent left list; rename cancelled".into());
        }
    }

    fn select(&mut self, selected: Option<usize>) {
        self.list.select(selected);
        self.navigation.pane = self
            .selected()
            .map(|a| a.pane.clone())
            .or_else(|| self.selected_task().map(|t| t.pane.clone()));
    }

    /// A left click on `row`: selects the agent drawn there, unless something is being typed or
    /// confirmed. True when the selection moved.
    fn click(&mut self, row: u16) -> bool {
        if self.editing.is_some()
            || self.typing_query()
            || confirmation_footer(self, 0, 0).is_some()
            || kill_confirmation(self, 0).is_some()
        {
            return false;
        }
        let Some(&(_, agent)) = self.clickable.iter().find(|(y, _)| *y == row) else {
            return false;
        };
        self.navigation.first_g = false;
        let before = self.navigation.pane.clone();
        self.select(Some(agent));
        self.navigation.pane != before
    }

    pub(crate) fn selected(&self) -> Option<&Agent> {
        self.list.selected().and_then(|i| self.agents.get(i))
    }

    /// Rename is pinned to the original pane, even if an agent exits during editing.
    fn edit_key(&mut self, key: KeyEvent) {
        let Some(edit) = self.editing.as_mut() else {
            return;
        };
        self.notice = None;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.editing = None,
            KeyCode::Enter => {
                let pane = edit.pane.clone();
                let name = edit.name.clone();
                match commands::set_name(&pane, &name) {
                    Ok(_) => {
                        if let Some(agent) = self.all_agents.iter_mut().find(|a| a.pane == pane) {
                            agent.name = name;
                        }
                        self.editing = None;
                        self.rebuild();
                    }
                    Err(e) => self.notice = Some(e.to_string()),
                }
            }
            KeyCode::Char('w') if ctrl => delete_word(&mut edit.name),
            KeyCode::Char('u') if ctrl => edit.name.clear(),
            KeyCode::Backspace => {
                edit.name.pop();
            }
            KeyCode::Char(' ') => edit.name.push('-'),
            KeyCode::Char(c) if !ctrl => edit.name.push(c),
            _ => {}
        }
    }

    fn search_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let before = self.navigation.query.clone();
        match key.code {
            _ if cancels(key) => {
                let before = self.navigation.search.take().unwrap();
                self.navigation.query = before.query;
                self.navigation.pane = before.pane;
                self.rebuild();
                return;
            }
            // `/` again freezes the search: its matches stay, and the keys are commands again.
            KeyCode::Char('/') if key.modifiers.is_empty() => {
                self.navigation.search = None;
                return;
            }
            KeyCode::Down => {
                self.step(1);
                return;
            }
            KeyCode::Up => {
                self.step(-1);
                return;
            }
            KeyCode::Char('j') if ctrl => {
                self.step(1);
                return;
            }
            KeyCode::Char('k') if ctrl => {
                self.step(-1);
                return;
            }
            KeyCode::Char('w') if ctrl => delete_word(&mut self.navigation.query),
            KeyCode::Char('u') if ctrl => self.navigation.query.clear(),
            KeyCode::Backspace => {
                self.navigation.query.pop();
            }
            KeyCode::Char(c) if !ctrl => self.navigation.query.push(c),
            _ => return,
        }
        // Results select the best match after every edit.
        if self.navigation.query != before {
            self.navigation.pane = None;
            self.rebuild();
        }
    }

    /// Vim's incremental search: every edit moves the selection to the first match after the row
    /// the search started on, and Enter keeps it for `n` and `N`.
    fn jump_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            _ if cancels(key) => {
                let before = self.navigation.jump.take().unwrap();
                self.navigation.pattern = before.query;
                self.navigation.pane = before.pane;
                self.rebuild();
                return;
            }
            KeyCode::Enter => {
                self.navigation.jump = None;
                if !(0..self.agents.len()).any(|row| self.jump_matches(row)) {
                    self.navigation.pattern.clear();
                }
                return;
            }
            KeyCode::Char('w') if ctrl => delete_word(&mut self.navigation.pattern),
            KeyCode::Char('u') if ctrl => self.navigation.pattern.clear(),
            KeyCode::Backspace => {
                self.navigation.pattern.pop();
            }
            KeyCode::Char(c) if !ctrl => self.navigation.pattern.push(c),
            _ => return,
        }
        self.navigation.pane = self.navigation.jump.as_ref().unwrap().pane.clone();
        self.rebuild();
        self.next_match(1);
    }

    /// Select the next row matching the search, wrapping; the current row is the last one tried.
    fn next_match(&mut self, delta: isize) {
        if self.navigation.pattern.is_empty() || self.agents.is_empty() {
            return;
        }
        let len = self.agents.len() as isize;
        let from = self.list.selected().unwrap_or(0) as isize;
        let found = (1..=len)
            .map(|step| (from + delta * step).rem_euclid(len) as usize)
            .find(|row| self.jump_matches(*row));
        match found {
            Some(row) => self.select(Some(row)),
            None => self.notice = Some("no match".into()),
        }
    }

    /// A project heading contributes its first visible agent, alongside name/task matches.
    fn jump_matches(&self, row: usize) -> bool {
        let agent = &self.agents[row];
        let pattern = &self.navigation.pattern;
        !search_matches(&agent.name, pattern).is_empty()
            || !search_matches(task(agent, OVERLAY1).0, pattern).is_empty()
            || (self.project_start(row) && !search_matches(&agent.session, pattern).is_empty())
    }

    fn project_start(&self, row: usize) -> bool {
        !self.agents[..row]
            .iter()
            .any(|agent| agent.session == self.agents[row].session)
    }

    fn project_end(&self, row: usize) -> bool {
        !self.agents[row + 1..]
            .iter()
            .any(|agent| agent.session == self.agents[row].session)
    }

    /// Skip to the next or previous first or last agent of a visible project, stopping at either
    /// end.
    fn step_project(&mut self, forward: bool) {
        let Some(from) = self.list.selected() else {
            return;
        };
        let edge = |row: &usize| self.project_start(*row) || self.project_end(*row);
        let target = if forward {
            (from + 1..self.agents.len()).find(edge)
        } else {
            (0..from.min(self.agents.len())).rev().find(edge)
        };
        if let Some(row) = target {
            self.select(Some(row));
        }
    }

    /// Move half of the rows the list last showed, stopping at either end, and centre the
    /// selection as Vim's `<C-d>zz` does.
    fn step_page(&mut self, down: bool) {
        let Some(last) = self.row_count().checked_sub(1) else {
            return;
        };
        let half = (self.page_rows / 2).max(1);
        let from = self.list.selected().unwrap_or(0);
        let to = if down {
            (from + half).min(last)
        } else {
            from.saturating_sub(half)
        };
        self.select(Some(to));
        *self.list.offset_mut() = to.saturating_sub(self.page_rows / 2);
    }

    fn start_jump(&mut self) {
        self.navigation.jump = Some(SearchEdit {
            query: std::mem::take(&mut self.navigation.pattern),
            pane: self.navigation.pane.clone(),
        });
    }

    /// The whole list, with no search or filter for Esc or Ctrl-C to clear.
    pub(crate) fn unfiltered(&self) -> bool {
        !self.typing_query()
            && self.navigation.pattern.is_empty()
            && self.navigation.query.is_empty()
            && self.navigation.filter.is_none()
            && !self.navigation.orchestrators
    }

    /// Letters are query text, for the filter or the search.
    /// `l` and → open the selected row as Enter does, except while text is being typed.
    pub(crate) fn opens_like_enter(&self, key: KeyEvent) -> bool {
        key.modifiers.is_empty()
            && matches!(key.code, KeyCode::Right | KeyCode::Char('l'))
            && self.editing.is_none()
            && !self.typing_query()
    }

    pub(crate) fn typing_query(&self) -> bool {
        self.navigation.search.is_some() || self.navigation.jump.is_some()
    }

    pub(crate) fn start_search(&mut self) {
        self.navigation.search = Some(SearchEdit {
            query: self.navigation.query.clone(),
            pane: self.navigation.pane.clone(),
        });
    }

    /// Enter: the agent to open, if any. A search that opened something is finished, and so is a
    /// filter being typed. A frozen filter stays, since keeping it was deliberate.
    pub(crate) fn open_selected(&mut self) -> Option<Agent> {
        let agent = self.selected()?.clone();
        self.navigation.jump = None;
        self.navigation.pattern.clear();
        if self.navigation.search.take().is_some() {
            self.navigation.query.clear();
            self.rebuild();
        }
        Some(agent)
    }

    fn step(&mut self, delta: isize) {
        if self.row_count() == 0 {
            return;
        }
        let len = self.row_count() as isize;
        let i = self.list.selected().unwrap_or(0) as isize;
        self.select(Some((i + delta).rem_euclid(len) as usize));
    }

    /// Confirmation consumes every key. Enter/y confirm; all others only cancel.
    fn kill_key(&mut self, key: KeyEvent, origin: Origin<'_>) -> bool {
        if let Some(confirmation) = self.killing.take() {
            self.notice = None;
            if kill_accepts(key) {
                match self.confirm_kill(&confirmation, origin) {
                    Ok(()) => {
                        let next = self
                            .next_row(&confirmation.agent.pane)
                            .map(|a| a.pane.clone());
                        self.closed.insert(confirmation.agent.pane.clone());
                        self.all_agents
                            .retain(|a| a.pane != confirmation.agent.pane);
                        self.navigation.pane = next;
                        self.rebuild();
                    }
                    Err(error) => self.notice = Some(error.to_string()),
                }
            }
            return true;
        }
        if key.code != KeyCode::Char('x') || self.editing.is_some() || self.typing_query() {
            return false;
        }
        self.notice = None;
        let result = (|| {
            let Some(selected) = self
                .selected()
                .filter(|a| !origin.is_sidebar(&a.pane))
                .cloned()
            else {
                return Ok(None);
            };
            let index = index::read()?;
            let current = index
                .agents
                .iter()
                .find(|a| a.pane == selected.pane)
                .context("agent exited; kill cancelled")?;
            if !same_action_target(&selected, current) {
                bail!("agent changed; refresh and press x again");
            }
            let clients = clients()?;
            let client = input_client(&clients, origin)?;
            let ends_sessions = ending_sessions(current, client, self.leaves(current, origin))?;
            Ok(Some(KillConfirmation {
                agent: current.clone(),
                codex_pid: action_identity(current)?,
                client: client.name.clone(),
                client_pid: client.pid.clone(),
                client_session: client.session.clone(),
                client_window: client.window.clone(),
                ends_sessions,
            }))
        })();
        match result {
            Ok(confirmation) => self.killing = confirmation,
            Err(error) => self.notice = Some(error.to_string()),
        }
        true
    }

    fn confirm_kill(&self, confirmation: &KillConfirmation, origin: Origin<'_>) -> Result<()> {
        if origin.is_sidebar(&confirmation.agent.pane) {
            bail!("cannot kill the sidebar");
        }
        let clients = clients()?;
        let client = input_client(&clients, origin)?;
        if client.name != confirmation.client
            || client.pid != confirmation.client_pid
            || client.session != confirmation.client_session
            || client.window != confirmation.client_window
        {
            bail!("confirmation client changed; press x again");
        }
        let index = index::read()?;
        let current = index
            .agents
            .iter()
            .find(|a| a.pane == confirmation.agent.pane)
            .context("agent exited; kill cancelled")?;
        if !same_action_target(&confirmation.agent, current) {
            bail!("agent changed; press x again");
        }
        if ending_sessions(current, client, self.leaves(current, origin))?
            != confirmation.ends_sessions
        {
            bail!("session/window changed; press x again");
        }
        // Read the native signal last, after the topology queries. Pane IDs are
        // server-lifetime identities, so an exited target cannot resolve to its neighbour.
        if action_identity(current)? != confirmation.codex_pid {
            bail!("agent changed; press x again");
        }
        // Move off first: the agent's window may close with it, and with it this sidebar, which
        // would drop your keys into whatever pane tmux shows next.
        if let (Origin::Sidebar(own), Some(next)) = (origin, self.next_row(&current.pane))
            && let Some(command) = switch_to(own, &next.session, &next.window, &next.pane, false)?
        {
            let command: Vec<_> = command.iter().map(String::as_str).collect();
            tmux::run(&command)?;
        }
        commands::kill_pane(&current.pane)
    }

    /// The row the selection moves to when this agent goes.
    fn next_row(&self, pane: &str) -> Option<&Agent> {
        let i = self.agents.iter().position(|a| a.pane == pane)?;
        self.agents
            .get(i + 1)
            .or_else(|| i.checked_sub(1).and_then(|i| self.agents.get(i)))
    }

    /// Killing this agent takes the client elsewhere first: a sidebar moves to the next row.
    fn leaves(&self, agent: &Agent, origin: Origin<'_>) -> bool {
        matches!(origin, Origin::Sidebar(_)) && self.next_row(&agent.pane).is_some()
    }

    /// The cleanup prompt consumes every key: Enter/y queue the cleanup; all others cancel.
    fn cleanup_confirmation_key(&mut self, key: KeyEvent) -> bool {
        let Some(confirmation) = self.cleaning.take() else {
            return false;
        };
        self.notice = None;
        if kill_accepts(key)
            && let Err(error) = lifecycle::ask(
                &format!("cleanup {}", confirmation.workspace),
                Duration::from_secs(10),
            )
        {
            self.notice = Some(format!("{error:#}"));
        }
        true
    }

    /// `z` asks before cleaning up the workspace this list shows.
    fn cleanup_key(&mut self, key: KeyEvent) -> bool {
        if key.code != KeyCode::Char('z')
            || !key.modifiers.is_empty()
            || self.editing.is_some()
            || self.typing_query()
        {
            return false;
        }
        self.notice = None;
        let result = (|| {
            let settings = crate::background::settings()?;
            if self.cleanup.as_ref().is_some_and(|c| c.running) {
                bail!("cleanup already running");
            }
            let workspace = self.workspace.clone().context("workspace not known yet")?;
            let command = std::path::Path::new(&settings.auto_name.command[0])
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            Ok(CleanupConfirmation { workspace, command })
        })();
        match result {
            Ok(confirmation) => self.cleaning = Some(confirmation),
            Err(error) => self.notice = Some(format!("{error:#}")),
        }
        true
    }

    /// While the picker is open it consumes every key: Enter starts, Esc or `c` cancels.
    fn new_agent_key(&mut self, key: KeyEvent, origin: Origin<'_>) -> bool {
        if let Some(picker) = &mut self.new_agent {
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => {
                    picker.selected = (picker.selected + 1) % NEW_AGENT_KINDS.len();
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    picker.selected =
                        (picker.selected + NEW_AGENT_KINDS.len() - 1) % NEW_AGENT_KINDS.len();
                }
                KeyCode::Enter => {
                    let picker = self.new_agent.take().expect("picker is open");
                    match start_new_agent(&picker, origin) {
                        Ok(()) => self.left = true,
                        Err(error) => self.notice = Some(format!("{error:#}")),
                    }
                }
                KeyCode::Esc | KeyCode::Char('c') => self.new_agent = None,
                _ => {}
            }
            return true;
        }
        if key.code != KeyCode::Char('c')
            || !key.modifiers.is_empty()
            || self.editing.is_some()
            || self.typing_query()
            || self.killing.is_some()
        {
            return false;
        }
        self.notice = None;
        match self.selected() {
            Some(agent) => {
                self.new_agent = Some(NewAgent {
                    session: agent.session.clone(),
                    cwd: agent.cwd.clone(),
                    selected: 0,
                })
            }
            None => self.notice = Some("select an agent to choose its project".into()),
        }
        true
    }

    /// Help, setup, new agent and kill, in priority order. True when one consumed
    /// the key.
    pub(crate) fn action_key(&mut self, key: KeyEvent, origin: Origin<'_>) -> bool {
        let key = crate::ui::escape_key(key);
        if key.code != KeyCode::Char('g') || !key.modifiers.is_empty() {
            self.navigation.first_g = false;
        }
        // A project name being typed, the restore view and the workspaces consume every key.
        let consumed = self.history_key(key, origin)
            || self.cleanup_confirmation_key(key)
            || self.project_key(key)
            || self.move_key(key)
            || self.restore_key(key, origin)
            || self.workspace_key(key, origin)
            || self.help_key(key)
            // Setup consumes its keys before navigation/kill, including Enter.
            || (self.killing.is_none()
                && self.cleaning.is_none()
                && self.new_agent.is_none()
                && self.project_rename.is_none()
                && self.project_move.is_none()
                && self.editing.is_none()
                && !self.typing_query()
                && self.auto_name.key(key))
            || self.new_agent_key(key, origin)
            || self.task_key(key, origin)
            || self.cleanup_key(key)
            || self.kill_key(key, origin)
            || self.restart_key(key);
        // Only a sidebar takes up its own settings; the picker shows neither.
        if let Some(saved) = self.auto_name.saved_sidebar.take()
            && matches!(origin, Origin::Sidebar(_))
        {
            self.show(&saved);
        }
        if consumed {
            self.navigation.first_g = false;
        }
        consumed
    }

    /// Shows tasks and the quota panel as configured.
    pub(crate) fn show(&mut self, config: &crate::autoname_config::Sidebar) {
        self.tasks.shown = config.tasks;
        self.quota.pinned = config.quota;
        self.quota
            .hidden_groups
            .clone_from(&config.hidden_quota_groups);
        self.navigation.family = config.family;
        self.rebuild();
    }

    /// Quota toggles work when nothing is typed; only its details view takes over navigation.
    fn quota_key(&mut self, key: KeyEvent) -> bool {
        let can_open = self.editing.is_none()
            && !self.typing_query()
            && !self.auto_name.open
            && self.new_agent.is_none()
            && self.project_rename.is_none()
            && self.project_move.is_none()
            && self.killing.is_none()
            && self.tasks.stopping.is_none()
            && !self.restore.is_open()
            && !self.history.open
            && !self.menu.is_open();
        let consumed = !self.help.open && !self.menu.is_open() && self.quota.key(key, can_open);
        if consumed {
            self.navigation.first_g = false;
        }
        consumed
    }

    /// With the daemon down the list has no rows, so Enter has nothing else to open.
    fn restart_key(&mut self, key: KeyEvent) -> bool {
        let restart = key.code == KeyCode::Enter && self.error.is_some() && self.editing.is_none();
        self.restarting |= restart;
        restart
    }

    /// Waits for the new daemon's first index, or for the reason it could not start.
    pub(crate) fn restart_daemon(&mut self, origin: Origin<'_>) {
        self.restarting = false;
        match lifecycle::run(lifecycle::Action::Restart) {
            Ok(()) => self.refresh(origin),
            Err(error) => self.restart_failure = Some(format!("{error:#}")),
        }
    }

    fn help_key(&mut self, key: KeyEvent) -> bool {
        self.help.key(
            key,
            self.editing.is_none()
                && !self.typing_query()
                && !self.auto_name.open
                && self.new_agent.is_none()
                && self.project_rename.is_none()
                && self.project_move.is_none(),
        )
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        let key = crate::ui::escape_key(key);
        let first_g = std::mem::take(&mut self.navigation.first_g);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.help_key(key) {
            return false;
        }
        if self.editing.is_some() {
            self.edit_key(key);
            return false;
        }
        self.notice = None;
        if self.navigation.search.is_some() {
            self.search_key(key);
            return false;
        }
        if self.navigation.jump.is_some() {
            self.jump_key(key);
            return false;
        }
        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('r') => {
                self.editing = self.selected().map(|a| Rename {
                    pane: a.pane.clone(),
                    name: a.name.clone(),
                })
            }
            KeyCode::Char('j') | KeyCode::Down => self.step(1),
            KeyCode::Char('k') | KeyCode::Up => self.step(-1),
            KeyCode::Char('d') if ctrl => self.step_page(true),
            KeyCode::Char('u') if ctrl => self.step_page(false),
            KeyCode::PageDown => self.step_page(true),
            KeyCode::PageUp => self.step_page(false),
            KeyCode::Home => self.select((!self.agents.is_empty()).then_some(0)),
            KeyCode::Char('G') => self.select(self.agents.len().checked_sub(1)),
            KeyCode::Char('n') => self.next_match(1),
            KeyCode::Char('N') => self.next_match(-1),
            KeyCode::Char('d') => {
                let mut matches = rank(&mut self.matcher, &self.navigation.query, &self.all_agents);
                matches.retain(|a| !self.navigation.orchestrators || a.orchestrator);
                self.navigation.cycle_filter(&matches);
                self.rebuild();
            }
            KeyCode::Char('m') => {
                self.navigation.orchestrators = !self.navigation.orchestrators;
                self.rebuild();
            }
            KeyCode::Char('f') => self.start_search(),
            KeyCode::Char('/') => self.start_jump(),
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                if first_g {
                    self.select((!self.agents.is_empty()).then_some(0));
                } else {
                    self.navigation.first_g = true;
                }
            }
            KeyCode::Char('{') => self.step_project(false),
            KeyCode::Char('}') => self.step_project(true),
            KeyCode::Char('p') => self.navigation.family = !self.navigation.family,
            // The search first, then every filter, back to the whole list.
            _ if cancels(key) && !self.navigation.pattern.is_empty() => {
                self.navigation.pattern.clear()
            }
            _ if cancels(key) => {
                self.navigation.query.clear();
                self.navigation.filter = None;
                self.navigation.orchestrators = false;
                self.rebuild();
            }
            _ => {}
        }
        false
    }
}

pub(crate) fn clients() -> Result<Vec<Client>> {
    tmux::run(&["list-clients", "-F", CLIENT_FORMAT])?
        .lines()
        .map(parse_client)
        .collect()
}

pub(crate) fn input_client<'a>(clients: &'a [Client], origin: Origin<'_>) -> Result<&'a Client> {
    match origin {
        Origin::Sidebar(pane) => {
            let mut candidates = clients.iter().filter(|client| client.pane == pane);
            let client = candidates.next().context("no client in this sidebar")?;
            if candidates.next().is_some() {
                bail!("multiple clients in sidebar; use a separate session");
            }
            Ok(client)
        }
        Origin::Popup(name) => clients
            .iter()
            .find(|client| client.name == name)
            .context("the picker's client is no longer attached"),
    }
}

/// What a switch must check, read in one tmux command: each command costs a process.
struct SwitchContext {
    clients: Vec<Client>,
    session: String,
    sidebar: Option<String>,
    /// What the client's window had active before this sidebar.
    previous: Option<String>,
}

fn parse_switch_context(output: &str) -> Result<SwitchContext> {
    let mut clients = Vec::new();
    let mut session = None;
    let mut sidebar = None;
    let mut previous = None;
    for line in output.lines() {
        match line.split('\x1f').collect::<Vec<_>>().as_slice() {
            ["session", id] => session = Some(id.to_string()),
            ["pane", id, "1"] => sidebar = Some(id.to_string()),
            ["pane", _, _] => {}
            ["left", id, "1"] => previous = Some(id.to_string()),
            ["left", _, _] => {}
            _ => clients.push(parse_client(line)?),
        }
    }
    Ok(SwitchContext {
        clients,
        session: session.context("switch context has no session")?,
        sidebar,
        previous,
    })
}

/// Carry this sidebar to `destination`'s window with the client. tmux runs the whole sequence
/// before it redraws. Only once the client has left may the window take its previous pane back:
/// nobody is viewing it by then, so that pane gets no focus event and no seen state. A window
/// left this way shows its agent active on the next arrival, however quick.
fn carry_command(
    own: &str,
    destination: &str,
    switch: &[String],
    previous: Option<&str>,
) -> Vec<String> {
    let swap = ["swap-pane", "-s", own, "-t", destination, ";"].map(String::from);
    let mut command: Vec<_> = swap.into_iter().chain(switch.iter().cloned()).collect();
    if let Some(previous) = previous {
        command.extend([";", "select-pane", "-t", previous].map(String::from));
    }
    command
}

/// The tmux command for a preview or Enter jump, or None when the client is already there.
fn switch_command(sidebar: &Sidebar, own: &str, focus: bool) -> Result<Option<Vec<String>>> {
    if let Some(task) = sidebar.selected_task() {
        return switch_to(own, &task.session, &task.window, &task.pane, focus);
    }
    let Some(agent) = sidebar.selected() else {
        return Ok(None);
    };
    switch_to(own, &agent.session, &agent.window, &agent.pane, focus)
}

/// Start the chosen agent in a new window of the pinned project and take the client there.
/// Checks the client first, so a refused move creates nothing.
fn start_new_agent(picker: &NewAgent, origin: Origin<'_>) -> Result<()> {
    let session = crate::sessions::destination(&picker.session)?;
    let clients = clients()?;
    let client = input_client(&clients, origin)?;
    guard_destination(&clients, client, &session, "")?;
    let (window, pane) =
        commands::open_agent_window(NEW_AGENT_KINDS[picker.selected], &session, &picker.cwd)?;
    let command = match origin {
        Origin::Sidebar(own) => switch_to(own, &picker.session, &window, &pane, true)?
            .context("focus always switches the client")?,
        Origin::Popup(name) => vec![
            "switch-client".to_string(),
            "-c".to_string(),
            name.to_string(),
            "-t".to_string(),
            format!("={}:{window}.{pane}", picker.session),
        ],
    };
    let command: Vec<_> = command.iter().map(String::as_str).collect();
    tmux::run(&command).map(drop)
}

fn switch_to(
    own: &str,
    session: &str,
    window: &str,
    target_pane: &str,
    focus: bool,
) -> Result<Option<Vec<String>>> {
    switch_for_client(
        own,
        session,
        window,
        target_pane,
        focus,
        Origin::Sidebar(own),
    )
}

/// Both sidebar navigation and chat navigation carry the same sidebar with the client.
pub(crate) fn switch_for_client(
    own: &str,
    session: &str,
    window: &str,
    target_pane: &str,
    focus: bool,
    origin: Origin<'_>,
) -> Result<Option<Vec<String>>> {
    let window_target = format!("={session}:{window}");
    // Resolve the indexed session explicitly: a pane can be linked into several sessions.
    let context = parse_switch_context(&tmux::run(&[
        "list-clients",
        "-F",
        CLIENT_FORMAT,
        ";",
        "display-message",
        "-p",
        "-t",
        &window_target,
        "session\x1f#{session_id}",
        ";",
        "list-panes",
        "-t",
        &window_target,
        "-F",
        &format!("pane\x1f#{{pane_id}}\x1f#{{{MARK}}}"),
        ";",
        "list-panes",
        "-t",
        own,
        "-F",
        "left\x1f#{pane_id}\x1f#{pane_last}",
    ])?)?;
    let client = input_client(&context.clients, origin)?;
    guard_destination(&context.clients, client, &context.session, window)?;
    let destination = match context.sidebar {
        Some(pane) => pane,
        // A new window's hook may be adding its sidebar right now; the lock makes one of us
        // find the other's.
        None => {
            let _lock = Lock::take()?;
            add(&window_target)?
        }
    };
    // Enter lands on the agent. Preview stays in this sidebar, so neither agent keys nor seen
    // state are manufactured.
    let pane = if focus { target_pane } else { own };
    let switch = [
        "switch-client".to_string(),
        "-c".to_string(),
        client.name.clone(),
        "-t".to_string(),
        format!("{window_target}.{pane}"),
    ];
    if destination != own {
        // This pane travels with the client, so its selection and keyboard input stay continuous
        // on screen.
        return Ok(Some(carry_command(
            own,
            &destination,
            &switch,
            if client.pane == own {
                context.previous.as_deref()
            } else {
                Some(&client.pane)
            },
        )));
    }
    Ok(focus.then(|| switch.to_vec()))
}

/// The terminal, written to only when a frame differs from the one on screen. Each frame is
/// rendered offscreen first, because any draw writes to the pane, which wakes tmux.
struct Screen<'a> {
    terminal: &'a mut DefaultTerminal,
    offscreen: Terminal<TestBackend>,
    shown: Option<Buffer>,
}

impl Screen<'_> {
    fn show(&mut self, sidebar: &mut Sidebar) -> Result<()> {
        let size = self.terminal.size()?;
        self.offscreen.backend_mut().resize(size.width, size.height);
        let frame = self.offscreen.draw(|f| draw(f, sidebar))?;
        if self.shown.as_ref() != Some(frame.buffer) {
            self.shown = Some(frame.buffer.clone());
            self.terminal.draw(|f| draw(f, sidebar))?;
        }
        Ok(())
    }
}

/// True when input is waiting; false when the index is due a read: REFRESH is up or the daemon
/// has written it since `written`. Only a read redraws, so watching costs a stat, not a frame.
fn wait_for_input(next_read: Instant, written: Option<std::time::SystemTime>) -> Result<bool> {
    loop {
        let now = Instant::now();
        if now >= next_read {
            return Ok(false);
        }
        if event::poll(next_read.min(now + WATCH) - now)? {
            return Ok(true);
        }
        if index::modified() != written {
            return Ok(false);
        }
    }
}

/// Runs until `q`. Idle, this runs no tmux command: only keys and a wrong width do.
fn event_loop(terminal: &mut DefaultTerminal) -> Result<()> {
    // This is the native sidebar process's own pane, never a caller inferred by the CLI.
    let own = std::env::var("TMUX_PANE")?;
    let origin = Origin::Sidebar(&own);
    let width = WIDTH.parse::<u16>()?;
    let size = terminal.size()?;
    let mut screen = Screen {
        terminal,
        offscreen: Terminal::new(TestBackend::new(size.width, size.height))?,
        shown: None,
    };
    let mut sidebar = Sidebar::default();
    match crate::autoname_config::read() {
        Ok(config) => sidebar.show(&config.sidebar),
        Err(error) => sidebar.notice = Some(format!("{error:#}")),
    }
    let mut next_read = Instant::now();
    let mut written = None;
    let mut check_width = true;
    loop {
        if Instant::now() >= next_read {
            // Refresh may change selection when an agent vanishes. Only input triggers preview.
            written = index::modified();
            sidebar.refresh(origin);
            follow_panels(&mut sidebar);
            next_read = Instant::now() + REFRESH;
        }
        sidebar.quota.tick();
        // tmux rescales panes proportionally when the window or a client resizes, and a
        // dragged border moves them: every sidebar is always exactly WIDTH columns. Asking only
        // after a resize means a window too narrow for WIDTH is asked once, not every wake.
        if std::mem::take(&mut check_width) && screen.terminal.size()?.width != width {
            tmux::run(&["resize-pane", "-t", &own, "-x", WIDTH])?;
        }
        screen.show(&mut sidebar)?;
        if !wait_for_input(next_read, written)? {
            next_read = next_read.min(Instant::now());
            continue;
        }
        let mut focus = false;
        let mut preview = false;
        // Apply the complete buffered burst first, so a fast jjj makes one preview switch.
        loop {
            let event = event::read()?;
            check_width |= matches!(event, Event::Resize(..));
            // A click shows the agent as moving the selection to it does.
            if let Event::Mouse(mouse) = event
                && mouse.kind == MouseEventKind::Down(MouseButton::Left)
            {
                sidebar.pressed(index::now_ms());
                preview |= sidebar.click(mouse.row);
            }
            if let Event::Key(key) = event
                && key.kind == KeyEventKind::Press
            {
                sidebar.pressed(index::now_ms());
                // Help consumes every closing key before setup, kill or navigation.
                let tasks = sidebar.tasks.shown;
                let consumed = (!sidebar.history.open && sidebar.quota_key(key))
                    || sidebar.action_key(key, origin);
                if sidebar.tasks.shown != tasks
                    && let Err(error) = save_tasks(sidebar.tasks.shown)
                {
                    sidebar.tasks.shown = tasks;
                    sidebar.rebuild();
                    sidebar.notice = Some(format!("{error:#}"));
                }
                if consumed {
                    if !event::poll(Duration::ZERO)? {
                        break;
                    }
                    continue;
                }
                let searching = sidebar.navigation.search.is_some();
                let jumping = sidebar.navigation.jump.is_some();
                let command = sidebar.editing.is_none() && !searching && !jumping;
                let before = sidebar.navigation.pane.clone();
                let graph = sidebar.navigation.family;
                // Enter while typing a search keeps it, so `n` can go on from there.
                let opens = (key.code == KeyCode::Enter && !jumping)
                    || leaves_sidebar(key)
                    || sidebar.opens_like_enter(key);
                focus = opens
                    && sidebar.editing.is_none()
                    && (sidebar.selected_task().is_some() || sidebar.open_selected().is_some());
                if sidebar.key(key) {
                    // Check live state under the binding toggle's lock: the index can lag
                    // behind a just-pressed prefix + o. A refused q keeps this UI running.
                    match close() {
                        Ok(()) => return Ok(()),
                        Err(error) => sidebar.notice = Some(error.to_string()),
                    }
                }
                if sidebar.navigation.family != graph
                    && let Err(error) = save_graph(sidebar.navigation.family)
                {
                    sidebar.navigation.family = graph;
                    sidebar.notice = Some(format!("{error:#}"));
                }
                // Moving the selection previews it. Filter and search edits stay in this pane:
                // only freezing the filter or accepting the search previews the final selection,
                // and cancelling never switches context.
                preview |= (searching && key.code == KeyCode::Char('/'))
                    || (jumping && key.code == KeyCode::Enter)
                    || (command && sidebar.navigation.pane != before);
            }
            if focus || !event::poll(Duration::ZERO)? {
                break;
            }
        }
        if sidebar.restarting {
            screen.show(&mut sidebar)?;
            sidebar.restart_daemon(origin);
        }
        if sidebar.history.chosen.is_some() {
            screen.show(&mut sidebar)?;
            if let Some(agent) = sidebar.history.run() {
                // A resumed worker may be hidden by the live list's filters.
                sidebar.navigation.pattern.clear();
                sidebar.navigation.query.clear();
                sidebar.navigation.filter = None;
                sidebar.navigation.orchestrators = false;
                sidebar.refresh(origin);
                sidebar.select(sidebar.agents.iter().position(|a| a.pane == agent.pane));
                focus = true;
            }
        }
        if sidebar.restore.chosen().is_some() {
            screen.show(&mut sidebar)?;
            sidebar.restore.run();
        }
        if focus || (preview && !sidebar.typing_query()) {
            match switch_command(&sidebar, &own, focus) {
                Ok(Some(command)) => {
                    sidebar.switching(focus);
                    // Draw last, so the selection moves on screen together with the window.
                    screen.show(&mut sidebar)?;
                    let command: Vec<_> = command.iter().map(String::as_str).collect();
                    if let Err(error) = tmux::run(&command) {
                        sidebar.notice = Some(error.to_string());
                    }
                    // A scan started during the switch still describes the old window.
                    // Keep the user's selection until a scan starts after it finishes.
                    sidebar.pressed(index::now_ms());
                }
                Ok(None) => {}
                Err(error) => sidebar.notice = Some(error.to_string()),
            }
        }
    }
}

/// Tasks and the graph share settings across every sidebar, including newly opened windows.
fn follow_panels(sidebar: &mut Sidebar) {
    match crate::autoname_config::read() {
        Ok(config) => {
            sidebar.navigation.family = config.sidebar.family;
            if sidebar.tasks.shown != config.sidebar.tasks {
                sidebar.tasks.shown = config.sidebar.tasks;
                sidebar.rebuild();
            }
        }
        Err(error) => sidebar.notice = Some(format!("{error:#}")),
    }
}

fn save_tasks(shown: bool) -> Result<()> {
    // Read afresh to keep whatever another sidebar or setup saved meanwhile.
    let mut config = crate::autoname_config::read()?;
    config.sidebar.tasks = shown;
    crate::autoname_config::write(&config)
}

fn save_graph(shown: bool) -> Result<()> {
    // Read afresh to keep whatever another sidebar or setup saved meanwhile.
    let mut config = crate::autoname_config::read()?;
    config.sidebar.family = shown;
    crate::autoname_config::write(&config)
}

/// Shift-Right leaves like Enter, also mid-search. The plugin's out key sends it here too.
fn leaves_sidebar(key: KeyEvent) -> bool {
    key.code == KeyCode::Right && key.modifiers == KeyModifiers::SHIFT
}

/// The filter and the search on the top line, sharing the room the state filter leaves. An idle
/// one shrinks to its key once the other has text.
fn query_fields(navigation: &Navigation, room: usize) -> Vec<Span<'static>> {
    let fields = [
        (
            "f",
            "filter",
            &navigation.query,
            navigation.search.is_some(),
        ),
        (
            "/",
            "search",
            &navigation.pattern,
            navigation.jump.is_some(),
        ),
    ];
    let active = fields
        .iter()
        .filter(|(_, _, text, editing)| *editing || !text.is_empty())
        .count();
    let share = if active == 2 {
        room / 2
    } else {
        room.saturating_sub(3)
    };
    fields
        .into_iter()
        .map(|(key, idle, text, editing)| {
            if editing {
                let tail: String = text.chars().rev().take(share.saturating_sub(5)).collect();
                let tail: String = tail.chars().rev().collect();
                Span::styled(format!("  {key} {tail}▏"), TEXT)
            } else if !text.is_empty() {
                Span::styled(truncate(&format!("  {key} {text}"), share), SUBTEXT)
            } else if active == 0 {
                Span::styled(format!("  {key} {idle}"), SUBTEXT)
            } else {
                Span::styled(format!("  {key}"), SUBTEXT)
            }
        })
        .collect()
}

/// Ctrl-W: drop trailing separators, then the word before them.
fn delete_word(name: &mut String) {
    while name.ends_with(|c: char| !c.is_alphanumeric()) {
        name.pop();
    }
    while name.ends_with(char::is_alphanumeric) {
        name.pop();
    }
}

fn draw(f: &mut Frame, sidebar: &mut Sidebar) {
    sidebar.clickable.clear();
    if sidebar.help.open {
        sidebar.help.draw(f, f.area());
        return;
    }
    if sidebar.menu.is_open() {
        sidebar.draw_menu(f, f.area());
        return;
    }
    if sidebar.auto_name.open {
        sidebar.auto_name.draw(f, f.area());
        return;
    }
    if sidebar.history.open {
        sidebar.history.draw(f, f.area(), &sidebar.all_agents);
        return;
    }
    if sidebar.restore.is_open() {
        sidebar.restore.draw(f, f.area());
        return;
    }
    let confirmation =
        confirmation_footer(sidebar, f.area().width as usize, f.area().height as usize);
    let footer_height = confirmation
        .as_ref()
        .map_or(FOOTER_HEIGHT, |lines| lines.len() as u16);
    let quota_height = if sidebar.quota.pinned {
        if sidebar.quota.open {
            f.area()
                .height
                .saturating_sub(6)
                .min(f.area().height * 2 / 3)
        } else {
            sidebar.quota.panel_height()
        }
    } else {
        0
    };
    // Dock quota and the footer first, so scrolling content cannot push them off screen.
    let [body_area, quota_area, _, help_area] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(quota_height),
        Constraint::Length(1),
        Constraint::Length(footer_height),
    ])
    .areas(f.area());
    // An agent with no parent and no children has nothing to draw.
    let family = sidebar
        .selected()
        .filter(|_| sidebar.navigation.family && sidebar.error.is_none() && !sidebar.quota.open)
        .map(|selected| family::family(&sidebar.all_agents, selected))
        .filter(|family| !family.alone());
    let task_items = tasks::items(
        sidebar.tasks.rows(),
        sidebar
            .list
            .selected()
            .and_then(|row| row.checked_sub(sidebar.agents.len())),
        sidebar.in_use.as_deref(),
        f.area().width.saturating_sub(2) as usize,
    );
    let tasks_height = if sidebar.quota.open {
        0
    } else {
        task_items
            .iter()
            .map(|item| item.height() as u16)
            .sum::<u16>()
            .min(body_area.height.saturating_sub(3))
    };
    // Reserve tasks first; the family shares the remaining room with agents.
    let remaining = body_area.height.saturating_sub(tasks_height);
    // The family takes at most half the remaining height.
    let family_height = family
        .as_ref()
        .map_or(0, |family| (family.height() + 2).min(remaining / 2));
    let [list_area, family_area, tasks_area] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(family_height),
        Constraint::Length(tasks_height),
    ])
    .areas(body_area);
    if let Some(family) = &family {
        let block = panel(Line::from(" graph "));
        let inner = block.inner(family_area);
        f.render_widget(block, family_area);
        family.render(inner, f.buffer_mut());
    }
    if sidebar.quota.pinned {
        if sidebar.quota.open {
            sidebar.quota.draw(f, quota_area);
        } else {
            sidebar.quota.draw_panel(f, quota_area);
        }
    }
    let tasks_area = tasks_area.inner(ratatui::layout::Margin::new(1, 0));
    let mut task_state = ListState::default().with_selected(
        sidebar
            .list
            .selected()
            .and_then(|row| row.checked_sub(sidebar.agents.len())),
    );
    fill_viewport(&mut task_state, &task_items, tasks_area.height);
    f.render_stateful_widget(
        List::new(task_items.iter().cloned()),
        tasks_area,
        &mut task_state,
    );
    let task_anchor = task_state.selected().map(|selected| {
        tasks_area.y
            + task_items
                .iter()
                .skip(task_state.offset())
                .take(selected.saturating_sub(task_state.offset()) + 1)
                .map(|item| item.height() as u16)
                .sum::<u16>()
                .saturating_sub(1)
    });
    let inner = list_area.width.saturating_sub(2) as usize;
    let block = panel(list_title(sidebar));
    let content = block.inner(list_area);
    f.render_widget(block, list_area);
    let restore = restore::top_lines(sidebar.restore.pending, inner);
    let [mode_area, restore_area, agents_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(restore.len() as u16),
        Constraint::Min(0),
    ])
    .areas(content);
    f.render_widget(Paragraph::new(restore), restore_area);
    let mode = format!(
        " d {}",
        sidebar.navigation.filter.map_or("all", State::as_str)
    );
    let role = crate::ui::orchestrator_filter(sidebar.navigation.orchestrators);
    let room = inner.saturating_sub(mode.chars().count() + role.width());
    let mut top = vec![Span::styled(mode, LAVENDER), role];
    top.extend(query_fields(&sidebar.navigation, room));
    f.render_widget(Paragraph::new(Line::from(top)), mode_area);
    if let Some(e) = &sidebar.error {
        daemon_down(
            f,
            agents_area,
            ratatui::widgets::Block::default(),
            sidebar,
            e,
        );
    } else if sidebar.agents.is_empty() {
        let none = no_agents(sidebar);
        let text = if sidebar.all_agents.is_empty() {
            [none[0].as_str(), none[1].as_str()]
        } else {
            ["no matching agents", "m orchestrators · esc clears filters"]
        };
        message(
            f,
            agents_area,
            ratatui::widgets::Block::default(),
            TEXT,
            &text,
        );
    } else {
        let selected = sidebar.list.selected();
        let items = items(
            &sidebar.agents,
            &sidebar.all_agents,
            selected,
            sidebar.editing.as_ref().map(|edit| &edit.name),
            sidebar.in_use.as_deref(),
            &sidebar.navigation.pattern,
            inner,
        );
        let mut agent_state = sidebar.list;
        if sidebar.selected_task().is_some() {
            agent_state.select(None);
        }
        fill_viewport(&mut agent_state, &items, agents_area.height);
        sidebar.page_rows = rows_shown(&agent_state, &items, agents_area.height);
        f.render_stateful_widget(
            List::new(items.iter().cloned()),
            agents_area,
            &mut agent_state,
        );
        sidebar.clickable = agent_rows(&sidebar.agents, &items, agent_state.offset(), agents_area);
        *sidebar.list.offset_mut() = agent_state.offset();
    }

    let footer = confirmation.map_or_else(
        || {
            let mut lines = if sidebar.navigation.search.is_some() {
                vec![hints(&[("^j/^k", "browse"), ("^w ^u", "clear")])]
            } else if sidebar.navigation.jump.is_some() {
                vec![hints(&[("type", "find a row"), ("^w ^u", "clear")])]
            } else {
                KEY_HINTS.iter().map(|keys| hints(keys)).collect()
            };
            // The same height while typing, so the list never jumps.
            lines.resize(FOOTER_HEIGHT as usize - 1, Line::default());
            lines.push(footer(sidebar, inner + 2, index::now_ms()));
            Text::from(lines)
        },
        Text::from,
    );
    f.render_widget(Paragraph::new(footer), help_area);
    let anchor = task_anchor.or_else(|| {
        sidebar
            .clickable
            .iter()
            .find(|(_, row)| Some(*row) == sidebar.list.selected())
            .map(|(y, _)| *y)
    });
    crate::ui::draw_kill_confirmation(f, sidebar, body_area, anchor.unwrap_or(agents_area.y));
}

/// The main keys, always at the bottom of the sidebar; each line fits its narrowest width.
/// Search and filters are named at the top of the list.
const KEY_HINTS: [&[(&str, &str)]; 3] = [
    &[("c", "new"), ("x", "kill"), ("z", "clean"), ("h", "recent")],
    &[("p", "graph"), ("u", "quota"), ("v", "move")],
    &[("w", "workspaces"), ("o", "configure"), ("?", "keys")],
];
/// The key hints, then a line for events, notices and the selection's own keys.
const FOOTER_HEIGHT: u16 = KEY_HINTS.len() as u16 + 1;

/// Prompts that use the footer rather than the selected-row overlay.
pub(crate) fn confirmation_footer(
    sidebar: &Sidebar,
    width: usize,
    height: usize,
) -> Option<Vec<Line<'static>>> {
    sidebar
        .cleaning
        .as_ref()
        .map(|cleanup| cleanup_footer(cleanup, width))
        .or_else(|| {
            sidebar
                .new_agent
                .as_ref()
                .map(|picker| new_agent_footer(picker, width))
        })
        .or_else(|| {
            sidebar
                .project_rename
                .as_ref()
                .map(|edit| project_rename::footer(edit, width))
        })
        .or_else(|| {
            sidebar
                .project_move
                .as_ref()
                .map(|picker| project_move::footer(picker, width, height / 2))
        })
}

pub(crate) fn kill_confirmation(sidebar: &Sidebar, width: usize) -> Option<Vec<Line<'static>>> {
    if sidebar.killing.is_none() && sidebar.tasks.stopping.is_none() {
        return None;
    }
    let mut lines = vec![Line::styled(
        " kill [y/n] ",
        Style::default().fg(TEXT).bold(),
    )];
    if let Some(kill) = &sidebar.killing
        && !kill.ends_sessions.is_empty()
    {
        lines.push(Line::styled(
            truncate(
                &format!(" ends session {}", kill.ends_sessions.join(", ")),
                width,
            ),
            colour(State::Blocked),
        ));
    }
    Some(lines)
}

fn cleanup_footer(confirmation: &CleanupConfirmation, width: usize) -> Vec<Line<'static>> {
    vec![
        Line::styled(
            truncate(
                &format!(" clean up {}? [Y/n]", confirmation.workspace),
                width,
            ),
            Style::default().fg(TEXT).bold(),
        ),
        Line::styled(
            truncate(&format!(" via {}", confirmation.command), width),
            SUBTEXT,
        ),
    ]
}

fn new_agent_footer(picker: &NewAgent, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(
        truncate(&format!(" new agent in {}", picker.session), width),
        Style::default().fg(TEXT).bold(),
    )];
    lines.extend(NEW_AGENT_KINDS.iter().enumerate().map(|(row, kind)| {
        if row == picker.selected {
            Line::styled(
                truncate(&format!(" ▌ {}", kind.as_str()), width),
                Style::default().fg(TEXT).bold(),
            )
        } else {
            Line::styled(truncate(&format!("   {}", kind.as_str()), width), SUBTEXT)
        }
    }));
    lines.push(hints(&[("⏎", "start"), ("esc", "cancel")]));
    lines
}

/// Local failures and rename controls take priority; a shared event never hides them.
fn footer(sidebar: &Sidebar, width: usize, now: u64) -> Line<'static> {
    status_footer(sidebar, width).unwrap_or_else(|| {
        match sidebar
            .recent_event
            .as_ref()
            .filter(|event| event.is_live(now))
        {
            Some(event) => {
                let state = event.state.state();
                Line::styled(
                    truncate(
                        &format!(" {} {} {}", icon(state), event.name, state.as_str()),
                        width,
                    ),
                    colour(state),
                )
            }
            None if sidebar.global_keys.off => Line::from(keys_off(&sidebar.global_keys)),
            None if sidebar.selected_task().is_some() => {
                hints(&[("⏎", "open"), ("x", "stop"), ("R", "restart")])
            }
            None if sidebar.tasks.exist() => hints(&[("⏎", "go to agent"), ("t", "tasks")]),
            None => hints(&[("⏎", "go to agent")]),
        }
    })
}

/// ` Agent Plane keys off · prefix o`, for the bottom left of the sidebar and the picker.
pub(crate) fn keys_off(keys: &crate::tmux::GlobalKeys) -> Span<'static> {
    let text = match &keys.toggle {
        Some(key) => format!(" Agent Plane keys off · prefix {key} "),
        None => " Agent Plane keys off ".into(),
    };
    Span::styled(text, Style::default().fg(crate::quota::render::YELLOW))
}

/// What this list is in the middle of, if anything.
pub(crate) fn status_footer(sidebar: &Sidebar, width: usize) -> Option<Line<'static>> {
    Some(match (&sidebar.notice, &sidebar.editing) {
        (Some(notice), _) => Line::styled(
            truncate(&format!(" {notice}"), width),
            colour(State::Blocked),
        ),
        (None, Some(_)) => hints(&[("⏎", "save"), ("esc", "cancel"), ("^w ^u", "clear")]),
        (None, None) if sidebar.navigation.search.is_some() => {
            hints(&[("⏎", "open"), ("/", "freeze"), ("esc", "cancel")])
        }
        (None, None) if sidebar.navigation.jump.is_some() => {
            hints(&[("⏎", "keep"), ("esc", "cancel")])
        }
        (None, None) if !sidebar.navigation.pattern.is_empty() => {
            hints(&[("n N", "next/prev"), ("⏎", "open"), ("esc", "clear")])
        }
        (None, None)
            if sidebar.cleanup.as_ref().is_some_and(|c| {
                c.running || index::now_ms().saturating_sub(c.updated_at) < CLEANUP_RESULT_MS
            }) =>
        {
            let cleanup = sidebar.cleanup.as_ref().expect("checked above");
            Line::styled(
                truncate(&format!(" {}", cleanup.message), width),
                if cleanup.failed {
                    colour(State::Blocked)
                } else {
                    SUBTEXT
                },
            )
        }
        (None, None) => return None,
    })
}

/// One item per agent, grouped under a heading per tmux session in that session's picker colour,
/// with a blank line between sessions. An agent is its name and state, then its description on a
/// dimmer line. The selected agent gets an accent bar and a background; its heading does not. `all` is every agent, filtered out or not, so no search recolours a session.
fn items<'a>(
    agents: &'a [Agent],
    all: &[Agent],
    selected: Option<usize>,
    editing: Option<&String>,
    in_use: Option<&str>,
    search: &str,
    width: usize,
) -> Vec<ListItem<'a>> {
    let mut session = None;
    agents
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let mut lines = Vec::new();
            if session != Some(&a.session) {
                session = Some(&a.session);
                if i > 0 {
                    lines.push(Line::default());
                }
                let name = truncate(&a.session, width.saturating_sub(4));
                let rule = "─".repeat(width.saturating_sub(name.chars().count() + 3));
                let mut heading = vec![Span::raw(" ")];
                heading.extend(marked(
                    &a.session,
                    width.saturating_sub(4),
                    search,
                    Style::default().fg(group_colour(all, &a.session)).bold(),
                ));
                heading.push(Span::styled(format!(" {rule}"), SURFACE2));
                lines.push(Line::from(heading));
            }
            let is_selected = selected == Some(i);
            let renaming = editing.filter(|_| is_selected);
            let bar = Span::styled(if is_selected { "▌" } else { " " }, colour(a.state));

            let status = format!("{} {} ", a.state.as_str(), age(a.state_since));
            let group = group_colour(all, &a.session);
            let badge = crate::ui::orchestrator_badge(a, group);
            let name_width =
                width.saturating_sub(status.len() + 4 + badge.as_ref().map_or(0, Span::width));
            let name = match renaming {
                // Keep the end of a long name in view, where the cursor is.
                Some(typed) => {
                    let shown: String = typed
                        .chars()
                        .rev()
                        .take(name_width.saturating_sub(1))
                        .collect();
                    vec![Span::styled(
                        shown.chars().rev().collect::<String>() + "▏",
                        Style::default()
                            .fg(colour(State::Done))
                            .add_modifier(Modifier::UNDERLINED),
                    )]
                }
                None => marked(
                    &a.name,
                    name_width,
                    search,
                    name_style(a, in_use == Some(a.pane.as_str()), group),
                ),
            };
            let mut first = vec![
                bar.clone(),
                Span::styled(format!("{} ", icon(a.state)), colour(a.state)),
            ];
            first.extend(name);
            first.extend(badge);
            let first = Line::from(first);
            let first = right(first, Span::styled(status, state_style(a.state)), width);

            // The description sits under its name, a step dimmer, so the names read as a column.
            // An agent with none takes one line.
            let (task, task_style) = task(a, OVERLAY1);
            let mut second = vec![bar, Span::raw("  ")];
            second.extend(marked(task, width.saturating_sub(4), search, task_style));
            let second = (!task.is_empty()).then(|| Line::from(second));

            for line in std::iter::once(first).chain(second) {
                lines.push(if is_selected {
                    fill(line, width).style(Style::default().bg(SURFACE0))
                } else {
                    line
                });
            }
            ListItem::new(lines)
        })
        .collect()
}

/// The screen rows of each agent's own lines, from `offset` down: session headings and the gaps
/// above them belong to no agent.
fn agent_rows(
    agents: &[Agent],
    items: &[ListItem],
    offset: usize,
    area: Rect,
) -> Vec<(u16, usize)> {
    let mut rows = Vec::new();
    let mut y = area.y;
    for (i, item) in items.iter().enumerate().skip(offset) {
        let heading = match i.checked_sub(1) {
            None => 1,
            Some(previous) if agents[previous].session != agents[i].session => 2,
            Some(_) => 0,
        };
        let end = y + item.height() as u16;
        rows.extend((y + heading..end.min(area.bottom())).map(|row| (row, i)));
        if end >= area.bottom() {
            break;
        }
        y = end;
    }
    rows
}

/// `line` with `end` pushed to the right edge of `width` columns.
fn right<'a>(mut line: Line<'a>, end: Span<'a>, width: usize) -> Line<'a> {
    let pad = width.saturating_sub(line.width() + end.width());
    line.spans.push(Span::raw(" ".repeat(pad)));
    line.spans.push(end);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_prompt_names_the_workspace_and_any_other_key_cancels_without_replay() {
        for code in [KeyCode::Esc, KeyCode::Char('n'), KeyCode::Char('x')] {
            let mut sidebar = showing(vec![agent("%1", State::Done)]);
            sidebar.cleaning = Some(CleanupConfirmation {
                workspace: "main".into(),
                command: "agy".into(),
            });
            let footer = confirmation_footer(&sidebar, 60, 30).unwrap();
            assert_eq!(footer[0].to_string(), " clean up main? [Y/n]");
            assert_eq!(footer[1].to_string(), " via agy");
            assert!(sidebar.action_key(KeyEvent::from(code), Origin::Popup("/dev/x")));
            assert!(sidebar.cleaning.is_none() && sidebar.killing.is_none());
            assert!(sidebar.notice.is_none());
        }
    }

    #[test]
    fn a_running_or_recent_cleanup_shows_in_the_footer() {
        let mut sidebar = showing(Vec::new());
        assert!(status_footer(&sidebar, 40).is_none());
        let status = |running, updated_at| crate::cleanup::Status {
            workspace: "main".into(),
            running,
            failed: false,
            message: "closed 2 agents".into(),
            updated_at,
        };
        sidebar.cleanup = Some(status(true, 0));
        assert_eq!(
            status_footer(&sidebar, 40).unwrap().to_string(),
            " closed 2 agents"
        );
        sidebar.cleanup = Some(status(false, 0));
        assert!(status_footer(&sidebar, 40).is_none());
        sidebar.cleanup = Some(status(false, index::now_ms()));
        assert!(status_footer(&sidebar, 40).is_some());
    }

    #[test]
    fn new_agent_picker_pins_the_project_and_consumes_its_keys() {
        let mut sidebar = showing(vec![agent("%1", State::Idle)]);
        let selected = sidebar.selected().unwrap().session.clone();
        assert!(sidebar.new_agent_key(KeyEvent::from(KeyCode::Char('c')), Origin::Sidebar("%9")));
        assert_eq!(sidebar.new_agent.as_ref().unwrap().session, selected);
        for code in [KeyCode::Char('x'), KeyCode::Char('q'), KeyCode::Char('?')] {
            assert!(sidebar.new_agent_key(KeyEvent::from(code), Origin::Sidebar("%9")));
        }
        assert!(sidebar.killing.is_none());
        assert!(sidebar.new_agent_key(KeyEvent::from(KeyCode::Up), Origin::Sidebar("%9")));
        assert_eq!(
            sidebar.new_agent.as_ref().unwrap().selected,
            NEW_AGENT_KINDS.len() - 1
        );
        assert!(sidebar.new_agent_key(KeyEvent::from(KeyCode::Down), Origin::Sidebar("%9")));
        assert_eq!(sidebar.new_agent.as_ref().unwrap().selected, 0);
        assert!(sidebar.new_agent_key(KeyEvent::from(KeyCode::Esc), Origin::Sidebar("%9")));
        assert!(sidebar.new_agent.is_none());
        assert!(!sidebar.new_agent_key(KeyEvent::from(KeyCode::Char('j')), Origin::Sidebar("%9")));
    }

    #[test]
    fn new_agent_kinds_all_start_without_a_task() {
        for kind in NEW_AGENT_KINDS {
            assert!((kind.adapter().launch)(None, &[]).is_ok());
        }
    }

    #[test]
    fn new_agent_needs_a_selected_project() {
        let mut sidebar = showing(vec![]);
        assert!(sidebar.new_agent_key(KeyEvent::from(KeyCode::Char('c')), Origin::Sidebar("%9")));
        assert!(sidebar.new_agent.is_none());
        assert!(sidebar.notice.is_some());
    }

    use crate::index::EventState;

    #[test]
    fn help_closing_keys_never_act_on_the_list_and_question_mark_is_literal_in_edits() {
        let mut sidebar = Sidebar {
            all_agents: vec![agent("%1", State::Working)],
            ..Sidebar::default()
        };
        sidebar.navigation.order = vec!["%1".into()];
        sidebar.rebuild();
        for key in [
            KeyCode::Char('q'),
            KeyCode::Char('x'),
            KeyCode::Char('j'),
            KeyCode::Enter,
            KeyCode::Esc,
        ] {
            assert!(!sidebar.key(KeyEvent::from(KeyCode::Char('?'))));
            assert!(sidebar.help.open);
            assert!(!sidebar.key(KeyEvent::from(key)));
            assert!(!sidebar.help.open);
            assert_eq!(sidebar.selected().unwrap().pane, "%1");
            assert!(sidebar.killing.is_none());
        }
        press(&mut sidebar, KeyCode::Char('f'));
        press(&mut sidebar, KeyCode::Char('?'));
        assert_eq!(sidebar.navigation.query, "?");
        assert!(!sidebar.help.open);
        press(&mut sidebar, KeyCode::Esc);
        press(&mut sidebar, KeyCode::Char('r'));
        let before = sidebar.editing.as_ref().unwrap().name.clone();
        press(&mut sidebar, KeyCode::Char('?'));
        assert_eq!(sidebar.editing.as_ref().unwrap().name, before + "?");
        assert!(!sidebar.help.open);
    }

    #[test]
    fn help_footer_hint_and_confirmation_render_without_overlap() {
        use ratatui::{Terminal, backend::TestBackend};
        for height in [1, 2, 3, 4, 8, 28] {
            let mut terminal = Terminal::new(TestBackend::new(38, height)).unwrap();
            let mut sidebar = Sidebar::default();
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
            assert!(footer(&sidebar, 38, index::now_ms()).width() <= 38);
            assert!(
                footer(&sidebar, 38, index::now_ms())
                    .to_string()
                    .contains("go to agent")
            );
            sidebar.help_key(KeyEvent::from(KeyCode::Char('?')));
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
            sidebar.help_key(KeyEvent::from(KeyCode::Char('q')));
            sidebar.killing = Some(confirmation(State::Working));
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
            sidebar.help_key(KeyEvent::from(KeyCode::Char('?')));
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
            let help: String = (0..height)
                .map(|y| {
                    (0..38)
                        .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect();
            assert!(!help.contains("o configure"));
            assert!(!help.contains("? [Y/n]"));
            sidebar.help_key(KeyEvent::from(KeyCode::Char('x')));
            assert!(sidebar.killing.is_some());
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
        }
    }

    #[test]
    fn the_bottom_line_says_when_global_keys_are_off_after_any_event() {
        let mut sidebar = Sidebar {
            global_keys: crate::tmux::GlobalKeys {
                off: true,
                toggle: Some("o".into()),
            },
            recent_event: Some(RecentEvent {
                name: "grok-support".into(),
                workspace: "main".into(),
                state: EventState::Done,
                occurred_at: 100,
                expires_at: 5100,
            }),
            ..Sidebar::default()
        };
        assert_eq!(
            footer(&sidebar, 38, 100).to_string(),
            " ✓ grok-support done"
        );
        assert_eq!(
            footer(&sidebar, 38, 5100).to_string(),
            " Agent Plane keys off · prefix o "
        );
        sidebar.global_keys.off = false;
        assert!(
            footer(&sidebar, 38, 5100)
                .to_string()
                .contains("go to agent")
        );
    }

    #[test]
    fn footer_priority_expiry_and_state_colour() {
        let mut sidebar = Sidebar {
            agents: Vec::new(),
            list: ListState::default(),
            error: None,
            editing: None,
            notice: None,
            recent_event: Some(RecentEvent {
                name: "grok-support".into(),
                workspace: "main".into(),
                state: EventState::Done,
                occurred_at: 100,
                expires_at: 5100,
            }),
            ..Sidebar::default()
        };
        for (event_state, state, expected) in [
            (EventState::Done, State::Done, " ✓ grok-support done"),
            (
                EventState::Blocked,
                State::Blocked,
                " ◆ grok-support blocked",
            ),
        ] {
            sidebar.recent_event.as_mut().unwrap().state = event_state;
            let line = footer(&sidebar, 38, 100);
            assert_eq!(line.to_string(), expected);
            assert_eq!(line.style.fg, Some(colour(state)));
        }
        assert!(
            footer(&sidebar, 38, 5100)
                .to_string()
                .contains("go to agent")
        );
        sidebar.navigation.search = Some(SearchEdit {
            query: String::new(),
            pane: None,
        });
        assert!(footer(&sidebar, 38, 100).to_string().contains("open"));
        assert!(footer(&sidebar, 38, 100).to_string().contains("freeze"));
        sidebar.editing = Some(Rename {
            pane: "%1".into(),
            name: "rename".into(),
        });
        assert!(footer(&sidebar, 38, 100).to_string().contains("save"));
        sidebar.notice = Some("rename failed".into());
        assert_eq!(footer(&sidebar, 38, 100).to_string(), " rename failed");
        assert_eq!(footer(&sidebar, 8, 100).to_string(), " rename…");
    }

    pub(super) fn agent(pane: &str, state: State) -> Agent {
        Agent {
            name: format!("agent-{pane}"),
            pane: pane.into(),
            kind: index::Kind::Pi,
            state,
            detail: None,
            title: "Review payment flow".into(),
            location: "work:1.1".into(),
            session: "work".into(),
            workspace: "main".into(),
            window: "@1".into(),
            cwd: "/tmp/checkout".into(),
            parent: None,
            parent_ended: false,
            orchestrator: false,
            process_id: 0,
            session_id: None,
            state_since: 0,
            completions: 0,
            reported_completions: None,
            completion_epoch: None,
            project_slot: None,
            visible: false,
        }
    }

    /// A sidebar showing `agents` in the order given.
    pub(super) fn showing(agents: Vec<Agent>) -> Sidebar {
        let mut sidebar = Sidebar {
            navigation: Navigation {
                order: agents.iter().map(|a| a.pane.clone()).collect(),
                ..Navigation::default()
            },
            all_agents: agents,
            workspace: Some("main".into()),
            ..Sidebar::default()
        };
        sidebar.rebuild();
        sidebar
    }

    fn press(sidebar: &mut Sidebar, code: KeyCode) {
        sidebar.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn matches(query: &str, agent: &Agent) -> bool {
        !rank(&mut Matcher::default(), query, std::slice::from_ref(agent)).is_empty()
    }

    #[test]
    fn fuzzy_search_matches_case_insensitive_ordered_characters() {
        let mut a = agent("%1", State::Idle);
        a.name = "Sidebar-Search".into();
        a.title.clear();
        a.session = "pro".into();
        for (query, expected) in [
            ("", true),
            ("SIDEBAR", true),
            ("sbsrch", true),
            ("s-s", true),
            ("rsbs", false),
            ("sss", false),
            ("sidebar-search-search", false),
            ("missing", false),
        ] {
            assert_eq!(matches(query, &a), expected, "{query:?}");
        }
        a.name = "Éclair-Über".into();
        assert!(matches("éLÜB", &a));
    }

    #[test]
    fn fuzzy_search_covers_name_project_and_description_only() {
        let mut a = agent("%1", State::Blocked);
        a.name = "api-builder".into();
        a.detail = Some("Confirm permission".into());
        for query in [
            "ABLD",   // Agent name.
            "WRK",    // Project: the tmux session.
            "RVPMT",  // Task title, retained even while blocked.
            "CNFPRM", // The displayed blocked description.
            "ABLD RVPMT",
            "RVPMT ABLD",
            "CNFPRM WRK ABLD RVPMT",
        ] {
            assert!(matches(query, &a), "{query:?}");
        }
        // Paths would match nearly everything.
        for query in ["TMP/CKT", "work:1"] {
            assert!(!matches(query, &a), "{query:?}");
        }
    }

    #[test]
    fn search_ranks_best_first_and_composes_with_filters_and_edits() {
        let mut agents = vec![
            agent("%1", State::Working),
            agent("%2", State::Blocked),
            agent("%3", State::Idle),
        ];
        agents[0].name = "api-builder".into();
        agents[1].name = "abld".into(); // The tighter match goes first.
        agents[2].name = "zzz".into();
        agents[2].title = "Unrelated task".into();
        let mut sidebar = showing(agents);
        sidebar.navigation.order = ["%1", "%2", "%3"].map(String::from).to_vec();
        sidebar.rebuild();
        sidebar.select(Some(0));
        press(&mut sidebar, KeyCode::Char('f'));
        for c in "ABLD RVPMT".chars() {
            press(&mut sidebar, KeyCode::Char(c));
            assert!(sidebar.navigation.search.is_some());
        }
        assert_eq!(order(&sidebar), ["%2", "%1"]);
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        press(&mut sidebar, KeyCode::Down);
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        press(&mut sidebar, KeyCode::Char('/'));
        assert!(sidebar.navigation.search.is_none());
        assert_eq!(order(&sidebar), ["%2", "%1"]);
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        press(&mut sidebar, KeyCode::Char('d'));
        assert_eq!(sidebar.navigation.filter, Some(State::Blocked));
        assert_eq!(order(&sidebar), ["%2"]);
        sidebar.all_agents[1].state = State::Idle;
        sidebar.rebuild();
        assert!(sidebar.agents.is_empty());
        assert_eq!(sidebar.navigation.filter, Some(State::Blocked));
        press(&mut sidebar, KeyCode::Char('d'));
        assert_eq!(sidebar.navigation.filter, Some(State::Working));
        press(&mut sidebar, KeyCode::Char('f'));
        press(&mut sidebar, KeyCode::Char('z'));
        assert!(sidebar.agents.is_empty());
        press(&mut sidebar, KeyCode::Backspace);
        assert_eq!(order(&sidebar), ["%1"]);
        sidebar.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(sidebar.navigation.query, "ABLD ");
        sidebar.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert!(sidebar.navigation.query.is_empty());
        press(&mut sidebar, KeyCode::Esc);
        assert_eq!(sidebar.navigation.query, "ABLD RVPMT");
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        press(&mut sidebar, KeyCode::Esc);
        assert!(sidebar.navigation.query.is_empty());
    }

    #[test]
    fn selection_priority_and_identity() {
        let mut sidebar = showing(vec![
            agent("%3", State::Blocked),
            agent("%2", State::Done),
            agent("%1", State::Working),
        ]);
        assert_eq!(sidebar.navigation.pane.as_deref(), Some("%3"));
        press(&mut sidebar, KeyCode::Down);
        assert_eq!(sidebar.navigation.pane.as_deref(), Some("%2"));
        sidebar.all_agents.reverse();
        sidebar.rebuild();
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        sidebar.all_agents.retain(|a| a.pane != "%2");
        sidebar.rebuild();
        assert_eq!(sidebar.selected().unwrap().pane, "%3");
    }

    #[test]
    fn home_goes_to_the_first_agent() {
        let mut sidebar = showing(vec![
            agent("%1", State::Idle),
            agent("%2", State::Idle),
            agent("%3", State::Idle),
        ]);
        sidebar.select(Some(2));
        press(&mut sidebar, KeyCode::Home);
        assert_eq!(sidebar.navigation.pane.as_deref(), Some("%1"));
        // In a search, g is text.
        press(&mut sidebar, KeyCode::Char('f'));
        press(&mut sidebar, KeyCode::Char('g'));
        assert_eq!(sidebar.navigation.query, "g");
        let mut empty = showing(vec![]);
        press(&mut empty, KeyCode::Home);
        assert!(empty.selected().is_none());
    }

    #[test]
    fn gg_needs_two_consecutive_keys_and_leaves_the_graph_alone() {
        let mut sidebar = searchable();
        sidebar.select(Some(3));
        let graph = sidebar.navigation.family;
        press(&mut sidebar, KeyCode::Char('g'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::Char('j'));
        press(&mut sidebar, KeyCode::Char('j'));
        press(&mut sidebar, KeyCode::Char('g'));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        sidebar.rebuild(); // An index refresh keeps the pending g.
        press(&mut sidebar, KeyCode::Char('g'));
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        assert_eq!(sidebar.navigation.family, graph);
        // Actions that consume their own keys also interrupt the sequence.
        sidebar.select(Some(3));
        press(&mut sidebar, KeyCode::Char('g'));
        assert!(sidebar.action_key(KeyEvent::from(KeyCode::Char('c')), Origin::Popup("client")));
        assert!(sidebar.action_key(KeyEvent::from(KeyCode::Esc), Origin::Popup("client")));
        press(&mut sidebar, KeyCode::Char('g'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::Char('g'));
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        let mut empty = showing(vec![]);
        press(&mut empty, KeyCode::Char('g'));
        press(&mut empty, KeyCode::Char('g'));
        assert!(empty.selected().is_none());
    }

    fn projects() -> Sidebar {
        let mut agents: Vec<_> = (1..=6)
            .map(|i| agent(&format!("%{i}"), State::Idle))
            .collect();
        for (agent, project) in agents.iter_mut().zip([
            "agent-signals",
            "agent-signals",
            "agent-tools",
            "agent-tools",
            "work",
            "work",
        ]) {
            agent.session = project.into();
            agent.name = format!("worker-{}", agent.pane);
        }
        showing(agents)
    }

    #[test]
    fn braces_stop_at_each_project_top_and_bottom_and_at_the_edges() {
        let mut agents: Vec<_> = (1..=7)
            .map(|i| agent(&format!("%{i}"), State::Idle))
            .collect();
        for (agent, project) in agents.iter_mut().zip(["a", "a", "a", "b", "c", "c", "c"]) {
            agent.session = project.into();
        }
        let mut sidebar = showing(agents);
        sidebar.select(Some(1));
        for (key, pane) in [
            ('}', "%3"),
            ('}', "%4"),
            ('}', "%5"),
            ('}', "%7"),
            ('}', "%7"),
            ('{', "%5"),
            ('{', "%4"),
            ('{', "%3"),
            ('{', "%1"),
            ('{', "%1"),
        ] {
            press(&mut sidebar, KeyCode::Char(key));
            assert_eq!(sidebar.selected().unwrap().pane, pane);
        }
        sidebar.select(Some(5));
        press(&mut sidebar, KeyCode::Char('{'));
        assert_eq!(sidebar.selected().unwrap().pane, "%5");
        // Tops and bottoms are the agents that survive the current filters.
        for row in [1, 2, 5] {
            sidebar.all_agents[row].state = State::Blocked;
        }
        sidebar.navigation.filter = Some(State::Blocked);
        sidebar.rebuild();
        sidebar.select(Some(0));
        for (key, pane) in [('}', "%3"), ('}', "%6"), ('{', "%3"), ('{', "%2")] {
            press(&mut sidebar, KeyCode::Char(key));
            assert_eq!(sidebar.selected().unwrap().pane, pane);
        }
        let mut empty = showing(vec![]);
        for c in ['{', '}'] {
            press(&mut empty, KeyCode::Char(c));
            assert!(empty.selected().is_none());
        }
    }

    #[test]
    fn ctrl_d_and_u_move_half_the_rows_shown_and_stop_at_the_edges() {
        let mut sidebar = showing(
            (1..=9)
                .map(|i| agent(&format!("%{i}"), State::Idle))
                .collect(),
        );
        sidebar.page_rows = 6;
        sidebar.select(Some(0));
        for (c, pane) in [
            ('d', "%4"),
            ('d', "%7"),
            ('d', "%9"),
            ('u', "%6"),
            ('u', "%3"),
            ('u', "%1"),
        ] {
            sidebar.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
            assert_eq!(sidebar.selected().unwrap().pane, pane);
        }
        // The selection lands mid-viewport, as with `zz`.
        for _ in 0..2 {
            sidebar.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        assert_eq!(sidebar.selected().unwrap().pane, "%7");
        assert_eq!(sidebar.list.offset(), 3);
        press(&mut sidebar, KeyCode::PageUp);
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::PageDown);
        assert_eq!(sidebar.selected().unwrap().pane, "%7");
        // Only plain `d` cycles the state filter.
        assert_eq!(sidebar.navigation.filter, None);
        let mut empty = showing(vec![]);
        empty.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert!(empty.selected().is_none());
    }

    #[test]
    fn project_search_cycles_project_tops_and_agent_matches_together() {
        let mut sidebar = projects();
        sidebar.all_agents[3].title = "review agent integration".into();
        sidebar.rebuild();
        sidebar.select(Some(5));
        type_jump(&mut sidebar, "AgEnT");
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        press(&mut sidebar, KeyCode::Enter);
        for pane in ["%3", "%4", "%1"] {
            press(&mut sidebar, KeyCode::Char('n'));
            assert_eq!(sidebar.selected().unwrap().pane, pane);
        }
        press(&mut sidebar, KeyCode::Char('N'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::Esc);
        sidebar.all_agents[1].state = State::Blocked;
        sidebar.navigation.filter = Some(State::Blocked);
        sidebar.rebuild();
        type_jump(&mut sidebar, "signals");
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        press(&mut sidebar, KeyCode::Enter);
        assert_eq!(sidebar.navigation.pattern, "signals");
        press(&mut sidebar, KeyCode::Char('n'));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
    }

    #[test]
    fn filters_compose_with_query_and_never_change_on_refresh() {
        let mut sidebar = showing(vec![
            agent("%1", State::Working),
            agent("%2", State::Done),
            agent("%3", State::Blocked),
            agent("%4", State::Idle),
        ]);
        for expected in [
            Some(State::Blocked),
            Some(State::Done),
            Some(State::Working),
            Some(State::Idle),
            None,
        ] {
            press(&mut sidebar, KeyCode::Char('d'));
            assert_eq!(sidebar.navigation.filter, expected);
        }
        sidebar.navigation.query = "AGENT-%2".into();
        sidebar.rebuild();
        press(&mut sidebar, KeyCode::Char('d'));
        assert_eq!(sidebar.navigation.filter, Some(State::Done));
        sidebar.all_agents[1].state = State::Idle;
        sidebar.rebuild();
        assert_eq!(sidebar.navigation.filter, Some(State::Done));
        assert!(sidebar.selected().is_none());
        press(&mut sidebar, KeyCode::Char('d'));
        assert_eq!(sidebar.navigation.filter, Some(State::Idle));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        sidebar.navigation.query = "no such agent".into();
        sidebar.rebuild();
        press(&mut sidebar, KeyCode::Char('d'));
        assert_eq!(sidebar.navigation.filter, None);
        assert!(sidebar.agents.is_empty());
    }

    fn order(sidebar: &Sidebar) -> Vec<&str> {
        sidebar.agents.iter().map(|a| a.pane.as_str()).collect()
    }

    fn index_at(updated_at: u64, agents: &[Agent], order: &[&str]) -> Index {
        Index {
            updated_at,
            agents: agents.to_vec(),
            recent_event: None,
            windows: Vec::new(),
            order: order.iter().map(|pane| pane.to_string()).collect(),
            last_agent: None,
            workspace: "main".into(),
            ..Index::default()
        }
    }

    #[test]
    fn rows_come_from_the_published_order_and_only_badges_change() {
        let mut agents = vec![
            agent("%1", State::Idle),
            agent("%2", State::Done),
            agent("%3", State::Blocked),
        ];
        let mut sidebar = showing(agents.clone());
        sidebar.apply(
            index_at(1, &agents, &["%3", "%2", "%1"]),
            Origin::Sidebar("%9"),
        );
        assert_eq!(order(&sidebar), ["%3", "%2", "%1"]);
        sidebar.select(Some(1));
        // Live badges in fixed rows, with identity surviving.
        agents[0].state = State::Blocked;
        agents[2].state = State::Idle;
        sidebar.apply(
            index_at(2, &agents, &["%3", "%2", "%1"]),
            Origin::Sidebar("%9"),
        );
        assert_eq!(order(&sidebar), ["%3", "%2", "%1"]);
        assert_eq!(sidebar.agents[0].state, State::Idle);
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
    }

    #[test]
    fn sessions_stay_sorted_and_a_withdrawn_agent_returns_to_its_row() {
        let mut other = agent("%3", State::Idle);
        other.session = "alpha".into();
        let agents = vec![agent("%1", State::Idle), agent("%2", State::Idle), other];
        let mut sidebar = showing(agents.clone());
        sidebar.apply(
            index_at(1, &agents, &["%2", "%1", "%3"]),
            Origin::Sidebar("%9"),
        );
        assert_eq!(order(&sidebar), ["%3", "%2", "%1"]);
        let without = [agents[0].clone(), agents[2].clone()];
        sidebar.apply(
            index_at(2, &without, &["%2", "%1", "%3"]),
            Origin::Sidebar("%9"),
        );
        assert_eq!(order(&sidebar), ["%3", "%1"]);
        sidebar.apply(
            index_at(3, &agents, &["%2", "%1", "%3"]),
            Origin::Sidebar("%9"),
        );
        assert_eq!(order(&sidebar), ["%3", "%2", "%1"]);
    }

    fn window(active: &str, viewed: bool) -> WindowView {
        WindowView {
            id: "@1".into(),
            active_pane: active.into(),
            viewed,
            sidebar: Some("%9".into()),
            workspace: "main".into(),
        }
    }

    #[test]
    fn bold_is_the_agent_active_in_this_window_even_while_hidden() {
        let mut sidebar = showing(vec![agent("%1", State::Idle), agent("%2", State::Idle)]);
        sidebar.follow(Some(&window("%2", false)), None, "%9");
        assert_eq!(sidebar.in_use.as_deref(), Some("%2"));
        // The keyboard in the sidebar or a plain shell: no agent is in use.
        sidebar.follow(Some(&window("%9", true)), Some("%2"), "%9");
        assert_eq!(sidebar.in_use, None);
        sidebar.follow(Some(&window("%7", true)), Some("%2"), "%9");
        assert_eq!(sidebar.in_use, None);
        // Enter lands in the selected agent at once; a preview keeps the keyboard here.
        sidebar.select(Some(0));
        sidebar.switching(true);
        assert_eq!(sidebar.in_use.as_deref(), Some("%1"));
        sidebar.switching(false);
        assert_eq!(sidebar.in_use, None);
    }

    #[test]
    fn highlight_follows_the_agent_in_use_until_a_client_steers() {
        let mut sidebar = showing(vec![
            agent("%1", State::Idle),
            agent("%2", State::Idle),
            agent("%3", State::Idle),
        ]);
        let selected = |sidebar: &Sidebar| sidebar.selected().unwrap().pane.clone();
        // Hidden with an agent active: ready before any client arrives.
        sidebar.follow(Some(&window("%2", false)), Some("%3"), "%9");
        assert_eq!(selected(&sidebar), "%2");
        // Viewed with the agent active.
        sidebar.follow(Some(&window("%3", true)), Some("%2"), "%9");
        assert_eq!(selected(&sidebar), "%3");
        // A plain shell in front: the last agent used.
        sidebar.follow(Some(&window("%7", true)), Some("%1"), "%9");
        assert_eq!(selected(&sidebar), "%1");
        // Entering the sidebar starts from the last agent used, then the selection is yours.
        sidebar.follow(Some(&window("%9", true)), Some("%2"), "%9");
        assert_eq!(selected(&sidebar), "%2");
        press(&mut sidebar, KeyCode::Char('j'));
        assert_eq!(selected(&sidebar), "%3");
        sidebar.follow(Some(&window("%9", true)), Some("%2"), "%9");
        assert_eq!(selected(&sidebar), "%3");
        // Hidden with the sidebar active: the last agent used, ready for arrival.
        sidebar.follow(Some(&window("%9", false)), Some("%1"), "%9");
        assert_eq!(selected(&sidebar), "%1");
        // An agent hidden by a filter or search leaves the selection alone.
        sidebar.follow(Some(&window("%5", true)), Some("%8"), "%9");
        assert_eq!(selected(&sidebar), "%1");
        // A new sidebar, in no index yet: the last agent used. No last agent: nothing moves.
        sidebar.follow(None, Some("%3"), "%9");
        assert_eq!(selected(&sidebar), "%3");
        sidebar.follow(None, None, "%9");
        assert_eq!(selected(&sidebar), "%3");
    }

    #[test]
    fn a_key_outranks_any_index_older_than_it() {
        let agents = vec![agent("%1", State::Idle), agent("%2", State::Idle)];
        let mut sidebar = showing(agents.clone());
        let at = |updated_at, active: &str, viewed| Index {
            windows: vec![window(active, viewed)],
            last_agent: Some("%1".into()),
            tasks: Vec::new(),
            ..index_at(updated_at, &agents, &["%1", "%2"])
        };
        sidebar.apply(at(1, "%1", true), Origin::Sidebar("%9"));
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        // The keyboard just moved here and the daemon has not seen it: `j` must stand.
        sidebar.pressed(100);
        press(&mut sidebar, KeyCode::Char('j'));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        for updated_at in [50, 100] {
            sidebar.apply(at(updated_at, "%1", true), Origin::Sidebar("%9"));
            assert_eq!(sidebar.selected().unwrap().pane, "%2");
        }
        // A preview finishes after a scan has already sampled the old window.
        sidebar.pressed(110);
        sidebar.apply(at(105, "%1", true), Origin::Sidebar("%9"));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        // The daemon now agrees the sidebar is active: still the client's selection.
        sidebar.apply(at(111, "%9", true), Origin::Sidebar("%9"));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        // The client left: the rule resumes.
        sidebar.apply(at(112, "%9", false), Origin::Sidebar("%9"));
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
    }

    #[test]
    fn only_a_changed_frame_reaches_the_terminal() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut sidebar = showing(vec![agent("%1", State::Idle), agent("%2", State::Idle)]);
        let mut offscreen = Terminal::new(TestBackend::new(38, 12)).unwrap();
        let mut render =
            |sidebar: &mut Sidebar| offscreen.draw(|f| draw(f, sidebar)).unwrap().buffer.clone();
        sidebar
            .agents
            .iter_mut()
            .for_each(|a| a.state_since = u64::MAX);
        let first = render(&mut sidebar);
        assert_eq!(first, render(&mut sidebar));
        press(&mut sidebar, KeyCode::Char('j'));
        assert_ne!(first, render(&mut sidebar));
    }

    #[test]
    fn session_groups_and_search_acceptance_keep_a_stable_order() {
        let mut remote = agent("%3", State::Blocked);
        remote.session = "other".into();
        let mut sidebar = showing(vec![
            agent("%1", State::Idle),
            agent("%2", State::Working),
            remote,
            agent("%4", State::Blocked),
        ]);
        sidebar.navigation.order = ["%3", "%2", "%1", "%4"].map(String::from).to_vec();
        sidebar.rebuild();
        assert_eq!(order(&sidebar), ["%3", "%2", "%1", "%4"]);
        sidebar.select(Some(2));
        press(&mut sidebar, KeyCode::Char('f'));
        sidebar.rebuild();
        assert_eq!(order(&sidebar), ["%3", "%2", "%1", "%4"]);
        press(&mut sidebar, KeyCode::Char('/'));
        assert_eq!(order(&sidebar), ["%3", "%2", "%1", "%4"]);
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        sidebar.all_agents[2].state = State::Idle;
        sidebar.rebuild();
        assert_eq!(order(&sidebar), ["%3", "%2", "%1", "%4"]);
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        assert!(
            footer(&sidebar, 38, 100)
                .to_string()
                .contains("go to agent")
        );
    }

    #[test]
    fn search_edit_cancel_keep_clear_and_literal_keys() {
        let mut sidebar = showing(vec![agent("%1", State::Idle), agent("%2", State::Working)]);
        press(&mut sidebar, KeyCode::Char('f'));
        for c in "PaYmEnT".chars() {
            press(&mut sidebar, KeyCode::Char(c));
        }
        assert_eq!(sidebar.agents.len(), 2);
        press(&mut sidebar, KeyCode::Char('/'));
        assert!(sidebar.navigation.search.is_none());
        assert_eq!(sidebar.navigation.query, "PaYmEnT");
        press(&mut sidebar, KeyCode::Char('f'));
        for c in "qFr".chars() {
            press(&mut sidebar, KeyCode::Char(c));
        }
        assert!(sidebar.editing.is_none());
        assert_eq!(sidebar.navigation.filter, None);
        assert!(sidebar.agents.is_empty());
        press(&mut sidebar, KeyCode::Esc);
        assert_eq!(sidebar.navigation.query, "PaYmEnT");
        press(&mut sidebar, KeyCode::Esc);
        assert!(sidebar.navigation.query.is_empty());
        let a = sidebar.all_agents.first_mut().unwrap();
        a.detail = Some("Please approve".into());
        for query in ["approve", "PAYMENT", "work", "AGENT-%1"] {
            sidebar.navigation.query = query.into();
            sidebar.rebuild();
            assert_eq!(sidebar.selected().unwrap().pane, "%1");
        }
    }

    #[test]
    fn enter_opens_from_a_search_and_ends_it_but_keeps_a_frozen_one() {
        let mut sidebar = showing(vec![agent("%1", State::Idle), agent("%2", State::Idle)]);
        press(&mut sidebar, KeyCode::Char('f'));
        for c in "%2".chars() {
            press(&mut sidebar, KeyCode::Char(c));
        }
        assert_eq!(sidebar.open_selected().unwrap().pane, "%2");
        assert!(sidebar.navigation.search.is_none() && sidebar.navigation.query.is_empty());
        assert_eq!(order(&sidebar).len(), 2);
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        // A key that edits nothing leaves the selection alone.
        press(&mut sidebar, KeyCode::Char('f'));
        press(&mut sidebar, KeyCode::Backspace);
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        press(&mut sidebar, KeyCode::Esc);
        // No match: nothing to open, and the search stays open to edit.
        press(&mut sidebar, KeyCode::Char('f'));
        press(&mut sidebar, KeyCode::Char('☃'));
        assert!(sidebar.open_selected().is_none());
        press(&mut sidebar, KeyCode::Enter);
        assert_eq!(sidebar.navigation.query, "☃");
        assert!(sidebar.navigation.search.is_some());
        sidebar.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        press(&mut sidebar, KeyCode::Char('1'));
        press(&mut sidebar, KeyCode::Char('/'));
        assert_eq!(sidebar.open_selected().unwrap().pane, "%1");
        assert_eq!(sidebar.navigation.query, "1");
    }

    /// Rows %1 to %4, with %2 and %4 findable by name and %3 by its task.
    fn searchable() -> Sidebar {
        let mut agents = vec![
            agent("%1", State::Idle),
            agent("%2", State::Idle),
            agent("%3", State::Idle),
            agent("%4", State::Idle),
        ];
        agents[1].name = "Cedar-One".into();
        agents[2].title = "review the CEDAR tree".into();
        agents[3].name = "cedar-two".into();
        let mut sidebar = showing(agents);
        sidebar.select(Some(0));
        sidebar
    }

    fn type_jump(sidebar: &mut Sidebar, text: &str) {
        press(sidebar, KeyCode::Char('/'));
        for c in text.chars() {
            press(sidebar, KeyCode::Char(c));
        }
    }

    #[test]
    fn search_moves_the_selection_ignoring_case_and_hides_nothing() {
        let mut sidebar = searchable();
        type_jump(&mut sidebar, "cEd");
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        assert_eq!(sidebar.agents.len(), 4);
        // Project names select their first visible agent.
        assert!(sidebar.agents.iter().all(|a| a.session == "work"));
        press(&mut sidebar, KeyCode::Esc);
        type_jump(&mut sidebar, "work");
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        assert!(sidebar.notice.is_none());
        press(&mut sidebar, KeyCode::Enter);
        assert_eq!(sidebar.navigation.pattern, "work");
        press(&mut sidebar, KeyCode::Char('n'));
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
    }

    #[test]
    fn n_and_capital_n_go_through_the_matches_and_wrap_once_the_search_is_kept() {
        let mut sidebar = searchable();
        type_jump(&mut sidebar, "cedar");
        press(&mut sidebar, KeyCode::Enter);
        assert!(sidebar.navigation.jump.is_none());
        let origin = Origin::Sidebar("%9");
        // `n` only ever goes through matches; it never reaches an action.
        assert!(!sidebar.action_key(KeyEvent::from(KeyCode::Char('n')), origin));
        for pane in ["%3", "%4", "%2"] {
            press(&mut sidebar, KeyCode::Char('n'));
            assert_eq!(sidebar.selected().unwrap().pane, pane);
        }
        press(&mut sidebar, KeyCode::Char('N'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::Esc);
        assert!(sidebar.navigation.pattern.is_empty());
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        // With no search left, `n` does nothing and the selection stays.
        press(&mut sidebar, KeyCode::Char('n'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        assert!(sidebar.new_agent.is_none());
    }

    #[test]
    fn cancelling_a_search_restores_the_row_and_the_search_before_it() {
        let mut sidebar = searchable();
        type_jump(&mut sidebar, "two");
        press(&mut sidebar, KeyCode::Enter);
        sidebar.select(Some(0));
        type_jump(&mut sidebar, "cedar");
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        press(&mut sidebar, KeyCode::Esc);
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        assert_eq!(sidebar.navigation.pattern, "two");
    }

    #[test]
    fn search_edits_restart_from_the_first_row_and_commands_are_text() {
        let mut sidebar = searchable();
        type_jump(&mut sidebar, "cedar-t");
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::Backspace);
        press(&mut sidebar, KeyCode::Backspace);
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        let origin = Origin::Sidebar("%9");
        for key in ['x', 'o', 'c', '?'] {
            assert!(!sidebar.action_key(KeyEvent::from(KeyCode::Char(key)), origin));
        }
    }

    #[test]
    fn a_search_with_no_match_ends_on_enter_and_opening_a_match_ends_it() {
        let mut sidebar = searchable();
        type_jump(&mut sidebar, "zzz");
        press(&mut sidebar, KeyCode::Enter);
        assert!(sidebar.navigation.pattern.is_empty());
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        type_jump(&mut sidebar, "cedar");
        press(&mut sidebar, KeyCode::Enter);
        assert_eq!(sidebar.open_selected().unwrap().pane, "%2");
        assert!(sidebar.navigation.pattern.is_empty());
    }

    #[test]
    fn search_only_visits_rows_the_filter_keeps() {
        let mut sidebar = searchable();
        sidebar.all_agents[3].state = State::Blocked;
        sidebar.navigation.filter = Some(State::Blocked);
        sidebar.rebuild();
        type_jump(&mut sidebar, "cedar");
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        press(&mut sidebar, KeyCode::Enter);
        press(&mut sidebar, KeyCode::Char('n'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
    }

    #[test]
    fn every_search_match_lights_up_as_it_is_typed_and_stops_when_cleared() {
        let lit = |sidebar: &mut Sidebar| -> String {
            let mut terminal = Terminal::new(TestBackend::new(38, 28)).unwrap();
            terminal.draw(|frame| draw(frame, sidebar)).unwrap();
            let buffer = terminal.backend().buffer();
            (0..28)
                .flat_map(|y| (0..38).map(move |x| (x, y)))
                .filter(|(x, y)| buffer[(*x, *y)].bg == crate::ui::SEARCH_MATCH.bg.unwrap())
                .map(|(x, y)| buffer[(x, y)].symbol())
                .collect()
        };
        let mut sidebar = searchable();
        assert_eq!(lit(&mut sidebar), "");
        type_jump(&mut sidebar, "CEDA");
        // Two names and one task, on rows above and below the selection.
        assert_eq!(lit(&mut sidebar), "CedaCEDAceda");
        press(&mut sidebar, KeyCode::Enter);
        press(&mut sidebar, KeyCode::Char('n'));
        assert_eq!(lit(&mut sidebar), "CedaCEDAceda");
        press(&mut sidebar, KeyCode::Esc);
        assert_eq!(lit(&mut sidebar), "");
    }

    #[test]
    fn ctrl_c_cancels_a_search_as_esc_does() {
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut sidebar = searchable();
        type_jump(&mut sidebar, "two");
        press(&mut sidebar, KeyCode::Enter);
        sidebar.select(Some(0));
        type_jump(&mut sidebar, "cedar");
        sidebar.key(ctrl_c);
        assert!(sidebar.navigation.jump.is_none());
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        assert_eq!(sidebar.navigation.pattern, "two");
        press(&mut sidebar, KeyCode::Char('n'));
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        // Kept: Ctrl-C clears it, where the selection is. Nothing else listens to it.
        sidebar.key(ctrl_c);
        assert!(sidebar.navigation.pattern.is_empty());
        assert_eq!(sidebar.selected().unwrap().pane, "%4");
        // With nothing left to clear, Escape and Ctrl-C leave the sidebar open: q closes it.
        assert!(!sidebar.key(ctrl_c));
        assert!(!sidebar.key(KeyEvent::from(KeyCode::Esc)));
        assert!(!sidebar.auto_name.open);
    }

    #[test]
    fn esc_and_ctrl_c_clear_the_search_then_every_filter() {
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        for cancel in [KeyEvent::from(KeyCode::Esc), ctrl_c] {
            let mut sidebar = searchable();
            sidebar.all_agents[3].state = State::Blocked;
            press(&mut sidebar, KeyCode::Char('d'));
            assert_eq!(sidebar.navigation.filter, Some(State::Blocked));
            sidebar.navigation.query = "cedar".into();
            sidebar.navigation.pattern = "two".into();
            sidebar.rebuild();
            assert_eq!(order(&sidebar), ["%4"]);
            sidebar.key(cancel);
            assert!(sidebar.navigation.pattern.is_empty());
            assert_eq!(order(&sidebar), ["%4"]);
            sidebar.key(cancel);
            assert!(sidebar.unfiltered());
            assert_eq!(order(&sidebar).len(), 4);
            assert_eq!(sidebar.selected().unwrap().pane, "%4");
            // Typing a filter: cancelling restores what it was before.
            sidebar.navigation.query = "two".into();
            press(&mut sidebar, KeyCode::Char('f'));
            press(&mut sidebar, KeyCode::Char('x'));
            sidebar.key(cancel);
            assert!(sidebar.navigation.search.is_none());
            assert_eq!(sidebar.navigation.query, "two");
        }
    }

    #[test]
    fn only_shift_right_leaves_the_sidebar() {
        assert!(leaves_sidebar(KeyEvent::new(
            KeyCode::Right,
            KeyModifiers::SHIFT
        )));
        assert!(!leaves_sidebar(KeyEvent::from(KeyCode::Right)));
        assert!(!leaves_sidebar(KeyEvent::new(
            KeyCode::Left,
            KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn top_line_shows_the_filter_and_search_within_the_width() {
        let text = |navigation: &Navigation| -> String {
            query_fields(navigation, 30)
                .iter()
                .map(|span| span.content.to_string())
                .collect()
        };
        let mut navigation = Navigation::default();
        assert_eq!(text(&navigation), "  f filter  / search");
        navigation.pattern = "cedar".into();
        assert_eq!(text(&navigation), "  f  / cedar");
        navigation.query = "x".repeat(50);
        navigation.pattern = "y".repeat(50);
        assert!(text(&navigation).chars().count() <= 30);
    }

    #[test]
    fn rename_cannot_retarget_after_agent_leaves_filtered_list() {
        let mut sidebar = showing(vec![
            agent("%1", State::Blocked),
            agent("%2", State::Working),
        ]);
        press(&mut sidebar, KeyCode::Char('r'));
        sidebar.all_agents.remove(0);
        sidebar.rebuild();
        assert!(sidebar.editing.is_none());
        assert!(
            sidebar
                .notice
                .as_ref()
                .unwrap()
                .contains("rename cancelled")
        );
    }

    #[test]
    fn session_headings_use_the_pickers_colours_whatever_the_search() {
        let mut other = agent("%2", State::Idle);
        other.session = "zeta".into();
        other.name = "elsewhere".into();
        let mut sidebar = showing(vec![agent("%1", State::Idle), other]);
        let heading_colour = |sidebar: &mut Sidebar| {
            let mut terminal = Terminal::new(TestBackend::new(38, 15)).unwrap();
            terminal.draw(|frame| draw(frame, sidebar)).unwrap();
            let buffer = terminal.backend().buffer().clone();
            let row = (0..15)
                .find(|&y| (0..38).any(|x| buffer[(x, y)].symbol() == "z"))
                .unwrap();
            let x = (0..38).find(|&x| buffer[(x, row)].symbol() == "z").unwrap();
            buffer[(x, row)].fg
        };
        let zeta = group_colour(&sidebar.all_agents, "zeta");
        assert_ne!(zeta, group_colour(&sidebar.all_agents, "work"));
        assert_eq!(heading_colour(&mut sidebar), zeta);
        sidebar.navigation.query = "elsewhere".into();
        sidebar.rebuild();
        assert_eq!(order(&sidebar), ["%2"]);
        assert_eq!(heading_colour(&mut sidebar), zeta);
    }

    #[test]
    fn orchestrators_lead_projects_without_losing_selection_and_filters_compose() {
        let mut lead = agent("%2", State::Blocked);
        lead.orchestrator = true;
        let mut remote = agent("%3", State::Working);
        remote.session = "zeta".into();
        remote.orchestrator = true;
        let mut sidebar = showing(vec![agent("%1", State::Blocked), lead, remote]);
        assert_eq!(order(&sidebar), ["%2", "%1", "%3"]);
        sidebar.select(Some(1));
        sidebar.rebuild();
        assert_eq!(sidebar.selected().unwrap().pane, "%1");
        let shown = rendered(&mut sidebar);
        assert!(shown.contains("agent-%2 ♛"), "{shown}");
        assert!(shown.contains("blocked"), "{shown}");
        press(&mut sidebar, KeyCode::Char('m'));
        assert_eq!(order(&sidebar), ["%2", "%3"]);
        assert!(!sidebar.unfiltered());
        press(&mut sidebar, KeyCode::Char('d'));
        assert_eq!(order(&sidebar), ["%2"]);
        sidebar.navigation.query = "zeta".into();
        sidebar.rebuild();
        assert!(sidebar.agents.is_empty());
        // Clearing filters is one level, and Ctrl+C has exactly the same behavior.
        for cancel in [
            KeyEvent::from(KeyCode::Esc),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            sidebar.key(cancel);
            assert!(sidebar.unfiltered());
            assert_eq!(order(&sidebar), ["%2", "%1", "%3"]);
            press(&mut sidebar, KeyCode::Char('m'));
        }
    }

    #[test]
    fn agents_sit_together_under_their_session_with_a_gap_only_between_sessions() {
        let mut second = agent("%2", State::Working);
        second.title = "A long description that runs past the right edge".into();
        let mut other = agent("%3", State::Idle);
        other.session = "zeta".into();
        other.location = "zeta:4.2".into();
        let mut sidebar = showing(vec![agent("%1", State::Idle), second, other]);
        let screen = rendered(&mut sidebar);
        let rows: Vec<&str> = screen.lines().collect();
        let top = rows.iter().position(|r| r.contains("work ─")).unwrap();
        assert!(rows[top + 1].contains("agent-%1"), "{screen}");
        assert!(rows[top + 2].contains("Review payment flow"), "{screen}");
        assert!(rows[top + 3].contains("agent-%2"), "{screen}");
        // With no window and pane numbers, the description runs to the edge.
        assert!(
            rows[top + 4].contains("A long description that runs pa… │"),
            "{screen}"
        );
        assert_eq!(rows[top + 5].trim_matches(['│', ' ']), "", "{screen}");
        assert!(rows[top + 6].contains("zeta ─"), "{screen}");
        assert!(rows[top + 7].contains("agent-%3"), "{screen}");
        assert!(
            !screen.contains("1.1") && !screen.contains("4.2"),
            "{screen}"
        );
    }

    #[test]
    fn descriptions_are_dimmer_than_names_and_an_agent_without_one_takes_one_line() {
        let mut bare = agent("%1", State::Working);
        bare.title = String::new();
        let mut blocked = agent("%3", State::Blocked);
        blocked.detail = Some("needs approval".into());
        let mut sidebar = showing(vec![bare, agent("%2", State::Working), blocked]);
        let mut terminal = Terminal::new(TestBackend::new(38, 20)).unwrap();
        terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let row = |y: u16| (0..38).map(|x| buffer[(x, y)].symbol()).collect::<String>();
        let top = (0..20).find(|&y| row(y).contains("agent-%1")).unwrap();
        assert!(row(top + 1).contains("agent-%2"), "{}", row(top + 1));
        assert!(row(top + 2).contains("Review payment flow"));
        assert_eq!(buffer[(4, top + 1)].fg, TEXT);
        assert_eq!(buffer[(4, top + 2)].fg, OVERLAY1);
        assert!(row(top + 4).contains("needs approval"));
        assert_eq!(buffer[(4, top + 4)].fg, colour(State::Blocked));
    }

    #[test]
    fn switch_context_reads_clients_session_and_sidebar_from_one_output() {
        let context = parse_switch_context(
            "/dev/ttys1\x1f42\x1f$1\x1f@1\x1f%1\nsession\x1f$2\npane\x1f%7\x1f\npane\x1f%8\x1f1\n\
             left\x1f%1\x1f0\nleft\x1f%2\x1f1\n",
        )
        .unwrap();
        assert_eq!(context.previous.as_deref(), Some("%2"));
        assert_eq!(context.clients[0].name, "/dev/ttys1");
        assert_eq!(context.session, "$2");
        assert_eq!(context.sidebar.as_deref(), Some("%8"));
        let context = parse_switch_context("session\x1f$2\npane\x1f%7\x1f\n").unwrap();
        assert!(context.clients.is_empty() && context.sidebar.is_none());
        assert!(context.previous.is_none());
        assert!(parse_switch_context("pane\x1f%7\x1f\n").is_err());
        assert!(parse_switch_context("session\x1f$2\nnot-a-client\n").is_err());
    }

    #[test]
    fn a_window_takes_its_pane_back_only_after_the_client_has_left_it() {
        let switch = ["switch-client", "-c", "c", "-t", "=s:@2.%9"].map(String::from);
        assert_eq!(
            carry_command("%9", "%8", &switch, Some("%1")).join(" "),
            "swap-pane -s %9 -t %8 ; switch-client -c c -t =s:@2.%9 ; select-pane -t %1"
        );
        // Nothing to go back to: the sidebar swapped in stays active there.
        assert_eq!(
            carry_command("%9", "%8", &switch, None).join(" "),
            "swap-pane -s %9 -t %8 ; switch-client -c c -t =s:@2.%9"
        );
    }

    #[test]
    fn client_ambiguity_and_shared_targets_are_rejected() {
        let clients = vec![
            Client {
                name: "one".into(),
                pid: "1".into(),
                session: "$1".into(),
                window: "@1".into(),
                pane: "%1".into(),
            },
            Client {
                name: "two".into(),
                pid: "2".into(),
                session: "$2".into(),
                window: "@2".into(),
                pane: "%2".into(),
            },
        ];
        assert!(input_client(&clients, Origin::Sidebar("%9")).is_err());
        assert_eq!(
            input_client(&clients, Origin::Sidebar("%1")).unwrap().name,
            "one"
        );
        assert!(guard_destination(&clients, &clients[0], "$2", "@9").is_err());
        assert!(guard_destination(&clients, &clients[0], "$9", "@2").is_err());
        assert!(guard_destination(&clients, &clients[0], "$3", "@3").is_ok());
        let mut shared = clients;
        shared[1].pane = "%1".into();
        assert!(input_client(&shared, Origin::Sidebar("%1")).is_err());
    }

    #[test]
    fn narrow_and_empty_draws_keep_navigation_and_footer_safe() {
        use ratatui::{Terminal, backend::TestBackend};
        for (width, height) in [(38, 28), (20, 9), (8, 4), (1, 1), (0, 0)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut sidebar = Sidebar::default();
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
            sidebar.navigation.query = "very long query with Unicode 界".into();
            sidebar.navigation.search = Some(SearchEdit {
                query: String::new(),
                pane: None,
            });
            sidebar.all_agents.push(agent("%1", State::Done));
            sidebar.navigation.order = vec!["%1".into()];
            sidebar.rebuild();
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
            sidebar.quota.pinned = true;
            terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
        }
    }

    fn confirmation(state: State) -> KillConfirmation {
        KillConfirmation {
            agent: agent("%1", state),
            codex_pid: None,
            client: "client".into(),
            client_pid: "123".into(),
            client_session: "$1".into(),
            client_window: "@1".into(),
            ends_sessions: Vec::new(),
        }
    }

    #[test]
    fn kill_enter_and_lowercase_y_only_and_every_other_key_cancels_without_replay() {
        for code in [KeyCode::Enter, KeyCode::Char('y')] {
            assert!(kill_accepts(KeyEvent::new(code, KeyModifiers::NONE)));
        }
        for key in [
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT),
        ] {
            assert!(!kill_accepts(key));
        }
        for code in [
            KeyCode::Esc,
            KeyCode::Char('n'),
            KeyCode::Char('Y'),
            KeyCode::Char('q'),
            KeyCode::Char('j'),
            KeyCode::Down,
            KeyCode::Char('r'),
            KeyCode::Char('d'),
            KeyCode::Char('v'),
            KeyCode::Char('x'),
            KeyCode::Char('f'),
        ] {
            let key = KeyEvent::new(code, KeyModifiers::NONE);
            assert!(!kill_accepts(key));
            let mut sidebar = showing(vec![agent("%1", State::Working), agent("%2", State::Idle)]);
            sidebar.killing = Some(confirmation(State::Working));
            sidebar.notice = Some("old error".into());
            assert!(sidebar.kill_key(key, Origin::Sidebar("%sidebar")));
            assert!(sidebar.killing.is_none());
            assert_eq!(sidebar.selected().unwrap().pane, "%1");
            assert!(sidebar.navigation.filter.is_none());
            assert!(sidebar.navigation.search.is_none());
            assert!(sidebar.editing.is_none());
            assert!(sidebar.closed.is_empty());
        }
    }

    #[test]
    fn a_sidebar_leaves_for_the_next_row_before_a_kill_and_the_picker_stays() {
        let sidebar = showing(vec![agent("%1", State::Idle), agent("%2", State::Idle)]);
        let first = &sidebar.agents[0];
        let last = &sidebar.agents[1];
        assert_eq!(sidebar.next_row(&first.pane).unwrap().pane, last.pane);
        assert_eq!(sidebar.next_row(&last.pane).unwrap().pane, first.pane);
        assert!(sidebar.leaves(first, Origin::Sidebar("%9")));
        assert!(!sidebar.leaves(first, Origin::Popup("client")));
        // The only row: nowhere to go, so an attached final session stays refused.
        let alone = showing(vec![agent("%1", State::Idle)]);
        assert!(!alone.leaves(&alone.agents[0], Origin::Sidebar("%9")));
    }

    #[test]
    fn kill_guard_pins_native_identity_state_turn_name_and_location() {
        let original = agent("%1", State::Working);
        assert!(same_action_target(&original, &original));
        for change in 0..10 {
            let mut current = original.clone();
            match change {
                0 => current.pane = "%2".into(),
                1 => current.name = "new-name".into(),
                2 => current.state = State::Blocked,
                3 => current.state_since = 1,
                4 => current.session_id = Some("new-native-session".into()),
                5 => current.completion_epoch = Some("new-native-process".into()),
                6 => current.completions = 1,
                7 => current.title = "new task".into(),
                8 => current.window = "@2".into(),
                _ => current.session = "other".into(),
            }
            assert!(!same_action_target(&original, &current), "change {change}");
        }
    }

    #[test]
    fn kill_last_window_refuses_attached_session_and_names_remote_linked_sessions() {
        let windows = "$1\x1fscratch\x1f@1\n$1\x1fscratch\x1f@2\n$2\x1fremote\x1f@3\n";
        assert!(
            session_endings("@2", Some("$1"), windows)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            session_endings("@3", Some("$1"), windows).unwrap(),
            ["remote"]
        );
        assert!(
            session_endings("@3", Some("$2"), windows)
                .unwrap_err()
                .to_string()
                .contains("attached session")
        );
        // A client that leaves first can end the session it was in.
        assert_eq!(session_endings("@3", None, windows).unwrap(), ["remote"]);
        let linked = format!("{windows}$3\x1flinked\x1f@3\n");
        assert_eq!(
            session_endings("@3", Some("$1"), &linked).unwrap(),
            ["linked", "remote"]
        );
        assert!(session_endings("@3", Some("$3"), &linked).is_err());
        assert!(window_will_end("%1", "%1\x1f\n").unwrap());
        assert!(window_will_end("%1", "%1\x1f\n%sidebar\x1f1\n").unwrap());
        assert!(!window_will_end("%1", "%1\x1f\n%shell\x1f\n%sidebar\x1f1\n").unwrap());
        assert!(!window_will_end("%1", "%1\x1f\n%side1\x1f1\n%side2\x1f1\n").unwrap());
        assert!(window_will_end("%gone", "%1\x1f\n").is_err());
        assert!(window_will_end("%1", "malformed").is_err());
    }

    #[test]
    fn kill_overlay_keeps_rows_scroll_and_footer_in_place() {
        use ratatui::{Terminal, backend::TestBackend};
        for (width, height) in [(38, 28), (20, 12), (8, 4), (1, 1), (0, 0)] {
            for selected in [0, 9] {
                let mut sidebar = showing(
                    (0..10)
                        .map(|i| agent(&format!("%{i}"), State::Idle))
                        .collect(),
                );
                sidebar.select(Some(selected));
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal.draw(|f| draw(f, &mut sidebar)).unwrap();
                let before = terminal.backend().buffer().clone();
                let rows = sidebar.clickable.clone();
                let offset = sidebar.list.offset();
                let mut kill = confirmation(State::Idle);
                kill.agent = sidebar.agents[selected].clone();
                sidebar.killing = Some(kill);
                terminal.draw(|f| draw(f, &mut sidebar)).unwrap();
                assert_eq!(sidebar.clickable, rows);
                assert_eq!(sidebar.list.offset(), offset);
                if width >= 20 {
                    let anchor = rows.iter().find(|(_, row)| *row == selected).unwrap().0;
                    let expected_top = anchor.min(height - FOOTER_HEIGHT - 1 - 1);
                    let buffer = terminal.backend().buffer();
                    let line: String = (0..width)
                        .map(|x| buffer[(x, expected_top)].symbol())
                        .collect();
                    assert!(line.contains("kill "), "{line}");
                    let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
                    assert_eq!(text.matches("[y/n]").count(), 1);
                    assert!(!text.contains("confirm"));
                    assert!(!text.contains("⏎/y"));
                    for y in 0..height.saturating_sub(FOOTER_HEIGHT) {
                        if !(expected_top..expected_top + 1).contains(&y) {
                            for x in 0..width {
                                assert_eq!(before[(x, y)], buffer[(x, y)]);
                            }
                        }
                    }
                }
                for y in height.saturating_sub(FOOTER_HEIGHT)..height {
                    for x in 0..width {
                        assert_eq!(before[(x, y)], terminal.backend().buffer()[(x, y)]);
                    }
                }
                sidebar.killing = None;
                terminal.draw(|f| draw(f, &mut sidebar)).unwrap();
                assert_eq!(&before, terminal.backend().buffer());
            }
        }
    }

    #[test]
    fn kill_prompt_is_compact_and_keeps_session_warning() {
        let mut sidebar = showing(vec![agent("%1", State::Idle)]);
        assert!(sidebar.kill_key(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            Origin::Sidebar("%1")
        ));
        assert!(sidebar.killing.is_none()); // No tmux/index call for the own-pane exclusion.
        let mut kill = confirmation(State::Working);
        kill.agent.name = "kill-name-is-long".into();
        sidebar.killing = Some(kill);
        for width in [20, 38] {
            let lines = kill_confirmation(&sidebar, width).unwrap();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].to_string(), " kill [y/n] ");
        }
        sidebar.killing.as_mut().unwrap().ends_sessions = vec!["remote".into()];
        let lines = kill_confirmation(&sidebar, 38).unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].to_string().contains("ends session remote"));
        // The confirmation overlays the list while the footer stays visible.
        use ratatui::{Terminal, backend::TestBackend};
        sidebar.notice = Some("rename error".into());
        let mut terminal = Terminal::new(TestBackend::new(38, 12)).unwrap();
        terminal.draw(|frame| draw(frame, &mut sidebar)).unwrap();
        let rows: Vec<String> = (0..12)
            .map(|y| {
                (0..38)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect();
        assert!(rows.iter().any(|row| row.contains("kill [y/n]")));
        assert!(!rows.iter().any(|row| row.contains("kill-name-is-long")));
        assert!(rows.iter().any(|row| row.contains("ends session remote")));
        assert!(rows[11].contains("rename error"));
        assert!(rows[8].contains("x kill"));
    }

    pub(super) fn rendered(sidebar: &mut Sidebar) -> String {
        use ratatui::{Terminal, backend::TestBackend};
        let mut terminal = Terminal::new(TestBackend::new(38, 20)).unwrap();
        terminal.draw(|frame| draw(frame, sidebar)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..20)
            .map(|y| (0..38).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_click_selects_the_agent_on_its_name_or_description_and_nothing_else() {
        let mut remote = agent("%3", State::Working);
        remote.session = "zeta".into();
        let mut sidebar = showing(vec![
            agent("%1", State::Idle),
            agent("%2", State::Idle),
            remote,
        ]);
        sidebar.select(Some(0));
        let shown = rendered(&mut sidebar);
        let row = |text: &str| shown.lines().position(|line| line.contains(text)).unwrap() as u16;
        assert!(!sidebar.click(row(" zeta ")), "{shown}");
        assert!(
            !sidebar.click(row(" zeta ") - 1),
            "the gap above a session is no agent's"
        );
        assert!(sidebar.click(row("agent-%3")));
        assert_eq!(sidebar.selected().unwrap().pane, "%3");
        assert!(
            !sidebar.click(row("agent-%3") + 1),
            "its description is the same agent"
        );
        assert!(sidebar.click(row("agent-%2") + 1));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
        // Typing or confirming owns the screen; a click there moves nothing.
        sidebar.start_search();
        assert!(!sidebar.click(row("agent-%1")));
        sidebar.navigation.search = None;
        sidebar.help.open = true;
        rendered(&mut sidebar);
        assert!(!sidebar.click(row("agent-%1")));
        assert_eq!(sidebar.selected().unwrap().pane, "%2");
    }

    #[test]
    fn p_draws_the_selected_agents_family_below_the_list() {
        let mut sidebar = showing(crate::ui::family::tests::family_agents());
        sidebar.select(sidebar.agents.iter().position(|a| a.pane == "%2"));
        assert!(!rendered(&mut sidebar).contains("╭ graph "));
        press(&mut sidebar, KeyCode::Char('p'));
        let screen = rendered(&mut sidebar);
        let rows: Vec<&str> = screen.lines().collect();
        let top = rows
            .iter()
            .position(|r| r.contains("╭ graph "))
            .expect(&screen);
        assert!(
            rows[top + 2].contains("│ ● site-lead │─┬╌│ ● hero-copy"),
            "{screen}"
        );
        // The list keeps the rest, and j moves the family with the selection.
        assert!(
            rows[..top].iter().any(|r| r.contains("hero-copy")),
            "{screen}"
        );
        press(&mut sidebar, KeyCode::Char('p'));
        assert!(!rendered(&mut sidebar).contains("╭ graph "));
    }

    #[test]
    fn sidebars_open_with_the_family_panel_and_a_lone_agent_shows_none() {
        let mut agents = crate::ui::family::tests::family_agents();
        agents[5].parent_ended = false;
        let mut sidebar = showing(agents);
        sidebar.show(&crate::autoname_config::Sidebar::default());
        sidebar.select(sidebar.agents.iter().position(|a| a.pane == "%2"));
        assert!(rendered(&mut sidebar).contains("╭ graph "));
        sidebar.select(sidebar.agents.iter().position(|a| a.pane == "%6"));
        let screen = rendered(&mut sidebar);
        assert!(
            !screen.contains("╭ graph ") && !screen.contains("no parent"),
            "{screen}"
        );
    }

    #[test]
    fn a_list_that_fits_again_scrolls_back_to_the_top() {
        use ratatui::{Terminal, backend::TestBackend};
        fn screen(sidebar: &mut Sidebar, height: u16) -> String {
            let mut terminal = Terminal::new(TestBackend::new(38, height)).unwrap();
            terminal.draw(|frame| draw(frame, sidebar)).unwrap();
            terminal.backend().to_string()
        }
        let mut sidebar = showing(
            (0..10)
                .map(|i| agent(&format!("%{i}"), State::Idle))
                .collect(),
        );
        sidebar.select(Some(9));
        assert!(!screen(&mut sidebar, 20).contains("agent-%0"));

        let tall = screen(&mut sidebar, 40);
        for i in 0..10 {
            assert!(tall.contains(&format!("agent-%{i}")), "{tall}");
        }
    }

    #[test]
    fn enter_asks_for_a_restart_only_while_the_daemon_is_down() {
        let enter = KeyEvent::from(KeyCode::Enter);
        let origin = Origin::Sidebar("%9");
        let mut healthy = Sidebar::default();
        assert!(!healthy.action_key(enter, origin));
        assert!(!healthy.restarting);

        let mut down = Sidebar {
            error: Some("not running".into()),
            ..Sidebar::default()
        };
        assert!(rendered(&mut down).contains("enter restarts"));
        assert!(down.action_key(enter, origin));
        assert!(down.restarting);
        let screen = rendered(&mut down);
        assert!(screen.contains("restarting daemon"));
        assert!(!screen.contains("not running"));

        let mut renaming = Sidebar {
            error: Some("not running".into()),
            editing: Some(Rename {
                pane: "%1".into(),
                name: "claude".into(),
            }),
            ..Sidebar::default()
        };
        assert!(!renaming.action_key(enter, origin));
        assert!(!renaming.restarting);
    }

    #[test]
    fn a_failed_restart_shows_why_and_can_be_retried() {
        let mut sidebar = Sidebar {
            error: Some("not running".into()),
            restart_failure: Some("disk full".into()),
            ..Sidebar::default()
        };
        let screen = rendered(&mut sidebar);
        assert!(screen.contains("restart failed"));
        assert!(screen.contains("enter tries again"));
        assert!(screen.contains("disk full"));
        assert!(sidebar.action_key(KeyEvent::from(KeyCode::Enter), Origin::Sidebar("%9")));
        assert!(sidebar.restarting);
    }

    #[test]
    fn ctrl_w_deletes_one_word() {
        let mut name = "claude-154".to_string();
        delete_word(&mut name);
        assert_eq!(name, "claude-");
        delete_word(&mut name);
        assert_eq!(name, "");
        delete_word(&mut name);
        assert_eq!(name, "");
    }
}
