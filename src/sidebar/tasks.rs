//! The sidebar's background tasks: `t` shows them below the agents, where `Enter` opens one, `x`
//! asks to stop it and `R` restarts it. Sidebar only: the picker never shows tasks.

use super::{Origin, Sidebar, kill_accepts, switch_to};
use crate::index::State;
use crate::tasks::{self, Status, Task};
use crate::tmux;
use crate::ui::{OVERLAY, SUBTEXT, SURFACE0, TEXT, colour, truncate};
use anyhow::Result;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::ListItem;
use std::collections::HashSet;
use std::path::Path;

#[derive(Default)]
pub(crate) struct Section {
    /// `t`: list tasks; the running sidebar saves and follows the shared setting.
    pub(crate) shown: bool,
    pub(crate) only_agents: bool,
    /// Every task in the index, less those just stopped here.
    all: Vec<Task>,
    /// Stopped from this sidebar: hidden until the daemon drops them from the index.
    stopped: HashSet<String>,
    /// `x` pinned this task and waits for Enter or `y`.
    pub(crate) stopping: Option<Task>,
}

impl Section {
    pub(crate) fn apply(&mut self, tasks: Vec<Task>) {
        self.stopped
            .retain(|pane| tasks.iter().any(|t| &t.pane == pane));
        self.all = tasks
            .into_iter()
            .filter(|t| !self.stopped.contains(&t.pane))
            .collect();
    }

    pub(crate) fn clear(&mut self) {
        self.all.clear();
    }

    /// Whether any task exists, shown or not.
    pub(crate) fn exist(&self) -> bool {
        !self.all.is_empty()
    }

    /// The task rows, below the agent rows.
    pub(crate) fn rows(&self) -> &[Task] {
        if self.shown && !self.only_agents {
            &self.all
        } else {
            &[]
        }
    }
}

impl Sidebar {
    /// Agent rows, then task rows.
    pub(crate) fn row_count(&self) -> usize {
        self.agents.len() + self.tasks.rows().len()
    }

    pub(crate) fn selected_task(&self) -> Option<&Task> {
        let i = self.list.selected()?.checked_sub(self.agents.len())?;
        self.tasks.rows().get(i)
    }

    /// The list row of a task pane.
    pub(crate) fn task_row(&self, pane: &str) -> Option<usize> {
        self.tasks
            .rows()
            .iter()
            .position(|t| t.pane == pane)
            .map(|i| i + self.agents.len())
    }

    /// Session, window and pane of any row.
    fn row_target(&self, row: usize) -> Option<(&str, &str, &str)> {
        match self.agents.get(row) {
            Some(a) => Some((&a.session, &a.window, &a.pane)),
            None => self
                .tasks
                .rows()
                .get(row - self.agents.len())
                .map(|t| (t.session.as_str(), t.window.as_str(), t.pane.as_str())),
        }
    }

    /// `t`, and `x` / `R` on a task row. A stop waiting for its answer consumes every key: Enter
    /// or `y` stops, any other key only cancels.
    pub(crate) fn task_key(&mut self, key: KeyEvent, origin: Origin<'_>) -> bool {
        let Origin::Sidebar(own) = origin else {
            return false;
        };
        if let Some(task) = self.tasks.stopping.take() {
            self.notice = None;
            if kill_accepts(key) {
                match self.confirm_stop(&task, own) {
                    Ok(next) => {
                        self.tasks.stopped.insert(task.pane.clone());
                        self.tasks.all.retain(|t| t.pane != task.pane);
                        self.navigation.pane = next;
                        self.rebuild();
                    }
                    Err(error) => self.notice = Some(format!("{error:#}")),
                }
            }
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || self.editing.is_some()
            || self.typing_query()
            || self.killing.is_some()
            || self.new_agent.is_some()
        {
            return false;
        }
        match key.code {
            KeyCode::Char('t') => {
                self.notice = None;
                self.tasks.shown = !self.tasks.shown;
                if self.tasks.shown && !self.tasks.exist() {
                    self.notice = Some("no background tasks".into());
                }
                self.rebuild();
            }
            KeyCode::Char('x') => {
                let Some(task) = self.selected_task().cloned() else {
                    return false;
                };
                self.notice = None;
                self.tasks.stopping = Some(task);
            }
            KeyCode::Char('R') => {
                let Some(task) = self.selected_task().cloned() else {
                    return false;
                };
                // The row shows it running again on the next read; only a failure needs words.
                self.notice = tasks::restart(&task.definition.name, Some(&task.pane))
                    .err()
                    .map(|error| format!("{error:#}"));
            }
            _ => return false,
        }
        true
    }

    /// Move off to the next row first, as a kill does, then stop the pinned task. Returns the
    /// row to select.
    fn confirm_stop(&self, task: &Task, own: &str) -> Result<Option<String>> {
        let row = self
            .task_row(&task.pane)
            .ok_or_else(|| anyhow::anyhow!("task left the list; stop cancelled"))?;
        let next = self
            .row_target(row + 1)
            .or_else(|| row.checked_sub(1).and_then(|row| self.row_target(row)));
        if let Some((session, window, pane)) = next
            && let Some(command) = switch_to(own, session, window, pane, false)?
        {
            let command: Vec<_> = command.iter().map(String::as_str).collect();
            tmux::run(&command)?;
        }
        tasks::stop(&task.definition.name, Some(&task.pane))?;
        Ok(next.map(|(_, _, pane)| pane.to_owned()))
    }
}

fn project(task: &Task) -> String {
    Path::new(&task.definition.cwd)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&task.definition.cwd)
        .to_owned()
}

