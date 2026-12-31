//! `w`: the workspaces. `Enter` shows one, `c` starts a new one, `r` renames one and `m` moves the
//! selected agent's project into one. The sidebar and the picker alike; it takes the whole list
//! while open and consumes every key.

use super::{Origin, Sidebar, cancels, clients, delete_word, input_client};
use crate::index::State;
use crate::ui::{OVERLAY, SUBTEXT, SURFACE0, TEXT, colour, hints, icon, truncate};
use crate::{sessions, tmux, workspaces};
use anyhow::{Context, Result, bail};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

#[derive(Default)]
pub(crate) struct Menu {
    view: Option<View>,
}

struct View {
    /// The highlighted workspace, by name, so a refresh never moves it.
    selected: String,
    /// A name being typed.
    naming: Option<Naming>,
    closing: Option<(workspaces::ClosePlan, bool)>,
    /// Why the last action failed, until the next key.
    error: Option<String>,
}

struct Naming {
    /// A new name for the highlighted workspace, or the name of a new one.
    renaming: bool,
    name: String,
}

impl Menu {
    pub(crate) fn is_open(&self) -> bool {
        self.view.is_some()
    }
}

impl Sidebar {
    pub(crate) fn workspace_key(&mut self, key: KeyEvent, origin: Origin<'_>) -> bool {
        if self.menu.view.is_none() {
            let opens = key.code == KeyCode::Char('w')
                && key.modifiers.is_empty()
                && self.editing.is_none()
                && !self.typing_query()
                && !self.auto_name.open
                && !self.help.open
                && self.killing.is_none()
                && self.new_agent.is_none()
                && self.project_rename.is_none()
                && self.project_move.is_none()
                && self.tasks.stopping.is_none()
                && !self.restore.is_open();
            if opens {
                self.notice = None;
                self.menu.view = Some(View {
                    selected: self.workspace.clone().unwrap_or_default(),
                    naming: None,
                    closing: None,
                    error: None,
                });
            }
            return opens;
        }
        let view = self.menu.view.as_mut().expect("menu is open");
        view.error = None;
        // Cancellation has priority over character shortcuts, including Ctrl-C.
        if cancels(key) {
            if view.naming.take().is_none() && view.closing.take().is_none() {
                self.menu.view = None;
            }
            return true;
        }
        if let Some((_, terminate)) = &mut view.closing {
            match key.code {
                KeyCode::Char('n') if key.modifiers.is_empty() => {
                    if *terminate {
                        view.closing = None;
                    } else {
                        *terminate = true;
                    }
                }
                KeyCode::Enter | KeyCode::Char('y') if key.modifiers.is_empty() => {
                    let (plan, terminate) = view.closing.take().expect("closing");
                    match plan.apply(terminate) {
                        Ok(()) => {
                            if self.workspace.as_deref() == Some(&plan.name) {
                                self.workspace = Some(workspaces::FIRST.into());
                            }
                            self.menu.view = None;
                            self.notice = Some(format!("closed {}", plan.name));
                            self.left = terminate && matches!(origin, Origin::Popup(_));
                        }
                        Err(error) => self.menu_error(error),
                    }
                }
                _ => {}
            }
            return true;
        }
        if let Some(naming) = &mut view.naming {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Enter => {
                    let naming = view.naming.take().expect("naming");
                    let selected = view.selected.clone();
                    let result = if naming.renaming {
                        self.rename_workspace(&selected, &naming.name)
                    } else {
                        self.new_workspace(&naming.name, origin)
                    };
                    if let Err(error) = result {
                        let view = self.menu.view.as_mut().expect("menu is open");
                        view.error = Some(format!("{error:#}"));
                        view.naming = Some(naming);
                    }
                }
                _ if cancels(key) => view.naming = None,
                KeyCode::Backspace => {
                    naming.name.pop();
                }
                KeyCode::Char('w') if ctrl => delete_word(&mut naming.name),
                KeyCode::Char('u') if ctrl => naming.name.clear(),
                KeyCode::Char(c) if !ctrl => naming.name.push(c),
                _ => {}
            }
            return true;
        }
        let names: Vec<String> = self.workspaces.iter().map(|w| w.name.clone()).collect();
        let position = names.iter().position(|name| *name == view.selected);
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(next) =
                    position.map_or(Some(0), |p| (p + 1 < names.len()).then_some(p + 1))
                {
                    view.selected = names.get(next).cloned().unwrap_or_default();
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(p) = position.and_then(|p| p.checked_sub(1)) {
                    view.selected = names[p].clone();
                }
            }
            KeyCode::Char('c') => {
                view.naming = Some(Naming {
                    renaming: false,
                    name: String::new(),
                })
            }
            KeyCode::Char('x') if position.is_some() => {
                match workspaces::ClosePlan::new(&view.selected) {
                    Ok(plan) => view.closing = Some((plan, false)),
                    Err(error) => view.error = Some(format!("{error:#}")),
                }
            }
            KeyCode::Char('r') if position.is_some() && view.selected != workspaces::FIRST => {
                view.naming = Some(Naming {
                    renaming: true,
                    name: view.selected.clone(),
                })
            }
            KeyCode::Enter if position.is_some() => {
                let selected = view.selected.clone();
                if let Err(error) = self.show_workspace(&selected, origin) {
                    self.menu_error(error);
                }
            }
            KeyCode::Char('m') if position.is_some() => {
                let selected = view.selected.clone();
                if let Err(error) = self.move_project(&selected) {
                    self.menu_error(error);
                }
            }
            KeyCode::Char('w' | 'q') => self.menu.view = None,
            _ if cancels(key) => self.menu.view = None,
            _ => {}
        }
        true
    }

    fn menu_error(&mut self, error: anyhow::Error) {
        if let Some(view) = &mut self.menu.view {
            view.error = Some(format!("{error:#}"));
        }
    }

    /// Take the client to the session it used last in the workspace. The picker closes; a
    /// sidebar stays behind in the window the client left.
    fn show_workspace(&mut self, workspace: &str, origin: Origin<'_>) -> Result<()> {
        if self.workspace.as_deref() == Some(workspace) {
            self.menu.view = None;
            return Ok(());
        }
        let clients = clients()?;
        let client = input_client(&clients, origin)?;
        workspaces::switch(workspace, Some(&client.name))?;
        self.menu.view = None;
        self.left = matches!(origin, Origin::Popup(_));
        Ok(())
    }

    /// A new workspace starts with a project in the folder this list runs in, named after that
    /// folder, and the client goes there.
    fn new_workspace(&mut self, name: &str, origin: Origin<'_>) -> Result<()> {
        workspaces::validate(name)?;
        if name == workspaces::FIRST {
            bail!("main is reserved");
        }
        if self.workspaces.iter().any(|w| w.name == name) {
            bail!("workspace {name} exists");
        }
        let clients = clients()?;
        let client = input_client(&clients, origin)?;
        // Its first project is named after the folder, as any project is.
        let (session, _) = sessions::create_folder_project(None, name)?;
        tmux::run(&["switch-client", "-c", &client.name, "-t", &session])?;
        self.menu.view = None;
        self.left = matches!(origin, Origin::Popup(_));
        Ok(())
    }

    fn rename_workspace(&mut self, workspace: &str, name: &str) -> Result<()> {
        workspaces::rename(workspace, name)?;
        if let Some(view) = &mut self.menu.view {
            view.selected = name.to_owned();
        }
        if self.workspace.as_deref() == Some(workspace) {
            self.workspace = Some(name.to_owned());
        }
        Ok(())
    }

    /// The selected agent's whole project joins the highlighted workspace.
    fn move_project(&mut self, workspace: &str) -> Result<()> {
        let agent = self
            .selected()
            .context("select an agent to choose its project")?;
        if agent.workspace == workspace {
            bail!("{} is already in {workspace}", agent.session);
        }
        let project = agent.session.clone();
        workspaces::move_sessions(std::slice::from_ref(&project), workspace)?;
        self.menu.view = None;
        self.notice = Some(format!("moved {project} to {workspace}"));
        Ok(())
    }

    /// Whole area, like the help.
    pub(crate) fn draw_menu(&self, f: &mut Frame, area: Rect) {
        let Some(view) = &self.menu.view else {
            return;
        };
        let width = area.width as usize;
        let mut body: Vec<Line> = self
            .workspaces
            .iter()
            .map(|workspace| {
                let here = self.workspace.as_ref() == Some(&workspace.name);
                // What wants you there, without counts: those live in the status bar.
                let marks: Vec<Span> = [State::Blocked, State::Done]
                    .into_iter()
                    .filter(|state| {
                        self.everyone
                            .iter()
                            .any(|a| a.workspace == workspace.name && a.state == *state)
                    })
                    .map(|state| Span::styled(format!(" {}", icon(state)), colour(state)))
                    .collect();
                let marks_width: usize = marks.iter().map(Span::width).sum();
                let label = if here { "  here" } else { "" };
                let name = truncate(
                    &workspace.name,
                    width.saturating_sub(4 + label.len() + marks_width),
                );
                let mut line = vec![
                    Span::raw(" "),
                    Span::styled(if here { "• " } else { "  " }, Style::default().fg(TEXT)),
                    Span::styled(name.clone(), Style::default().fg(TEXT).bold()),
                    Span::styled(label, OVERLAY),
                ];
                let used = 3 + name.chars().count() + label.len() + marks_width;
                line.push(Span::raw(" ".repeat(width.saturating_sub(used + 1))));
                line.extend(marks);
                let line = Line::from(line);
                if workspace.name == view.selected {
                    line.style(Style::default().bg(SURFACE0))
                } else {
                    line
                }
            })
            .collect();
        if let Some((plan, terminate)) = &view.closing {
            let (sessions, move_) = match plan.sessions.len() {
                1 => ("1 session".to_owned(), "moves"),
                n => (format!("{n} sessions"), "move"),
            };
            body = if *terminate {
                vec![
                    Line::styled(
                        truncate(&format!(" end {sessions} of {}?", plan.name), width),
                        Style::default().fg(colour(State::Blocked)).bold(),
                    ),
                    Line::default(),
                    Line::styled(" Every agent in them stops.", TEXT),
                    Line::styled(" Background tasks move to main.", SUBTEXT),
                ]
            } else {
                vec![
                    Line::styled(
                        truncate(&format!(" close {}?", plan.name), width),
                        Style::default().fg(TEXT).bold(),
                    ),
                    Line::default(),
                    Line::styled(format!(" Its {sessions} {move_} to main,"), TEXT),
                    Line::styled(" with their agents still running.", TEXT),
                ]
            };
        }
        if let Some(naming) = &view.naming {
            body.push(Line::default());
            let prompt = if naming.renaming {
                format!(" rename {}: ", view.selected)
            } else {
                " new workspace: ".to_owned()
            };
            body.push(Line::from(vec![
                Span::styled(prompt, SUBTEXT),
                Span::styled(
                    format!("{}▏", naming.name),
                    Style::default().fg(colour(State::Done)),
                ),
            ]));
        }
        if let Some(error) = &view.error {
            body.push(Line::default());
            body.push(Line::styled(
                truncate(&format!(" {error}"), width),
                colour(State::Blocked),
            ));
        }
        let project = self.selected().map(|a| a.session.clone());
        let footer = if let Some((_, terminate)) = &view.closing {
            if *terminate {
                vec![hints(&[("⏎", "end sessions"), ("n/esc", "cancel")])]
            } else {
                vec![
                    hints(&[("⏎", "move to main"), ("n", "end them")]),
                    hints(&[("esc", "cancel")]),
                ]
            }
        } else if view.naming.is_some() {
            vec![hints(&[("⏎", "save"), ("esc", "cancel")])]
        } else {
            let mut second = Vec::new();
            if let Some(project) = &project {
                second.push(("m", format!("move {} here", truncate(project, 16))));
            }
            second.push(("esc", "close".to_owned()));
            let second: Vec<(&str, &str)> = second.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let mut footer = vec![hints(&[("⏎", "switch"), ("c", "new")])];
            if view.selected != workspaces::FIRST {
                footer.push(hints(&[("r", "rename"), ("x", "close")]));
            }
            footer.push(hints(&second));
            footer
        };
        let [title_area, body_area, footer_area] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(footer.len() as u16),
        ])
        .areas(area);
        f.render_widget(
            Paragraph::new(Line::styled(
                " workspaces",
                Style::default().fg(TEXT).bold(),
            )),
            title_area,
        );
        f.render_widget(Paragraph::new(body), body_area);
        f.render_widget(Paragraph::new(footer), footer_area);
    }
}
