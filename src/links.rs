//! Who spawned whom. `spawn` and `restore` put the parent agent's pane id on the child's pane in
//! `@agent-plane-parent`. The first tick that sees both agents binds the link to their processes,
//! `<parent pane> <parent pid> <child pid>`, so it lasts exactly as long as the child agent and
//! says when the parent has ended. A link never moves to whatever runs in a pane later.
use crate::diagnostics::Issue;
use crate::index::Agent;
use crate::tmux::Pane;
use anyhow::{Result, anyhow, bail};
use std::collections::HashMap;

pub const OPTION: &str = "@agent-plane-parent";

#[derive(Debug, PartialEq)]
enum Link<'a> {
    Unbound(&'a str),
    Bound {
        parent: &'a str,
        parent_pid: i32,
        child_pid: i32,
    },
}

fn parse(value: &str) -> Result<Option<Link<'_>>> {
    let fields: Vec<&str> = value.split(' ').collect();
    let pane = |s: &str| s.starts_with('%') && s[1..].parse::<u32>().is_ok();
    Ok(match fields.as_slice() {
        [""] => None,
        [parent] if pane(parent) => Some(Link::Unbound(parent)),
        [parent, parent_pid, child_pid] if pane(parent) => Some(Link::Bound {
            parent,
            parent_pid: parent_pid.parse()?,
            child_pid: child_pid.parse()?,
        }),
        _ => bail!("invalid parent link {value:?}"),
    })
}

/// Set each detected agent's `parent` and `parent_ended` from its pane's link. `pids` holds the
/// agent process of every agent detected this tick; an agent withdrawn by a scan fault keeps what
/// it had. `write` sets a pane's link option, or unsets it with `None`.
pub fn resolve(
    agents: &mut [Agent],
    pids: &HashMap<String, i32>,
    panes: &[Pane],
    mut write: impl FnMut(&str, Option<&str>) -> Result<()>,
) -> Vec<Issue> {
    let mut issues = Vec::new();
    let tracked: Vec<String> = agents.iter().map(|a| a.pane.clone()).collect();
    for agent in agents.iter_mut() {
        let Some(&pid) = pids.get(&agent.pane) else {
            continue;
        };
        let raw = panes
            .iter()
            .find(|p| p.id == agent.pane)
            .map_or("", |p| p.parent.as_str());
        let (parent, ended) = match parse(raw) {
            Err(error) => {
                issues.push(Issue::new(format!("link:{}", agent.pane), error));
                (None, false)
            }
            Ok(None) => (None, false),
            // The parent is not running yet (restore brings agents back one by one).
            Ok(Some(Link::Unbound(parent))) => match pids.get(parent) {
                None => (None, false),
                Some(parent_pid) => {
                    let bound = format!("{parent} {parent_pid} {pid}");
                    match write(&agent.pane, Some(&bound)) {
                        Ok(()) => (Some(parent.to_string()), false),
                        Err(error) => {
                            issues.push(Issue::new(format!("link:{}", agent.pane), error));
                            (None, false)
                        }
                    }
                }
            },
            // Another agent runs in the pane now: the link belonged to the one before.
            Ok(Some(Link::Bound { child_pid, .. })) if child_pid != pid => {
                if let Err(error) = write(&agent.pane, None) {
                    issues.push(Issue::new(format!("link:{}", agent.pane), error));
                }
                (None, false)
            }
            Ok(Some(Link::Bound {
                parent, parent_pid, ..
            })) => match pids.get(parent) {
                Some(&live) if live == parent_pid => (Some(parent.to_string()), false),
                // Withdrawn by a scan fault: still the agent it was.
                None if tracked.iter().any(|p| p == parent) => (Some(parent.to_string()), false),
                _ => (None, true),
            },
        };
        agent.parent = parent;
        agent.parent_ended = ended;
    }
    issues.extend(break_cycles(agents));
    issues
}

/// Links point at agents that existed first, so a cycle means corrupt pane options.
fn break_cycles(agents: &mut [Agent]) -> Vec<Issue> {
    let parents: HashMap<String, String> = agents
        .iter()
        .filter_map(|a| Some((a.pane.clone(), a.parent.clone()?)))
        .collect();
    let mut issues = Vec::new();
    for agent in agents.iter_mut() {
        let mut current = agent.parent.as_deref();
        for _ in 0..parents.len() {
            match current {
                Some(pane) if pane == agent.pane => {
                    issues.push(Issue::new(
                        format!("link:{}", agent.pane),
                        anyhow!("parent links form a cycle through {}", agent.pane),
                    ));
                    agent.parent = None;
                    break;
                }
                Some(pane) => current = parents.get(pane).map(String::as_str),
                None => break,
            }
        }
    }
    issues
}
