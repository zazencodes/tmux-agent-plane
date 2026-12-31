//! Cards for the quota view and the `quota` command, and the JSON report. Percentages are what
//! is left, like quota-axi's view: green from 50, yellow from 20, red below.

use super::pace::{self, Runway};
use super::{Provider, Snapshot, Status, Time, Window, live};
use crate::ui::{OVERLAY, SUBTEXT, SURFACE2, TEXT, truncate};
use chrono::Local;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde::Serialize;

pub const GREEN: Color = Color::Rgb(0xa6, 0xe3, 0xa1);
pub const YELLOW: Color = Color::Rgb(0xf9, 0xe2, 0xaf);
pub const RED: Color = Color::Rgb(0xf3, 0x8b, 0xa8);
/// Row label column, before the bar.
const LABEL: usize = 7;
/// Countdown column, after the percent.
const COUNTDOWN: usize = 6;

pub fn health(remaining: f64) -> Color {
    if remaining >= 50.0 {
        GREEN
    } else if remaining >= 20.0 {
        YELLOW
    } else {
        RED
    }
}

/// `quota · 14:02 · refreshing…`
pub fn title(snapshot: Option<&Snapshot>, refreshing: bool) -> String {
    let mut parts = vec!["quota".to_string()];
    if let Some(snapshot) = snapshot {
        parts.push(
            snapshot
                .updated_at
                .with_timezone(&Local)
                .format("%H:%M")
                .to_string(),
        );
    }
    if refreshing {
        parts.push("refreshing…".into());
    }
    parts.join(" · ")
}

/// Two units, no space: `4d21h`, `4h38m`, `12m`, `<1m`, `now`.
pub fn countdown(seconds: i64) -> String {
    if seconds <= 0 {
        return "now".into();
    }
    let (days, hours, minutes) = (
        seconds / 86_400,
        seconds % 86_400 / 3600,
        seconds % 3600 / 60,
    );
    if days > 0 {
        let both = format!("{days}d{hours}h");
        if both.len() <= COUNTDOWN {
            both
        } else {
            format!("{days}d")
        }
    } else if hours > 0 {
        format!("{hours}h{minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        "<1m".into()
    }
}

fn until(at: Time, now: Time) -> String {
    countdown((at - now).num_seconds())
}

/// Fill is what is left at half-cell resolution; `┃` marks where linear use would be now (time
/// left in the cycle), and is left out when the pace is unknown.
pub fn bar(remaining: Option<f64>, marker: Option<f64>, width: usize) -> Vec<Span<'static>> {
    let fill = remaining.map_or(Style::default().fg(SURFACE2), |r| {
        Style::default().fg(health(r))
    });
    let mut halves = 0usize;
    if let Some(remaining) = remaining {
        let pct = remaining.clamp(0.0, 100.0);
        halves = (pct / 100.0 * width as f64 * 2.0).round() as usize;
        if pct > 0.0 && halves == 0 {
            halves = 1;
        }
        if pct < 100.0 && halves == width * 2 {
            halves = width * 2 - 1;
        }
    }
    let mut cells: Vec<(char, Style)> = (0..width)
        .map(|cell| match halves.saturating_sub(cell * 2).min(2) {
            2 => ('━', fill),
            1 => ('╸', fill),
            _ => ('─', Style::default().fg(SURFACE2)),
        })
        .collect();
    if let Some(marker) = marker.filter(|m| m.is_finite())
        && width > 0
    {
        let cell = ((marker / 100.0 * width as f64).round().max(0.0) as usize).min(width - 1);
        cells[cell] = ('┃', Style::default().fg(TEXT).add_modifier(Modifier::BOLD));
    }
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (glyph, style) in cells {
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push(glyph),
            _ => spans.push(Span::styled(glyph.to_string(), style)),
        }
    }
    spans
}

fn verdict(runway: Runway, now: Time) -> Vec<Span<'static>> {
    match runway {
        Runway::OnPace => vec![
            Span::styled("on pace ", OVERLAY),
            Span::styled("✓", Style::default().fg(GREEN).bold()),
        ],
        Runway::ExhaustedNow => vec![Span::styled(
            "✗ exhausted now",
            Style::default().fg(RED).bold(),
        )],
        Runway::EmptyAt(at) => vec![Span::styled(
            format!("empty in {}", until(at, now)),
            Style::default().fg(YELLOW).bold(),
        )],
        Runway::Unknown => vec![Span::styled("runway unknown", OVERLAY)],
    }
}

