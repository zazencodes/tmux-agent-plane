//! The sidebar's quota section: `u` cycles summary, details and hidden. It reads quota.json
//! and asks the daemon for a fresh read when stale, every five minutes while shown, and on `r`;
//! the request waits on its own thread, so the sidebar stays responsive.

use super::{ProviderId, Snapshot, Status, render};
use crate::index::State;
use crate::ui::{OVERLAY, colour, hints, section_heading, truncate};
use anyhow::Result;
use chrono::Utc;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(300);

/// What a sidebar knows of quota.json, and its own refresh request. The full view and the
/// panel share one.
#[derive(Default)]
pub struct Feed {
    snapshot: Option<Snapshot>,
    /// This sidebar's request, while the daemon works on it.
    request: Option<Receiver<Result<()>>>,
    requested_at: Option<Instant>,
    /// Why the last request or read failed.
    notice: Option<String>,
}

impl Feed {
    fn needs_keychain(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| {
            s.providers
                .iter()
                .any(|p| p.provider == ProviderId::Claude && p.status == Status::NeedsKeychain)
        })
    }

    pub fn refreshing(&self) -> bool {
        self.request.is_some()
    }

    /// Starts a request unless this sidebar already has one in flight. Allowing the Keychain
    /// waits for the daemon's current fetch and then runs its own.
    fn ask(&mut self, allow_keychain: bool) {
        if self.request.is_some() && !allow_keychain {
            return;
        }
        let (send, receive) = channel();
        let command = if allow_keychain {
            "quota-allow-keychain"
        } else {
            "quota-refresh"
        };
        std::thread::spawn(move || {
            let _ = send.send(crate::lifecycle::ask(command, super::REQUEST_TIMEOUT));
        });
        self.request = Some(receive);
        self.requested_at = Some(Instant::now());
    }

    fn reload(&mut self, hidden_groups: &[String]) {
        match super::read() {
            Ok(mut snapshot) => {
                if let Some(snapshot) = &mut snapshot {
                    hide_groups(snapshot, hidden_groups);
                }
                self.snapshot = snapshot;
            }
            Err(error) => self.notice = Some(format!("{error:#}")),
        }
    }

    /// Picks up a finished request, rereads the snapshot another reader may have refreshed, and
    /// asks again once both this sidebar's last request and the snapshot are five minutes old,
    /// so many sidebars share one read.
    fn tick(&mut self, now: super::Time, hidden_groups: &[String]) {
        if let Some(request) = &self.request {
            match request.try_recv() {
                Ok(result) => {
                    self.request = None;
                    self.notice = result.err().map(|e| format!("refresh failed: {e:#}"));
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.request = None;
                    self.notice = Some("refresh failed: request thread ended".into());
                }
            }
        }
        self.reload(hidden_groups);
        if self.request.is_none() && due(self.requested_at, self.snapshot.as_ref(), now) {
            self.ask(false);
        }
    }
}

fn hide_groups(snapshot: &mut Snapshot, hidden: &[String]) {
    snapshot.providers.retain_mut(|provider| {
        let had_windows = !provider.windows.is_empty();
        provider.windows.retain(|window| {
            window.group.as_ref().is_none_or(|group| {
                !hidden.contains(&format!("{}:{group}", provider.provider.as_str()))
            })
        });
        !had_windows || !provider.windows.is_empty()
    });
}

fn due(requested_at: Option<Instant>, snapshot: Option<&Snapshot>, now: super::Time) -> bool {
    requested_at.is_none_or(|at| at.elapsed() >= EVERY)
        && snapshot.is_none_or(|s| (now - s.updated_at).to_std().is_ok_and(|age| age >= EVERY))
}

#[derive(Default)]
pub struct View {
    /// `u`: expanded details above the bottom of the sidebar.
    pub open: bool,
    /// `u`: the panel below the graph and tasks; starts from the configuration.
    pub pinned: bool,
    pub hidden_groups: Vec<String>,
    feed: Feed,
    scroll: usize,
    /// Lines that fit, from the last draw.
    height: usize,
    lines: usize,
}

