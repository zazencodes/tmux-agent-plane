//! Read account, quota and model metadata through the Codex app-server.

use super::fetch::{find_on_path, stop, time};
use super::{Failure, FailureKind, Outcome, Reading, Role, Time, Window};
use chrono::Utc;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const START_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(8);
const LOGIN_REMEDY: &str = "run `codex login`";

pub fn fetch() -> Outcome {
    with_server(converse)
}

pub fn models() -> anyhow::Result<Vec<Value>> {
    with_server(|rpc| {
        let mut models = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let page = rpc
                .call("model/list", json!({"cursor": cursor}), CALL_TIMEOUT)
                .map_err(|e| e.failure("reading Codex models", false))?;
            models.extend(
                page["data"]
                    .as_array()
                    .ok_or_else(|| Failure::definitive("invalid Codex model list", None))?
                    .iter()
                    .cloned(),
            );
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                return Ok(models);
            }
        }
    })
    .map_err(|e| anyhow::anyhow!(e.error))
}

fn with_server<T>(query: impl FnOnce(&mut Rpc) -> Result<T, Failure>) -> Result<T, Failure> {
    let Some(binary) = find_on_path("codex") else {
        return Err(Failure::new(
            FailureKind::NotSetUp,
            "codex not found on the daemon's PATH",
            Some("install Codex"),
        ));
    };
    let mut child = super::fetch::group(&mut Command::new(binary))
        .args(["-s", "read-only", "-a", "never", "app-server"])
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Failure::definitive(format!("starting codex app-server: {e}"), None))?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            // Responses only: a server request has a method, and may reuse one of our ids.
            if let Ok(message) = serde_json::from_str::<Value>(&line)
                && message.get("method").is_none()
                && let Some(id) = message.get("id").and_then(Value::as_u64)
                && sender.send((id, message)).is_err()
            {
                break;
            }
        }
    });
    let mut rpc = Rpc {
        stdin: Some(stdin),
        responses: receiver,
        next: 1,
    };
    let outcome = rpc.call(
        "initialize",
        json!({"clientInfo": {"name": "tmux-agent-plane", "version": env!("CARGO_PKG_VERSION")}}),
        START_TIMEOUT,
    )
    .map_err(|e| e.failure("codex app-server did not start", false)).and_then(|_| query(&mut rpc));
    // Closing stdin asks the server to exit; stop makes sure it does.
    rpc.stdin = None;
    stop(&mut child);
    outcome
}

fn converse(rpc: &mut Rpc) -> Outcome {
    let account = rpc.call("account/read", json!({}), CALL_TIMEOUT).ok();
    if let Some(failure) = signed_out(account.as_ref()) {
        return Err(failure);
    }
    let chatgpt = account
        .as_ref()
        .and_then(|a| a.pointer("/account/type"))
        .and_then(Value::as_str)
        == Some("chatgpt");
    let limits = rpc
        .call("account/rateLimits/read", json!({}), CALL_TIMEOUT)
        .map_err(|e| e.failure("reading rate limits", chatgpt))?;
    parse(account.as_ref(), &limits, Utc::now())
}

enum RpcError {
    TimedOut,
    Closed,
    Error(String),
}

impl RpcError {
    /// An error answer is transient only while the account is known to have plan limits.
    fn failure(self, doing: &str, chatgpt: bool) -> Failure {
        match self {
            RpcError::TimedOut => Failure::transient(format!("{doing}: timed out")),
            RpcError::Closed => Failure::transient(format!("{doing}: codex app-server exited")),
            RpcError::Error(message) if chatgpt => {
                Failure::transient(format!("{doing}: {message}"))
            }
            RpcError::Error(message) => Failure::definitive(format!("{doing}: {message}"), None),
        }
    }
}

struct Rpc {
    stdin: Option<ChildStdin>,
    responses: Receiver<(u64, Value)>,
    next: u64,
}

