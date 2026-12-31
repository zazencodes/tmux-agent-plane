//! Devin: the CLI's own SeatManagement status read, using the session token it stores in
//! credentials.toml. The token goes only to the API server named beside it, never to a log.

use super::fetch::{http_status, transport};
use super::http::{Http, Method, Request};
use super::{Failure, FailureKind, Outcome, Reading, Role, Time, Window};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use std::path::PathBuf;

const PATH: &str = "/exa.seat_management_pb.SeatManagementService/GetUserStatus";
const LIMIT: u64 = 256 * 1024;
const DAY: u64 = 86_400;
const WEEK: u64 = 604_800;
const LOGIN_REMEDY: &str = "run `devin auth login`";

struct Credentials {
    api_key: String,
    api_server: String,
}

pub fn fetch(http: &dyn Http) -> Outcome {
    let credentials = credentials()?;
    fetch_with(http, &credentials)
}

fn credentials_path() -> Result<PathBuf, Failure> {
    let base = match std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(
            std::env::var_os("HOME").ok_or_else(|| Failure::definitive("HOME is not set", None))?,
        )
        .join(".local/share"),
    };
    Ok(base.join("devin/credentials.toml"))
}

fn credentials() -> Result<Credentials, Failure> {
    let path = credentials_path()?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::new(
                FailureKind::NotSetUp,
                "not logged in",
                Some(LOGIN_REMEDY),
            ));
        }
        Err(e) => {
            return Err(Failure::definitive(
                format!("reading {}: {e}", path.display()),
                None,
            ));
        }
    };
    parse_credentials(&text)
}

/// The credentials file is small and written by the CLI as `key = "value"`. Errors never quote
/// it: the API key is a session credential.
fn parse_credentials(text: &str) -> Result<Credentials, Failure> {
    let mut api_key = None;
    let mut api_server = None;
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !matches!(name, "windsurf_api_key" | "api_server_url") {
            continue;
        }
        let value = serde_json::from_str::<String>(value.trim())
            .ok()
            .filter(|value| !value.is_empty());
        let Some(value) = value else {
            return Err(Failure::definitive(
                "Devin credentials.toml is malformed",
                Some(LOGIN_REMEDY),
            ));
        };
        match name {
            "windsurf_api_key" => api_key = Some(value),
            "api_server_url" => api_server = Some(value),
            _ => {}
        }
    }
    match (api_key, api_server) {
        (Some(api_key), Some(api_server)) => Ok(Credentials {
            api_key,
            api_server,
        }),
        _ => Err(Failure::new(
            FailureKind::NotSetUp,
            "not logged in",
            Some(LOGIN_REMEDY),
        )),
    }
}