fn width_of(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|s| s.content.chars().count()).sum()
}

/// `left` and `right` on one line, `right` flush with `width`. The left side gives way.
fn spread(mut left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let room = width.saturating_sub(width_of(&right) + 1);
    while width_of(&left) > room {
        let over = width_of(&left) - room;
        let Some(last) = left.last_mut() else { break };
        let chars = last.content.chars().count();
        if chars <= over {
            left.pop();
        } else {
            last.content = truncate(&last.content, chars - over).into();
        }
    }
    if right.is_empty() {
        return Line::from(left);
    }
    let gap = width.saturating_sub(width_of(&left) + width_of(&right));
    left.push(Span::raw(" ".repeat(gap)));
    left.extend(right);
    Line::from(left)
}

fn text_line(text: String, style: impl Into<Style>, width: usize) -> Line<'static> {
    Line::styled(truncate(&text, width), style)
}

/// Windows grouped as the provider reported them, keeping their order.
fn groups<'a>(windows: &[&'a Window]) -> Vec<(Option<&'a str>, Vec<&'a Window>)> {
    let mut groups: Vec<(Option<&str>, Vec<&Window>)> = Vec::new();
    for window in windows {
        let key = window.group.as_deref();
        match groups.iter_mut().find(|(g, _)| *g == key) {
            Some((_, members)) => members.push(window),
            None => groups.push((key, vec![window])),
        }
    }
    groups
}

/// Every quota window uses the same label, bar, percent and reset columns.
fn window_lines(windows: &[&Window], now: Time, stale: bool, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let row_bar = width
        .saturating_sub(2 + LABEL + 1 + 1 + 4 + 1 + COUNTDOWN)
        .max(3);
    for window in windows {
        let remaining = window.remaining();
        let marker = if !stale
            && window.percent_used == Some(0.0)
            && window.resets_at.is_none()
            && window.window_seconds.is_some_and(|seconds| seconds > 0)
        {
            Some(100.0)
        } else {
            pace::pace(window, now, stale).map(|p| p.time_remaining_percent)
        };
        let label = match (window.role, window.window_seconds) {
            (super::Role::Model, _) => &window.label,
            (_, Some(18_000)) => "5h",
            (_, Some(604_800)) => "week",
            _ => &window.label,
        };
        let mut row = vec![Span::styled(
            format!("  {:<LABEL$} ", truncate(label, LABEL)),
            SUBTEXT,
        )];
        row.extend(bar(remaining, marker, row_bar));
        row.push(match remaining {
            Some(r) => Span::styled(
                format!(" {:>4}", format!("{r:.0}%")),
                Style::default().fg(health(r)),
            ),
            None => Span::styled(format!(" {:>4}", "?"), OVERLAY),
        });
        row.push(Span::styled(
            format!(
                " {:<COUNTDOWN$}",
                window.resets_at.map_or(String::new(), |at| until(at, now))
            ),
            OVERLAY,
        ));
        lines.push(Line::from(row));
    }
    lines
}

