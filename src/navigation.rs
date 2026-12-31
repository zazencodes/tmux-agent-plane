//! Direct, client-scoped agent navigation, in the sidebar's published order, within the workspace
//! the client is in.

use crate::index::{self, Agent, Index};
use crate::tmux;
use anyhow::{Context, Result, bail};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Direction {
    Next,
    Previous,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Client {
    pub name: String,
    pub pid: String,
    pub session: String,
    pub window: String,
    pub pane: String,
}

pub(crate) const CLIENT_FORMAT: &str =
    "#{client_name}\x1f#{client_pid}\x1f#{session_id}\x1f#{window_id}\x1f#{pane_id}";

pub(crate) fn parse_client(line: &str) -> Result<Client> {
    let fields: Vec<_> = line.split('\x1f').collect();
    if fields.len() != 5 {
        bail!("unexpected client context: {line:?}");
    }
    Ok(Client {
        name: fields[0].into(),
        pid: fields[1].into(),
        session: fields[2].into(),
        window: fields[3].into(),
        pane: fields[4].into(),
    })
}

/// Sessions share their current window, and linked windows share their active pane.
/// Explicit -c alone does not isolate those changes. Refuse to disturb another client.
pub(crate) fn guard_destination(
    clients: &[Client],
    client: &Client,
    session: &str,
    window: &str,
) -> Result<()> {
    if clients.iter().any(|other| {
        other.name != client.name && (other.session == session || other.window == window)
    }) {
        bail!("target shared with another client; use a separate session");
    }
    Ok(())
}

struct Pane {
    id: String,
    window: String,
    session: String,
    session_name: String,
    sidebar: bool,
}

struct ContextSnapshot {
    clients: Vec<Client>,
    panes: Vec<Pane>,
}

impl ContextSnapshot {
    fn parse(output: &str) -> Result<Self> {
        let mut clients = Vec::new();
        let mut panes = Vec::new();
        for line in output.lines() {
            if let Some(row) = line.strip_prefix("pane\x1f") {
                let fields: Vec<_> = row.split('\x1f').collect();
                if fields.len() != 5 {
                    bail!("unexpected pane context: {line:?}");
                }
                panes.push(Pane {
                    id: fields[0].into(),
                    window: fields[1].into(),
                    session: fields[2].into(),
                    session_name: fields[3].into(),
                    sidebar: fields[4] == "1",
                });
            } else if let Some(row) = line.strip_prefix("client\x1f") {
                clients.push(parse_client(row)?);
            } else {
                bail!("unexpected navigation context: {line:?}");
            }
        }
        Ok(Self { clients, panes })
    }

    fn client(&self, name: &str) -> Result<&Client> {
        self.clients
            .iter()
            .find(|client| client.name == name)
            .with_context(|| format!("tmux client {name:?} is no longer attached"))
    }

    fn pane(&self, agent: &Agent) -> Result<&Pane> {
        self.panes
            .iter()
            .find(|pane| {
                pane.id == agent.pane
                    && pane.window == agent.window
                    && pane.session_name == agent.session
            })
            .with_context(|| {
                format!(
                    "{} moved or exited; wait for the agent index to update",
                    agent.name
                )
            })
    }
}

fn destination<'a>(
    index: &'a Index,
    workspace: &str,
    current: &str,
    direction: Direction,
) -> Result<&'a Agent> {
    let mut agents: Vec<_> = index
        .order
        .iter()
        .filter_map(|pane| index.agents.iter().find(|agent| &agent.pane == pane))
        .filter(|agent| agent.workspace == workspace)
        .collect();
    // The sidebar keeps session headings alphabetical while latching order within them.
    agents.sort_by(|a, b| crate::orchestrators::project_order(a, b));
    if agents.is_empty() {
        bail!("no agents in workspace {workspace}");
    }
    let position = agents.iter().position(|agent| agent.pane == current);
    let selected = match (position, direction) {
        (Some(position), Direction::Next) => (position + 1) % agents.len(),
        (Some(position), Direction::Previous) => (position + agents.len() - 1) % agents.len(),
        (None, Direction::Next) => 0,
        (None, Direction::Previous) => agents.len() - 1,
    };
    Ok(agents[selected])
}

/// Only explicit client identity supplied by a tmux binding is accepted. The live pane,
/// rather than the sampled last_agent field, makes rapid repeated keys advance correctly.
pub fn cycle(direction: Direction, name: &str) -> Result<()> {
    let index = index::read()?;
    let context = ContextSnapshot::parse(&tmux::run(&[
        "list-clients",
        "-F",
        &format!("client\x1f{CLIENT_FORMAT}"),
        ";",
        "list-panes",
        "-a",
        "-F",
        "pane\x1f#{pane_id}\x1f#{window_id}\x1f#{session_id}\x1f#{session_name}\x1f#{@agent-plane-sidebar}",
    ])?)?;
    let client = context.client(name)?;
    // A session without a workspace, such as the tasks session, goes through the one you are in.
    let workspace = index
        .workspace_of(&client.session)
        .unwrap_or(&index.workspace);
    let agent = destination(&index, workspace, &client.pane, direction)?;
    let pane = context.pane(agent)?;
    if client.pane == pane.id {
        return Ok(());
    }
    guard_destination(&context.clients, client, &pane.session, &pane.window)?;
    if let Some(sidebar) = context
        .panes
        .iter()
        .find(|pane| pane.window == client.window && pane.session == client.session && pane.sidebar)
    {
        // The sidebar's j/k carries its pane with the client. Keep that same viewport,
        // filters and selection history when the key comes from a chat.
        if let Some(command) = crate::sidebar::switch_for_client(
            &sidebar.id,
            &agent.session,
            &agent.window,
            &agent.pane,
            true,
            crate::sidebar::Origin::Popup(name),
        )? {
            let command: Vec<_> = command.iter().map(String::as_str).collect();
            tmux::run(&command)?;
        }
    } else {
        tmux::run(&[
            "switch-client",
            "-c",
            &client.name,
            "-t",
            &format!("{}:{}.{}", pane.session, pane.window, pane.id),
        ])?;
    }
    // Sidebars highlight the active pane the daemon publishes. A move within a window changes
    // nothing else on screen, so publish it now rather than on the next scan.
    crate::lifecycle::run(crate::lifecycle::Action::Tick)
}