impl View {
    /// `u` cycles hidden, summary and details. Browsing stays live while the summary shows.
    /// While details are open, every key but `?` is the view's; Esc returns to the summary.
    pub fn key(&mut self, key: KeyEvent, can_open: bool) -> bool {
        let key = crate::ui::escape_key(key);
        if can_open && key.code == KeyCode::Char('u') && key.modifiers.is_empty() {
            if self.open {
                self.open = false;
                self.pinned = false;
            } else if self.pinned {
                self.open = true;
                self.scroll = 0;
            } else {
                self.pinned = true;
            }
            return true;
        }
        if !self.open {
            return false;
        }
        match key.code {
            KeyCode::Char('?') => return false,
            KeyCode::Esc => self.open = false,
            KeyCode::Char('r') => self.feed.ask(false),
            KeyCode::Enter if self.feed.needs_keychain() => self.feed.ask(true),
            KeyCode::Char('j') | KeyCode::Down => {
                self.scroll = (self.scroll + 1).min(self.lines.saturating_sub(self.height))
            }
            KeyCode::Char('k') | KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            _ => {}
        }
        true
    }

    /// Called on every pass of the sidebar loop while the view or the panel shows.
    pub fn tick(&mut self) {
        if self.open || self.pinned {
            self.feed.tick(Utc::now(), &self.hidden_groups);
        }
    }

    /// One row of spacing, a heading, then the summary rows.
    pub fn panel_height(&self) -> u16 {
        self.panel_height_at(Utc::now())
    }

    fn panel_height_at(&self, now: super::Time) -> u16 {
        let rows = self
            .feed
            .snapshot
            .as_ref()
            .map_or(1, |s| render::summary(s, now, 1).len().max(1));
        rows as u16 + 2
    }

    /// The pinned quota summary.
    pub fn draw_panel(&self, f: &mut Frame, area: Rect) {
        self.draw_panel_at(f, area, Utc::now());
    }

    fn draw_panel_at(&self, f: &mut Frame, area: Rect, now: super::Time) {
        let inner = area.inner(Margin::new(1, 0));
        let [_, heading, rows] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);
        let title = if self.feed.refreshing() {
            "quota · refreshing…"
        } else {
            "quota"
        };
        f.render_widget(
            Paragraph::new(section_heading(title, usize::from(inner.width))),
            heading,
        );
        let width = usize::from(inner.width).max(1);
        let lines = match (&self.feed.notice, &self.feed.snapshot) {
            (Some(notice), _) => vec![Line::styled(
                truncate(notice, width),
                colour(State::Blocked),
            )],
            (None, Some(snapshot)) => render::summary(snapshot, now, width),
            (None, None) => vec![Line::styled("no quota read yet", OVERLAY)],
        };
        let lines = if lines.is_empty() {
            vec![Line::styled("no plan set up", OVERLAY)]
        } else {
            lines
        };
        f.render_widget(Paragraph::new(lines), rows);
    }

    pub fn draw(&mut self, f: &mut Frame, area: Rect) {
        self.draw_at(f, area, Utc::now());
    }

    fn draw_at(&mut self, f: &mut Frame, area: Rect, now: super::Time) {
        let [body, footer] =
            Layout::vertical([Constraint::Min(3), Constraint::Length(2)]).areas(area);
        let inner = body.inner(Margin::new(1, 0));
        let [_, heading, cards] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);
        f.render_widget(
            Paragraph::new(section_heading(
                &render::title(self.feed.snapshot.as_ref(), self.feed.refreshing()),
                usize::from(inner.width),
            )),
            heading,
        );
        let lines = match &self.feed.snapshot {
            Some(snapshot) => render::cards(snapshot, now, usize::from(cards.width).max(1), true),
            None => vec![Line::styled(" no quota read yet", OVERLAY)],
        };
        self.lines = lines.len();
        self.height = usize::from(cards.height);
        self.scroll = self.scroll.min(self.lines.saturating_sub(self.height));
        f.render_widget(Paragraph::new(lines).scroll((self.scroll as u16, 0)), cards);
        let mut keys = Vec::new();
        if self.feed.needs_keychain() {
            keys.push(("⏎", "allow"));
        }
        keys.extend([("r", "refresh"), ("esc", "back"), ("u", "hide")]);
        if self.lines > self.height {
            keys.push(("j k", "scroll"));
        }
        let status = match &self.feed.notice {
            Some(notice) => Line::styled(
                truncate(&format!(" {notice}"), usize::from(area.width)),
                colour(State::Blocked),
            ),
            None => Line::default(),
        };
        f.render_widget(Paragraph::new(vec![hints(&keys), status]), footer);
    }
}