/// One provider's card. `in_view` words the Keychain remedy for the sidebar view's Enter key.
pub fn card(provider: &Provider, now: Time, width: usize, in_view: bool) -> Vec<Line<'static>> {
    let name = format!("{:<6}", provider.provider.as_str());
    let failed = |icon_style: Style, message: &str, remedy: Option<&str>| {
        let mut lines = vec![spread(
            vec![
                Span::styled("○ ", icon_style),
                Span::styled(format!("{name} "), Style::default().fg(TEXT).bold()),
                Span::styled(message.to_string(), icon_style),
            ],
            vec![],
            width,
        )];
        if let Some(remedy) = remedy {
            lines.push(text_line(format!("  {remedy}"), OVERLAY, width));
        }
        lines
    };
    let error = provider.error.as_deref().unwrap_or("failed");
    match provider.status {
        Status::NotSetUp => {
            return failed(
                Style::default().fg(OVERLAY),
                "not set up",
                provider.remedy.as_deref(),
            );
        }
        Status::NeedsKeychain => {
            let remedy = if in_view {
                Some("enter allows")
            } else {
                provider.remedy.as_deref()
            };
            let mut lines = failed(Style::default().fg(YELLOW), "needs Keychain access", remedy);
            if error != "needs Keychain access" {
                lines.insert(1, text_line(format!("  {error}"), OVERLAY, width));
            }
            return lines;
        }
        Status::Failed => {
            return failed(Style::default().fg(RED), error, provider.remedy.as_deref());
        }
        Status::Ok | Status::Stale => {}
    }
    let (windows, dropped) = live(provider, now);
    let stale = provider.status == Status::Stale || dropped;
    let groups = groups(&windows);
    let single = matches!(groups.as_slice(), [(None | Some("gemini"), _)]);
    let icon = if stale {
        Span::styled("◐ ", Style::default().fg(YELLOW))
    } else {
        Span::styled("● ", Style::default().fg(GREEN))
    };
    let left = vec![
        icon,
        Span::styled(format!("{name} "), Style::default().fg(TEXT).bold()),
        Span::styled(provider.plan.clone().unwrap_or_default(), SUBTEXT),
    ];
    let headlines: Vec<_> = groups
        .iter()
        .map(|(_, members)| pace::headline(members, now, stale))
        .collect();
    let right = if stale {
        vec![Span::styled("stale", Style::default().fg(YELLOW))]
    } else if single {
        verdict(headlines[0].runway, now)
    } else {
        vec![]
    };
    let mut lines = vec![spread(left, right, width)];
    if stale {
        let age = provider
            .fetched_at
            .filter(|at| *at <= now)
            .map_or("unknown".into(), |at| until(now, at).replace("now", "<1m"));
        let why = match &provider.error {
            Some(error) => format!("  {error} · read {age} ago"),
            None => format!("  a window reset since · read {age} ago"),
        };
        lines.push(text_line(why, OVERLAY, width));
    }
    if windows.is_empty() {
        lines.push(text_line(
            "  every window has reset · r reads".into(),
            OVERLAY,
            width,
        ));
    }
    for ((group, members), headline) in groups.iter().zip(&headlines) {
        if let Some(group) = group
            && !single
        {
            let right = if stale {
                vec![]
            } else {
                verdict(headline.runway, now)
            };
            lines.push(spread(
                vec![Span::styled(
                    format!("  {group}"),
                    Style::default().fg(TEXT),
                )],
                right,
                width,
            ));
        }
        lines.extend(window_lines(members, now, stale, width));
    }
    lines
}

/// An expired login means this plan is currently unused.
fn visible(provider: &super::Provider) -> bool {
    !provider.error.as_deref().is_some_and(|error| {
        let error = error.to_ascii_lowercase();
        error.contains("expired")
            && ["login", "token", "session", "credential"]
                .iter()
                .any(|word| error.contains(word))
    })
}

/// Every card, a blank line apart.
pub fn cards(snapshot: &Snapshot, now: Time, width: usize, in_view: bool) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for provider in snapshot.providers.iter().filter(|p| visible(p)) {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.extend(card(provider, now, width, in_view));
    }
    lines
}