/// What a row says about a task's state, in its colour.
fn state(task: &Task) -> (String, Style) {
    match task.status {
        Status::Running => (
            tasks::ports_label(&task.ports, " ").unwrap_or_default(),
            Style::default().fg(TEXT),
        ),
        Status::Exited { exit_code, .. } => (format!("exit {exit_code}"), exit_style(exit_code)),
    }
}

fn exit_style(exit_code: i32) -> Style {
    Style::default().fg(if exit_code == 0 {
        OVERLAY
    } else {
        colour(State::Blocked)
    })
}

fn icon(task: &Task) -> (&'static str, Style) {
    match task.status {
        Status::Running => ("▸", Style::default().fg(colour(State::Done))),
        Status::Exited { exit_code, .. } => ("✕", exit_style(exit_code)),
    }
}

/// Since it started, or since it ended.
fn since(task: &Task) -> u64 {
    match task.status {
        Status::Running => task.started_at,
        Status::Exited { exited_at, .. } => exited_at,
    }
}

/// One line per task under a `── tasks ──` rule: `▸ web-dev  :5173  pro  3h`, or
/// `✕ worker  exit 1  pro  2m`. `selected` counts from the first task. No counts: they live in
/// the status bar.
pub(crate) fn items(
    tasks: &[Task],
    selected: Option<usize>,
    in_use: Option<&str>,
    width: usize,
) -> Vec<ListItem<'static>> {
    tasks
        .iter()
        .enumerate()
        .map(|(i, task)| {
            let mut lines = Vec::new();
            if i == 0 {
                lines.push(Line::default());
                lines.push(crate::ui::section_heading("tasks", width));
            }
            let is_selected = selected == Some(i);
            let (icon, icon_style) = icon(task);
            let (state, state_style) = state(task);
            let age = crate::ui::age(since(task));
            let state = truncate(&state, 13);
            let project = truncate(&project(task), 10);
            // Narrow rows drop the project, then the state, before the name gets too short.
            let end = [(true, true), (true, false), (false, false)]
                .into_iter()
                .map(|(with_state, with_project)| {
                    let mut end = Vec::new();
                    if with_state && !state.is_empty() {
                        end.push(Span::styled(state.clone(), state_style));
                        end.push(Span::raw("  "));
                    }
                    if with_project {
                        end.push(Span::styled(project.clone(), Style::default().fg(SUBTEXT)));
                        end.push(Span::raw("  "));
                    }
                    end.push(Span::styled(format!("{age} "), OVERLAY));
                    end
                })
                .find(|end| {
                    let used: usize = end.iter().map(Span::width).sum();
                    used + 4 + task.definition.name.chars().count().min(6) <= width
                })
                .unwrap_or_default();
            let end_width: usize = end.iter().map(Span::width).sum();
            let name_width = width.saturating_sub(end_width + 4).max(1);
            let mut name = Style::default().fg(TEXT);
            if in_use == Some(task.pane.as_str()) {
                name = name.bold();
            }
            let mut spans = vec![
                Span::styled(if is_selected { "▌" } else { " " }, icon_style),
                Span::styled(format!("{icon} "), icon_style),
                Span::styled(truncate(&task.definition.name, name_width), name),
            ];
            let used: usize = spans.iter().map(Span::width).sum();
            spans.push(Span::raw(
                " ".repeat(width.saturating_sub(used + end_width)),
            ));
            spans.extend(end);
            let line = Line::from(spans);
            lines.push(if is_selected {
                line.style(Style::default().bg(SURFACE0))
            } else {
                line
            });
            ListItem::new(lines)
        })
        .collect()
}