impl Rpc {
    fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, RpcError> {
        let id = self.next;
        self.next += 1;
        let stdin = self.stdin.as_mut().ok_or(RpcError::Closed)?;
        let request = json!({"id": id, "method": method, "params": params});
        writeln!(stdin, "{request}")
            .and_then(|()| stdin.flush())
            .map_err(|_| RpcError::Closed)?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.responses.recv_timeout(left) {
                Ok((got, message)) if got == id => {
                    if let Some(error) = message.get("error") {
                        let text = error
                            .get("message")
                            .and_then(Value::as_str)
                            .map_or_else(|| error.to_string(), str::to_string);
                        return Err(RpcError::Error(text));
                    }
                    return Ok(message.get("result").cloned().unwrap_or(Value::Null));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Err(RpcError::TimedOut),
                Err(RecvTimeoutError::Disconnected) => return Err(RpcError::Closed),
            }
        }
    }
}

/// `account: null` is signed out; a login other than ChatGPT has no plan limits.
fn signed_out(account: Option<&Value>) -> Option<Failure> {
    let account = account?.as_object()?.get("account")?;
    if account.is_null() {
        return Some(Failure::definitive("not logged in", Some(LOGIN_REMEDY)));
    }
    match account.get("type").and_then(Value::as_str) {
        Some("chatgpt") | None => None,
        Some(other) => Some(Failure::definitive(
            format!("logged in with {other}: no plan limits"),
            Some("log in to Codex with ChatGPT"),
        )),
    }
}

pub fn parse(account: Option<&Value>, limits: &Value, now: Time) -> Outcome {
    let container = ["rateLimits", "rate_limits", "rate_limit"]
        .iter()
        .find_map(|key| limits.get(*key).filter(|v| v.is_object()))
        .unwrap_or(limits);
    let mut windows: Vec<Window> = [
        (["primary_window", "primary"], ("five_hour", "5h")),
        (["secondary_window", "secondary"], ("weekly", "week")),
    ]
    .iter()
    .filter_map(|(keys, fallback)| {
        let raw = keys
            .iter()
            .find_map(|k| container.get(*k).filter(|v| v.is_object()))?;
        window(raw, *fallback, now)
    })
    .collect();
    if windows.is_empty() {
        return Err(Failure::definitive("Codex reported no rate limits", None));
    }
    let mut seen = std::collections::HashMap::<String, u32>::new();
    for window in &mut windows {
        let count = seen.entry(window.id.clone()).or_default();
        *count += 1;
        if *count > 1 {
            window.id = format!("{}_{count}", window.id);
        }
    }
    let plan = [
        account.and_then(|a| a.get("account")),
        account,
        Some(container),
        Some(limits),
    ]
    .into_iter()
    .flatten()
    .find_map(|v| text(v, &["planType", "plan_type"]));
    Ok(Reading { plan, windows })
}

fn number(value: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| match value.get(*k)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

fn text(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| value.get(*k)?.as_str().filter(|s| !s.is_empty()))
        .map(str::to_string)
}

/// 18000 s is the 5h window and 604800 s the week; any other duration is named in hours. Without
/// a duration the window keeps its slot's name and no duration is invented.
fn window(raw: &Value, (fallback_id, fallback_label): (&str, &str), now: Time) -> Option<Window> {
    let used = number(raw, &["used_percent", "usedPercent"])?;
    let seconds = number(raw, &["limit_window_seconds"])
        .or_else(|| number(raw, &["windowDurationMins", "window_minutes"]).map(|m| m * 60.0))
        .filter(|s| *s > 0.0)
        .map(|s| s as u64);
    let resets_at = ["reset_at", "resets_at", "resetsAt"]
        .iter()
        .find_map(|k| raw.get(*k).and_then(time))
        .or_else(|| {
            number(raw, &["reset_after_seconds"])
                .filter(|s| *s >= 0.0)
                .map(|s| now + chrono::Duration::seconds(s as i64))
        });
    let (id, label) = match seconds {
        None => (fallback_id.to_string(), fallback_label.to_string()),
        Some(18_000) => ("five_hour".into(), "5h".into()),
        Some(604_800) => ("weekly".into(), "week".into()),
        Some(other) => {
            let hours = other as f64 / 3600.0;
            let hours = if hours.fract() == 0.0 {
                format!("{hours:.0}h")
            } else {
                format!("{}h", (hours * 100.0).round() / 100.0)
            };
            (format!("window:{hours}"), hours)
        }
    };
    Some(Window {
        id,
        label,
        group: None,
        role: Role::Bound,
        percent_used: Some(used.clamp(0.0, 100.0)),
        resets_at,
        starts_at: None,
        window_seconds: seconds,
    })
}
