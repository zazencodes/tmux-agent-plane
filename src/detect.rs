//! Join kind-specific observations to the live tmux panes.
use crate::agents::{Observation, ProcessTable, RawState, ScanContext};
use crate::diagnostics::{Batch, Issue};
use crate::index::Kind;
use crate::tmux::Pane;
use anyhow::{Context, Result, anyhow};
use clap::ValueEnum;
use std::collections::{HashMap, HashSet};

pub struct Detected {
    pub pane: Pane,
    /// The agent's own process.
    pub pid: i32,
    pub kind: Kind,
    pub state: RawState,
    pub detail: Option<String>,
    pub title: String,
    pub session_id: Option<String>,
    pub preserve_title: bool,
    /// Monotonic completed turns within completion_epoch, when available.
    pub completed_turns: Option<u64>,
    /// Stable publisher lifetime for the monotonic completion counter.
    pub completion_epoch: Option<String>,
}

pub fn detect(panes: &[Pane]) -> Result<Batch<Detected>> {
    // A shared process-table failure invalidates the whole scan and is fatal.
    let processes = ProcessTable::load().context("loading process table")?;
    Ok(detect_with(panes, &processes))
}

/// Detect against a process table the caller also uses for something else.
pub fn detect_with(panes: &[Pane], processes: &ProcessTable) -> Batch<Detected> {
    let context = ScanContext { panes, processes };
    scan_kinds(panes, processes, |kind| (kind.adapter().scan)(&context))
}