/// The sidebar's quota panel: provider headings with their windows nested below.
pub fn summary(snapshot: &Snapshot, now: Time, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for provider in snapshot
        .providers
        .iter()
        .filter(|p| p.status != Status::NotSetUp && visible(p))
    {
        let name = Span::styled(provider.provider.as_str(), Style::default().fg(TEXT).bold());
        let problem = |style: Style, text: &str| {
            Line::from(vec![
                Span::styled("○ ", style),
                name.clone(),
                Span::styled(
                    truncate(&format!(" {text}"), width.saturating_sub(2 + name.width())),
                    style,
                ),
            ])
        };
        match provider.status {
            Status::NeedsKeychain => {
                lines.push(problem(Style::default().fg(YELLOW), "needs Keychain · u"));
                continue;
            }
            Status::Failed => {
                lines.push(problem(
                    Style::default().fg(RED),
                    provider.error.as_deref().unwrap_or("failed"),
                ));
                continue;
            }
            Status::Ok | Status::Stale | Status::NotSetUp => {}
        }
        let (windows, dropped) = live(provider, now);
        let stale = provider.status == Status::Stale || dropped;
        let icon = if stale {
            Span::styled("◐ ", Style::default().fg(YELLOW))
        } else {
            Span::styled("● ", Style::default().fg(GREEN))
        };
        lines.push(Line::from(vec![icon, name]));
        let windows: Vec<_> = windows
            .into_iter()
            .filter(|w| w.role != super::Role::Model)
            .collect();
        if windows.is_empty() {
            lines.push(text_line("  no current windows".into(), OVERLAY, width));
        }
        let groups = groups(&windows);
        let single = matches!(groups.as_slice(), [(None | Some("gemini"), _)]);
        for (group, windows) in groups {
            if let Some(group) = group
                && !single
            {
                lines.push(text_line(format!("  {group}"), SUBTEXT, width));
            }
            lines.extend(window_lines(&windows, now, stale, width));
        }
    }
    lines
}

/// The `quota` command's text: the title, then the cards without colour.
pub fn text(snapshot: &Snapshot, now: Time, width: usize) -> Vec<String> {
    let mut out = vec![title(Some(snapshot), false), String::new()];
    out.extend(cards(snapshot, now, width, false).into_iter().map(|line| {
        line.spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect::<String>()
            .trim_end()
            .to_string()
    }));
    out
}

/// `quota --json`: the snapshot with each group's headline, runway and each window's pace,
/// computed for `generated_at`.
#[derive(Serialize)]
pub struct Report {
    pub generated_at: Time,
    pub updated_at: Time,
    pub providers: Vec<ProviderReport>,
}

#[derive(Serialize)]
pub struct ProviderReport {
    pub provider: super::ProviderId,
    pub status: Status,
    pub stale: bool,
    pub plan: Option<String>,
    pub fetched_at: Option<Time>,
    pub error: Option<String>,
    pub remedy: Option<String>,
    pub groups: Vec<GroupReport>,
}

#[derive(Serialize)]
pub struct GroupReport {
    pub group: Option<String>,
    /// The least left over the group's bounding windows.
    pub percent_remaining: Option<f64>,
    pub limiting_window: Option<String>,
    pub runway: &'static str,
    pub empty_at: Option<Time>,
    pub windows: Vec<WindowReport>,
}

#[derive(Serialize)]
pub struct WindowReport {
    #[serde(flatten)]
    pub window: Window,
    pub percent_remaining: Option<f64>,
    pub pace: Option<pace::Pace>,
}

pub fn report(snapshot: &Snapshot, now: Time) -> Report {
    Report {
        generated_at: now,
        updated_at: snapshot.updated_at,
        providers: snapshot
            .providers
            .iter()
            .map(|provider| {
                let (windows, dropped) = live(provider, now);
                let stale = provider.status == Status::Stale || dropped;
                ProviderReport {
                    provider: provider.provider,
                    status: provider.status,
                    stale,
                    plan: provider.plan.clone(),
                    fetched_at: provider.fetched_at,
                    error: provider.error.clone(),
                    remedy: provider.remedy.clone(),
                    groups: groups(&windows)
                        .into_iter()
                        .map(|(group, members)| {
                            let headline = pace::headline(&members, now, stale);
                            GroupReport {
                                group: group.map(str::to_string),
                                percent_remaining: headline.remaining,
                                limiting_window: headline.limiting.map(|w| w.id.clone()),
                                runway: headline.runway.as_str(),
                                empty_at: match headline.runway {
                                    Runway::EmptyAt(at) => Some(at),
                                    _ => None,
                                },
                                windows: members
                                    .into_iter()
                                    .map(|w| WindowReport {
                                        window: w.clone(),
                                        percent_remaining: w.remaining(),
                                        pace: pace::pace(w, now, stale),
                                    })
                                    .collect(),
                            }
                        })
                        .collect(),
                }
            })
            .collect(),
    }
}