fn fetch_with(http: &dyn Http, credentials: &Credentials) -> Outcome {
    let url = format!("{}{PATH}", credentials.api_server.trim_end_matches('/'));
    let version = env!("CARGO_PKG_VERSION");
    let body = serde_json::to_vec(&json!({
        "metadata": {
            "ideName": "tmux-agent-plane",
            "ideVersion": version,
            "apiKey": credentials.api_key.as_str(),
            "extensionName": "tmux-agent-plane",
            "extensionVersion": version,
            "locale": "en",
        }
    }))
    .expect("serializing Devin quota request");
    let response = http
        .send(Request {
            method: Method::Post,
            url: &url,
            headers: vec![
                ("content-type", "application/json".into()),
                ("connect-protocol-version", "1".into()),
                ("accept", "application/json".into()),
            ],
            body: &body,
            limit: LIMIT,
        })
        .map_err(transport)?;
    match response.status {
        200..=299 => parse(&response.body),
        401 | 403 => Err(Failure::definitive("login expired", Some(LOGIN_REMEDY))),
        status => Err(http_status(status)),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn integer_time(value: Option<&Value>) -> Option<Time> {
    let seconds = number(value)? as i64;
    if seconds <= 0 {
        return None;
    }
    Utc.timestamp_opt(seconds, 0).single()
}

fn bool_at(value: &Value, pointer: &str) -> bool {
    value.pointer(pointer).and_then(Value::as_bool) == Some(true)
}

/// Connect's JSON projection names protobuf fields in camelCase. Quota percentages arrive as
/// percentages remaining; Window stores percentages used. `hideDailyQuota` is how Max says it
/// has no daily cap even though the response still carries a nominal full daily window.
fn parse(body: &[u8]) -> Outcome {
    let malformed = || Failure::definitive("unexpected response from Devin", None);
    let root: Value = serde_json::from_slice(body).map_err(|_| malformed())?;
    let status = root
        .pointer("/userStatus/planStatus")
        .filter(|value| value.is_object())
        .ok_or_else(malformed)?;
    let plan_info = root.get("planInfo").filter(|value| value.is_object());
    let hide_daily = plan_info.is_some_and(|info| bool_at(info, "/hideDailyQuota"));
    let hide_weekly = plan_info.is_some_and(|info| bool_at(info, "/hideWeeklyQuota"));
    let quota = |id: &str, label: &str, remaining: &str, reset: &str, seconds: u64| {
        let remaining = number(status.get(remaining))?.clamp(0.0, 100.0);
        Some(Window {
            id: id.into(),
            label: label.into(),
            group: None,
            role: Role::Bound,
            percent_used: Some(100.0 - remaining),
            resets_at: integer_time(status.get(reset)),
            starts_at: None,
            window_seconds: Some(seconds),
        })
    };
    let mut windows = Vec::new();
    if !hide_daily {
        windows.extend(quota(
            "daily",
            "day",
            "dailyQuotaRemainingPercent",
            "dailyQuotaResetAtUnix",
            DAY,
        ));
    }
    if !hide_weekly {
        windows.extend(quota(
            "weekly",
            "week",
            "weeklyQuotaRemainingPercent",
            "weeklyQuotaResetAtUnix",
            WEEK,
        ));
    }
    if windows.is_empty() {
        return Err(Failure::definitive("Devin returned no quota windows", None));
    }
    let plan = plan_info
        .and_then(|info| info.get("planName"))
        .and_then(Value::as_str)
        .filter(|plan| !plan.is_empty())
        .map(str::to_string);
    Ok(Reading { plan, windows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::http::fake::{Fake, response};
    use serde_json::json;

    #[test]
    fn max_omits_the_hidden_daily_window() {
        let body = serde_json::to_vec(&json!({
            "userStatus": {"planStatus": {
                "dailyQuotaRemainingPercent": 100,
                "weeklyQuotaRemainingPercent": 90,
                "dailyQuotaResetAtUnix": "1798790400",
                "weeklyQuotaResetAtUnix": "1798963200"
            }},
            "planInfo": {"planName": "Max", "hideDailyQuota": true}
        }))
        .unwrap();
        let reading = parse(&body).unwrap();
        assert_eq!(reading.plan.as_deref(), Some("Max"));
        assert_eq!(reading.windows.len(), 1);
        assert_eq!(reading.windows[0].id, "weekly");
        assert_eq!(reading.windows[0].percent_used, Some(10.0));
        assert_eq!(
            reading.windows[0].resets_at,
            Some(Utc.timestamp_opt(1_798_963_200, 0).unwrap())
        );
    }

    #[test]
    fn the_read_is_connect_json_and_the_token_is_not_in_errors() {
        let http = Fake::with(vec![response(401, br#"{"code":"unauthenticated"}"#)]);
        let credentials = Credentials {
            api_key: "devin-session-token$secret".into(),
            api_server: "https://server.codeium.com".into(),
        };
        let failure = fetch_with(&http, &credentials).unwrap_err();
        assert!(!failure.error.contains("secret"));
        let (url, headers) = &http.asked.lock().unwrap()[0];
        assert_eq!(
            url,
            "https://server.codeium.com/exa.seat_management_pb.SeatManagementService/GetUserStatus"
        );
        assert!(
            headers
                .iter()
                .any(|(name, _)| *name == "connect-protocol-version")
        );
    }
}
