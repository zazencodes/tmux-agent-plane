//! `v`: search existing projects or type a new session name, in either agent list.

use super::{Sidebar, cancels, delete_word};
use crate::index::{Agent, State, WorkspaceSession};
use crate::ui::{SUBTEXT, TEXT, colour, hints, truncate};
use crate::{sessions, tasks};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Matcher, Utf32Str};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;
use ratatui::text::Line;

pub(crate) struct ProjectMove {
    /// The agent when `v` was pressed; moves revalidate its native identity.
    agent: Agent,
    projects: Vec<WorkspaceSession>,
    /// Names in every workspace: tmux names are global, so these cannot be created.
    taken: Vec<String>,
    query: String,
    matches: Vec<usize>,
    selected: usize,
    error: Option<String>,
}

impl ProjectMove {
    fn can_create(&self) -> bool {
        !self.query.is_empty() && !self.taken.contains(&self.query)
    }

    fn count(&self) -> usize {
        self.matches.len() + usize::from(self.can_create())
    }

    fn search(&mut self) {
        let pattern = Pattern::new(
            &self.query,
            CaseMatching::Ignore,
            Normalization::Never,
            AtomKind::Fuzzy,
        );
        let mut matcher = Matcher::new(nucleo_matcher::Config::DEFAULT);
        let mut buffer = Vec::new();
        let mut matches: Vec<_> = self
            .projects
            .iter()
            .enumerate()
            .filter_map(|(i, project)| {
                pattern
                    .score(Utf32Str::new(&project.name, &mut buffer), &mut matcher)
                    .map(|score| (i, score))
            })
            .collect();
        matches.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        self.matches = matches.into_iter().map(|(i, _)| i).collect();
        self.selected = 0;
    }

    fn step(&mut self, down: bool) {
        let count = self.count();
        if count > 0 {
            self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
        }
    }
}

impl Sidebar {
    /// While a destination is typed, every key belongs to this menu.
    pub(crate) fn move_key(&mut self, key: KeyEvent) -> bool {
        if let Some(picker) = &mut self.project_move {
            picker.error = None;
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                _ if cancels(key) => self.project_move = None,
                KeyCode::Down => picker.step(true),
                KeyCode::Up => picker.step(false),
                KeyCode::Char('j') if ctrl => picker.step(true),
                KeyCode::Char('k') if ctrl => picker.step(false),
                KeyCode::Enter if picker.count() > 0 => {
                    let (name, result) = if let Some(&i) = picker.matches.get(picker.selected) {
                        let project = &picker.projects[i];
                        (
                            project.name.clone(),
                            sessions::move_agent(&picker.agent, &project.id),
                        )
                    } else {
                        (
                            picker.query.clone(),
                            sessions::move_to_new_project(&picker.agent, &picker.query),
                        )
                    };
                    match result {
                        Ok(_) => {
                            self.notice = Some(format!("moved {} to {name}", picker.agent.name));
                            self.project_move = None;
                        }
                        Err(error) => picker.error = Some(format!("{error:#}")),
                    }
                }
                KeyCode::Backspace => {
                    picker.query.pop();
                    picker.search();
                }
                KeyCode::Char('w') if ctrl => {
                    delete_word(&mut picker.query);
                    picker.search();
                }
                KeyCode::Char('u') if ctrl => {
                    picker.query.clear();
                    picker.search();
                }
                KeyCode::Char(c) if !ctrl => {
                    picker.query.push(c);
                    picker.search();
                }
                _ => {}
            }
            return true;
        }
        if key.code != KeyCode::Char('v')
            || !key.modifiers.is_empty()
            || self.editing.is_some()
            || self.typing_query()
            || self.auto_name.open
            || self.help.open
            || self.killing.is_some()
            || self.new_agent.is_some()
            || self.project_rename.is_some()
            || self.tasks.stopping.is_some()
            || self.restore.is_open()
            || self.menu.is_open()
        {
            return false;
        }
        self.notice = None;
        let Some(agent) = self.selected() else {
            self.notice = Some("select an agent to move it".into());
            return true;
        };
        let projects: Vec<_> = self
            .workspaces
            .iter()
            .filter(|w| w.name == agent.workspace)
            .flat_map(|w| &w.sessions)
            .filter(|s| s.name != agent.session && s.name != tasks::SESSION)
            .cloned()
            .collect();
        let mut picker = ProjectMove {
            agent: agent.clone(),
            taken: self
                .workspaces
                .iter()
                .flat_map(|w| &w.sessions)
                .map(|s| s.name.clone())
                .chain([tasks::SESSION.into()])
                .collect(),
            projects,
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            error: None,
        };
        picker.search();
        self.project_move = Some(picker);
        true
    }
}

pub(crate) fn footer(picker: &ProjectMove, width: usize, height: usize) -> Vec<Line<'static>> {
    // Keep the destination under the selection visible, without swallowing the agent list.
    let rows = height
        .saturating_sub(3 + usize::from(picker.error.is_some()))
        .clamp(1, 6);
    let start = picker.selected.saturating_sub(rows - 1);
    let end = (start + rows).min(picker.count());
    let mut lines = vec![
        Line::styled(
            truncate(
                &format!(
                    " move {} to{}{}",
                    picker.agent.name,
                    if start > 0 { " ↑" } else { "" },
                    if end < picker.count() { " ↓" } else { "" }
                ),
                width,
            ),
            Style::default().fg(TEXT).bold(),
        ),
        Line::styled(
            format!(
                " › {}▏",
                picker
                    .query
                    .chars()
                    .rev()
                    .take(width.saturating_sub(5))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<String>()
            ),
            Style::default().fg(TEXT),
        ),
    ];
    if picker.query.is_empty() {
        lines[1] = Line::styled(" › ▏ search or new session", SUBTEXT);
    }
    if picker.count() == 0 {
        lines.push(Line::styled(" type a new session name", SUBTEXT));
    }
    for row in start..end {
        let name = match picker.matches.get(row) {
            Some(&i) => picker.projects[i].name.clone(),
            None => format!("create {}", picker.query),
        };
        lines.push(Line::styled(
            truncate(
                &format!(" {} {name}", if row == picker.selected { "▌" } else { " " }),
                width,
            ),
            if row == picker.selected {
                Style::default().fg(TEXT).bold()
            } else {
                Style::default().fg(SUBTEXT)
            },
        ));
    }
    if let Some(error) = &picker.error {
        lines.push(Line::styled(
            truncate(&format!(" {error}"), width),
            colour(State::Blocked),
        ));
    }
    lines.push(hints(&[("↑↓", "choose"), ("⏎", "move"), ("esc", "cancel")]));
    lines
}