fn scan_kinds(
    panes: &[Pane],
    processes: &ProcessTable,
    mut scan: impl FnMut(Kind) -> Result<Vec<Observation>>,
) -> Batch<Detected> {
    let mut batch = Batch {
        values: Vec::new(),
        issues: Vec::new(),
    };
    for &kind in Kind::value_variants() {
        let observations = match scan(kind) {
            Ok(observations) => observations,
            Err(error) => {
                batch
                    .issues
                    .push(Issue::new(format!("scan:{}", kind.as_str()), error));
                continue;
            }
        };
        for observation in observations {
            let Some(pane) = panes.iter().find(|p| p.id == observation.pane_id) else {
                batch.issues.push(Issue::new(
                    format!("scan:{}:{}", kind.as_str(), observation.pane_id),
                    anyhow!("observed missing pane {}", observation.pane_id),
                ));
                continue;
            };
            // A task runs whatever it was given, an agent CLI included. It is never an agent.
            if pane.task {
                continue;
            }
            batch.values.push(Detected {
                pane: pane.clone(),
                pid: observation.pid,
                kind,
                state: observation.state,
                detail: observation.detail,
                title: observation.title,
                session_id: observation.session_id,
                preserve_title: observation.preserve_title,
                completed_turns: observation.completed_turns,
                completion_epoch: observation.completion_epoch,
            });
        }
    }
    // An agent can run another CLI as a tool. Only the outermost observed agent owns
    // the pane; its descendants borrow that terminal and its published title.
    let helpers: HashSet<_> = batch
        .values
        .iter()
        .filter(|child| {
            batch.values.iter().any(|parent| {
                child.pane.id == parent.pane.id
                    && child.pid != parent.pid
                    && processes.is_descendant(child.pid, parent.pid)
            })
        })
        .map(|d| (d.pane.id.clone(), d.pid))
        .collect();
    batch
        .values
        .retain(|d| !helpers.contains(&(d.pane.id.clone(), d.pid)));

    let mut occupied: HashMap<String, Vec<(Kind, i32)>> = HashMap::new();
    for d in &batch.values {
        occupied
            .entry(d.pane.id.clone())
            .or_default()
            .push((d.kind, d.pid));
    }
    // Unrelated claimants remain ambiguous. Withdraw only this pane, keeping healthy
    // observations of the same kinds visible and the conflict explicit in diagnostics.
    let mut invalid = HashSet::new();
    for (pane, claims) in occupied {
        if claims.len() > 1 {
            invalid.insert(pane.clone());
            let identities = claims
                .iter()
                .map(|(kind, pid)| format!("{} PID {pid}", kind.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            for (kind, _) in claims {
                batch.issues.push(Issue::new(
                    format!("scan:{}:{pane}", kind.as_str()),
                    anyhow!("ambiguous agent identity in pane {pane}: {identities}"),
                ));
            }
        }
    }
    batch.values.retain(|d| !invalid.contains(&d.pane.id));
    batch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: &str) -> Pane {
        Pane {
            id: id.into(),
            pid: 1,
            session: "test".into(),
            session_id: "$1".into(),
            workspace: "main".into(),
            window: "@1".into(),
            window_index: 1,
            pane_index: 0,
            cwd: "/tmp".into(),
            title: "task".into(),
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
    fn observation(id: &str) -> Observation {
        Observation {
            pane_id: id.into(),
            pid: 1,
            state: RawState::Working,
            detail: None,
            title: "task".into(),
            session_id: None,
            preserve_title: false,
            completed_turns: None,
            completion_epoch: None,
        }
    }

    #[test]
    fn kind_fault_does_not_discard_other_kinds_and_next_scan_recovers() {
        let panes = [pane("%1"), pane("%2")];
        for failed in [true, false] {
            let batch = scan_kinds(
                &panes,
                &ProcessTable {
                    processes: HashMap::new(),
                },
                |kind| match kind {
                    Kind::Claude if failed => {
                        Err(anyhow!("unknown state").context("fixture session"))
                    }
                    Kind::Claude => Ok(vec![observation("%1")]),
                    Kind::Codex => Ok(vec![observation("%2")]),
                    _ => Ok(Vec::new()),
                },
            );
            assert!(batch.values.iter().any(|d| d.kind == Kind::Codex));
            assert_eq!(batch.values.len(), if failed { 1 } else { 2 });
            assert_eq!(batch.issues.len(), usize::from(failed));
            if failed {
                assert_eq!(batch.issues[0].component, "scan:claude");
                assert_eq!(batch.issues[0].message, "fixture session: unknown state");
            }
        }
    }

    #[test]
    fn a_task_pane_is_never_an_agent_and_faults_nothing() {
        let mut task = pane("%2");
        task.task = true;
        let panes = [pane("%1"), task];
        let batch = scan_kinds(
            &panes,
            &ProcessTable {
                processes: HashMap::new(),
            },
            |kind| match kind {
                Kind::Claude => Ok(vec![observation("%1"), observation("%2")]),
                Kind::Codex => Ok(vec![observation("%2")]),
                _ => Ok(Vec::new()),
            },
        );
        assert_eq!(batch.values.len(), 1);
        assert_eq!(batch.values[0].pane.id, "%1");
        assert!(batch.issues.is_empty());
    }

    #[test]
    fn ambiguous_claims_and_missing_panes_leave_healthy_observations_visible() {
        let panes = [pane("%1"), pane("%2"), pane("%3"), pane("%4")];
        let processes = ProcessTable {
            processes: HashMap::new(),
        };
        let batch = scan_kinds(&panes, &processes, |kind| match kind {
            Kind::Claude => Ok(vec![observation("%1"), observation("%2")]),
            Kind::Codex => Ok(vec![observation("%1"), observation("%3")]),
            Kind::Pi => Ok(vec![observation("%4")]),
            _ => Ok(Vec::new()),
        });
        assert_eq!(batch.values.len(), 3);
        assert!(batch.values.iter().all(|d| d.pane.id != "%1"));
        assert!(batch.values.iter().any(|d| d.kind == Kind::Claude));
        assert!(batch.values.iter().any(|d| d.kind == Kind::Codex));
        assert_eq!(batch.issues.len(), 2);
        assert!(batch.issues.iter().all(|i| i.component.ends_with(":%1")));
        assert!(
            batch
                .issues
                .iter()
                .all(|i| i.message.contains("claude PID 1, codex PID 1"))
        );
        let batch = scan_kinds(&panes, &processes, |kind| match kind {
            Kind::Claude => Ok(vec![observation("%1"), observation("%missing")]),
            _ => Ok(Vec::new()),
        });
        assert_eq!(batch.values.len(), 1);
        assert_eq!(batch.values[0].pane.id, "%1");
        assert_eq!(batch.issues.len(), 1);
        assert_eq!(batch.issues[0].component, "scan:claude:%missing");
    }

    #[test]
    fn nested_tools_keep_the_outer_agent_for_every_kind_and_adapter_order() {
        use crate::agents::Process;
        let panes = [pane("%1"), pane("%2")];
        let processes = ProcessTable {
            processes: [(10, 1), (11, 10), (12, 11), (13, 12), (20, 1)]
                .into_iter()
                .map(|(pid, parent)| {
                    (
                        pid,
                        Process {
                            pid,
                            parent,
                            executable: String::new(),
                            argv: String::new(),
                        },
                    )
                })
                .collect(),
        };
        for &owner in Kind::value_variants() {
            for &tool in Kind::value_variants() {
                let batch = scan_kinds(&panes, &processes, |kind| {
                    let mut found = Vec::new();
                    if kind == owner {
                        let mut o = observation("%1");
                        o.pid = 10;
                        found.push(o);
                    }
                    if kind == tool {
                        let mut o = observation("%1");
                        o.pid = 13;
                        found.push(o);
                        // A separate agent of the tool's kind must remain visible too.
                        let mut o = observation("%2");
                        o.pid = 20;
                        found.push(o);
                    }
                    Ok(found)
                });
                assert!(batch.issues.is_empty(), "{owner:?} -> {tool:?}");
                assert_eq!(batch.values.len(), 2, "{owner:?} -> {tool:?}");
                assert!(batch.values.iter().any(|d| d.kind == owner && d.pid == 10));
                assert!(batch.values.iter().any(|d| d.kind == tool && d.pid == 20));
            }
        }
    }

    #[test]
    fn sibling_processes_remain_ambiguous() {
        use crate::agents::Process;
        let panes = [pane("%1")];
        let processes = ProcessTable {
            processes: [10, 11]
                .into_iter()
                .map(|pid| {
                    (
                        pid,
                        Process {
                            pid,
                            parent: 1,
                            executable: String::new(),
                            argv: String::new(),
                        },
                    )
                })
                .collect(),
        };
        let batch = scan_kinds(&panes, &processes, |kind| {
            let pid = match kind {
                Kind::Agy => 10,
                Kind::Codex => 11,
                _ => return Ok(Vec::new()),
            };
            let mut o = observation("%1");
            o.pid = pid;
            Ok(vec![o])
        });
        assert!(batch.values.is_empty());
        assert_eq!(batch.issues.len(), 2);
    }
}
