//! The shortcut list: a few short sections, one line per key, paged on short terminals. Keys
//! that only matter mid-action (confirming, editing text) show in the footer at that moment.
//! Every closing key is consumed.
use crate::quota::render::YELLOW;
use crate::ui::{LAVENDER, OVERLAY, SUBTEXT, TEXT};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Key column width; actions take the rest of a 38-column sidebar.
const KEYS: usize = 12;

/// Keep labels as individual whitespace-separated keys, so coverage can check them.
const SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Move",
        &[
            ("j k ↑ ↓", "Select and preview"),
            ("gg home G", "First / last agent"),
            ("C-u C-d", "Half a page up / down"),
            ("pgup pgdn", "Half a page up / down"),
            ("{ }", "Project tops and bottoms"),
            ("enter l →", "Go to the selected row"),
            ("w", "Workspaces: switch, new"),
        ],
    ),
    (
        "Find",
        &[
            ("/ n N", "Search; next / previous"),
            ("f", "Filter by text"),
            ("d", "Filter by state"),
            ("m", "Orchestrators only"),
            ("esc", "Clear or cancel"),
        ],
    ),
    (
        "Act",
        &[
            ("c", "New agent in this project"),
            ("r", "Rename agent"),
            ("e", "Rename project"),
            ("v", "Move agent to a project"),
            ("x", "Kill agent or stop task"),
            ("R", "Restart task"),
            ("z", "Clean up workspace"),
            ("tab", "Picker: type to agent"),
        ],
    ),
    (
        "Show",
        &[
            ("p", "Graph: who spawned whom"),
            ("t", "Background tasks"),
            ("u", "Sidebar: cycle quota"),
            ("b", "Agents to restore"),
            ("h", "Recently closed sessions"),
            ("o", "Configure"),
            ("q", "Close (sidebar: keys on)"),
        ],
    ),
];

/// The plugin's global bindings, as tmux has them now: (option, what it does).
const GLOBAL: [(&str, &str); 4] = [
    ("previous", "Previous agent"),
    ("next", "Next agent"),
    ("sidebar-in", "Into the sidebar"),
    ("sidebar-out", "Out to the selected agent"),
];

#[derive(Default)]
pub struct Help {
    pub open: bool,
    lines: Vec<Line<'static>>,
    start: usize,
    next: usize,
}

impl Help {
    pub fn key(&mut self, key: KeyEvent, can_open: bool) -> bool {
        if self.open {
            self.open = false;
            return true;
        }
        if can_open && key.code == KeyCode::Char('?') {
            self.open = true;
            self.lines = lines(global_keys());
            self.start = self.next;
            return true;
        }
        false
    }

    fn page(&mut self, height: u16) -> std::ops::Range<usize> {
        let (title, footer) = chrome(height);
        let count = usize::from(height.saturating_sub(title + footer).max(1));
        let start = self.start.min(self.lines.len());
        let end = (start + count).min(self.lines.len());
        self.next = if end == self.lines.len() { 0 } else { end };
        start..end
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let height = area.height;
        let page = self.page(height);
        let paged = page.start > 0 || self.next != 0;
        let (title_height, footer_height) = chrome(height);
        let [title, body, footer] = Layout::vertical([
            Constraint::Length(title_height),
            Constraint::Min(0),
            Constraint::Length(footer_height),
        ])
        .areas(area);
        let mut heading = vec![Span::styled(
            "Keyboard shortcuts",
            Style::default().fg(TEXT).bold(),
        )];
        if paged {
            heading.push(Span::styled(
                format!("  {}–{}/{}", page.start + 1, page.end, self.lines.len()),
                OVERLAY,
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(heading)), title);
        frame.render_widget(Paragraph::new(self.lines[page].to_vec()), body);
        let close = if self.next == 0 {
            "Any key closes"
        } else {
            "Any key closes; ? for more"
        };
        let mut lines = vec![Line::styled(close, SUBTEXT)];
        if footer.height > 1 {
            lines.insert(0, Line::default());
        }
        frame.render_widget(Paragraph::new(lines), footer);
    }
}

/// Rows for the title and the footer, each with a blank line to the list when there is room.
/// On tiny terminals at least one line of the list stays, even when no title fits.
fn chrome(height: u16) -> (u16, u16) {
    match height {
        6.. => (2, 2),
        4..=5 => (1, 2),
        2..=3 => (0, 1),
        _ => (0, 0),
    }
}

/// The plugin's global keys as tmux has them bound now.
#[derive(Default)]
struct Global {
    /// (keys, what they do), for each action with keys bound.
    keys: Vec<(String, &'static str)>,
    off: bool,
    toggle: Option<String>,
}

/// `@agent-plane-bound-<name>-key` for each global action, `@agent-plane-keys` and the toggle,
/// or why tmux could not say.
fn global_keys() -> Result<Global, String> {
    let options = crate::tmux::run(&["show-options", "-g"]).map_err(|e| format!("{e:#}"))?;
    let value = |name: &str| {
        let prefix = format!("{name} ");
        options.lines().find_map(|line| {
            let value = line.strip_prefix(&prefix)?.trim_matches('"');
            Some(value.to_string())
        })
    };
    Ok(Global {
        keys: GLOBAL
            .iter()
            .filter_map(|(name, action)| {
                Some((value(&format!("@agent-plane-bound-{name}-key"))?, *action))
            })
            .filter(|(keys, _)| !keys.is_empty())
            .collect(),
        off: value("@agent-plane-keys").as_deref() == Some("off"),
        toggle: value("@agent-plane-bound-keys-toggle-key"),
    })
}

/// The plugin's tmux keys first, then the sections, a blank line apart.
fn lines(global: Result<Global, String>) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    match global {
        Ok(global) if global.keys.is_empty() => {}
        Ok(global) => {
            let mut title = vec![Span::styled(
                "Anywhere in tmux",
                Style::default().fg(LAVENDER).bold(),
            )];
            if global.off {
                title.push(Span::styled("  off", Style::default().fg(YELLOW).bold()));
            }
            lines.push(Line::from(title));
            lines.extend(global.keys.iter().map(|(key, action)| entry(key, action)));
            if let Some(toggle) = &global.toggle {
                let action = if global.off {
                    "Enable global shortcuts"
                } else {
                    "Suspend global shortcuts"
                };
                lines.push(entry(&format!("prefix {toggle}"), action));
            }
            lines.push(Line::default());
        }
        Err(error) => {
            lines.push(heading("Anywhere in tmux"));
            lines.push(Line::styled(error, OVERLAY));
            lines.push(Line::default());
        }
    }
    for (i, (title, keys)) in SECTIONS.iter().enumerate() {
        if i > 0 {
            lines.push(Line::default());
        }
        lines.push(heading(title));
        lines.extend(keys.iter().map(|(key, action)| entry(key, action)));
    }
    lines
}

fn heading(title: &str) -> Line<'static> {
    Line::styled(title.to_string(), Style::default().fg(LAVENDER).bold())
}

fn entry(key: &str, action: &str) -> Line<'static> {
    let pad = KEYS.saturating_sub(key.chars().count()).max(1);
    Line::from(vec![
        Span::styled(format!("{key}{}", " ".repeat(pad)), SUBTEXT),
        Span::styled(action.to_string(), TEXT),
    ])
}
