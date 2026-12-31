//! Persistent daemon diagnostics and explicit partial batch results.
use crate::index;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub component: String,
    pub message: String,
}

impl Issue {
    pub fn new(component: impl Into<String>, error: anyhow::Error) -> Self {
        Self {
            component: component.into(),
            message: format!("{error:#}"),
        }
    }

    /// A finished background job is a brief notice, not an ongoing tracking failure.
    /// Its full diagnostic stays in daemon.log after the status bar clears.
    pub fn recent(self, occurred_at: u64, now: u64) -> Option<Self> {
        (now.saturating_sub(occurred_at) < 60_000).then_some(self)
    }
}

/// Successful values and scoped failures from the same operation.
#[derive(Default)]
pub struct Batch<T> {
    pub values: Vec<T>,
    pub issues: Vec<Issue>,
}

pub fn log_path() -> Result<PathBuf> {
    Ok(index::state_dir()?.join("daemon.log"))
}

pub fn record(component: &str, message: &str) -> Result<()> {
    append(&log_path()?, component, message)
}

fn append(path: &Path, component: &str, message: &str) -> Result<()> {
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening daemon log {}", path.display()))?;
    // Keep each record on one line, including errors originating in subprocess stderr.
    writeln!(
        log,
        "{} [{component}] {}",
        index::now_ms(),
        message.replace('\n', "\\n")
    )
    .with_context(|| format!("writing daemon log {}", path.display()))?;
    log.flush()
        .with_context(|| format!("flushing daemon log {}", path.display()))
}

#[derive(Default)]
pub struct Active {
    issues: BTreeMap<String, BTreeSet<String>>,
}

impl Active {
    /// Log changes once. Unchanged faults remain in the status on every tick.
    pub fn update(&mut self, issues: &[Issue]) -> Result<Vec<String>> {
        self.update_with(issues, record)
    }

    fn update_with(
        &mut self,
        issues: &[Issue],
        mut write: impl FnMut(&str, &str) -> Result<()>,
    ) -> Result<Vec<String>> {
        let mut current: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for issue in issues {
            current
                .entry(issue.component.clone())
                .or_default()
                .insert(issue.message.clone());
        }
        let mut messages = Vec::new();
        for (component, errors) in &current {
            for error in errors {
                if self
                    .issues
                    .get(component)
                    .is_none_or(|previous| !previous.contains(error))
                {
                    write(component, &format!("ERROR: {error}"))?;
                    messages.push(format!("{component}: {error}"));
                }
            }
        }
        for component in self.issues.keys() {
            if !current.contains_key(component) {
                write(component, "recovered")?;
                messages.push(format!("{component}: recovered"));
            }
        }
        self.issues = current;
        Ok(messages)
    }

    pub fn status(&self) -> String {
        if self.issues.is_empty() {
            String::new()
        } else {
            format!(
                "#[fg=#f38ba8]⚠ degraded: {}#[default] ",
                self.issues.keys().cloned().collect::<Vec<_>>().join(", ")
            )
        }
    }
}
