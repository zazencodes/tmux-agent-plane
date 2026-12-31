//! Keep windows nobody is looking at the size they will be shown at, so arriving at one resizes
//! nothing.
//!
//! Left to itself, tmux sizes a window only when a client arrives. It splits the change across the
//! panes, so an agent first redraws for a width that is wrong; the sidebar then takes its width
//! back, and tmux's 250 ms pane resize limit delays the real width. Fitting while the window is
//! hidden gives the agent one resize, to its final size, where nobody sees the redraw.
//!
//! Only tmux's default `window-size latest` is touched, and only while every client agrees on the
//! size: with several sizes on screen, nothing says which one a hidden window will be shown at.

use crate::diagnostics::Issue;
use crate::index::WindowView;
use crate::sidebar;
use crate::tmux::{self, Geometry, Size};
use anyhow::Result;

const LATEST: &str = "latest";

#[derive(Default)]
pub struct Fit {
    /// The size at the last tick. Acting only once it repeats means a terminal being dragged
    /// wakes every agent once, when it stops.
    seen: Option<Size>,
    /// The `default-size` this daemon has set.
    default_size: Option<Size>,
    failed: bool,
}

impl Fit {
    pub fn tick(&mut self, views: &[WindowView], geometry: &Geometry) -> Vec<Issue> {
        let failed = std::mem::take(&mut self.failed);
        let target = target(geometry);
        let settled = target.filter(|_| target == self.seen);
        self.seen = target;
        let Some(size) = settled else {
            return Vec::new();
        };
        let mut result = Ok(());
        if self.default_size != Some(size) {
            // New windows in sessions nobody is attached to start at this size, and agents start there.
            let value = format!("{}x{}", size.width, size.height);
            match tmux::run(&["set-option", "-g", "default-size", &value]) {
                Ok(_) => self.default_size = Some(size),
                Err(error) => result = Err(error),
            }
        }
        for command in window_commands(size, views, geometry) {
            let command: Vec<_> = command.iter().map(String::as_str).collect();
            if let Err(error) = tmux::run(&command) {
                result = result.and(Err(error));
            }
        }
        self.settle(failed, result)
    }

    /// A window can close after the snapshot. The next tick retries on a fresh one, so only a
    /// second failure in a row is a fault, and it stays one until a tick succeeds.
    fn settle(&mut self, failed: bool, result: Result<()>) -> Vec<Issue> {
        let Err(error) = result else {
            return Vec::new();
        };
        self.failed = true;
        if failed {
            vec![Issue::new("fit", error)]
        } else {
            Vec::new()
        }
    }
}

/// The size a hidden window will be shown at, read from the windows on screen so it already
/// accounts for each session's status lines.
fn target(geometry: &Geometry) -> Option<Size> {
    let first = geometry.clients.first()?;
    geometry
        .clients
        .iter()
        .all(|client| client.size == first.size && client.sizing == LATEST)
        .then_some(first.size)
}

/// One tmux command per window, so each goes straight to its final layout and its panes get one
/// resize, however many windows are stale. tmux refuses a single command that is too long.
/// `resize-window` pins the window to manual sizing; unsetting that hands it back to tmux.
/// `resize-pane` would unzoom a zoomed window, so those wait for tmux to size them on arrival.
fn window_commands(size: Size, views: &[WindowView], geometry: &Geometry) -> Vec<Vec<String>> {
    views
        .iter()
        .filter(|view| !view.viewed)
        .filter(|view| {
            geometry.windows.iter().any(|window| {
                window.id == view.id
                    && window.size != size
                    && window.sizing == LATEST
                    && !window.zoomed
            })
        })
        .map(|view| {
            let mut steps = vec![args(&[
                "resize-window",
                "-t",
                &view.id,
                "-x",
                &size.width.to_string(),
                "-y",
                &size.height.to_string(),
            ])];
            if let Some(pane) = &view.sidebar {
                steps.push(args(&["resize-pane", "-t", pane, "-x", sidebar::WIDTH]));
            }
            steps.push(args(&["set-option", "-wu", "-t", &view.id, "window-size"]));
            steps.join(&";".to_string())
        })
        .collect()
}

fn args(args: &[&str]) -> Vec<String> {
    args.iter().map(ToString::to_string).collect()
}
