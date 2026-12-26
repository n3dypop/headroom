//! The Overview's weekly chart and history, as the widget's details screen has them: the weekly series and the events as the
//! server sends them, checked as the widget checks them (sanitizeHistory, sanitizeEvents), then what the chart draws and what the
//! history lists (its detailChart, and the history in detailHtml). tests/parity.json holds the widget's own answers.

use crate::model::{
    brand_color, default_providers, js_number, js_round, num, one_of, pace_of, parse_time,
    projection_raw, provider_name, scope_name, text, window_name_of, View, Window, ERROR_NAMES,
    PROVIDER_ORDER,
};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;

/** The span the weekly series is read for (7 days and 2 hours), and the limit it is of */
pub const TREND_HOURS: f64 = 170.0;
pub const TREND_WINDOW: &str = "seven_day";
/** The chart's lines are kept this far in from its edges */
const INSET: f64 = 3.0;
const WEEK_MS: f64 = 7.0 * 24.0 * 3_600_000.0;
const HOUR: f64 = 3_600_000.0;
/** The largest whole number a double holds exactly (Number.isSafeInteger) */
const SAFE: f64 = 9_007_199_254_740_991.0;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

// ---- The weekly series ----

/** A point of a weekly series: when, how much was used, and whether the line breaks before it (only after a reset) */
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Point {
    pub at: f64,
    pub used: f64,
    pub brk: bool,
}

/** A provider's weekly series (GET /v2/history) for one limit: its points over the last `hours`, sorted and thinned to 240 (an empty
 * list when the server has none for that limit). None when it is not what the server sends */
pub fn sanitize_history(
    body: &Value,
    provider: &str,
    window_id: &str,
    now: f64,
    hours: f64,
) -> Option<Vec<Point>> {
    let o = body.as_object()?;
    if o.get("provider").and_then(Value::as_str) != Some(provider) {
        return None;
    }
    let windows = o.get("windows")?;
    let list = match windows {
        Value::Object(w) => match w.get(window_id) {
            None => return Some(Vec::new()),
            Some(l) => l,
        },
        // A list is an object in JavaScript too, without that key
        Value::Array(_) => return Some(Vec::new()),
        _ => return None,
    };
    let list = list.as_array().filter(|l| l.len() <= 5000)?;
    let since = now - hours * HOUR;
    let mut out = Vec::new();
    for p in list {
        let p = p.as_object()?;
        let at = parse_time(p.get("at")?.as_str());
        if !p.contains_key("break") || p.get("at").and_then(Value::as_str).is_none() {
            return None;
        }
        let used = num(p.get("used_percent")).filter(|u| (0.0..=100.0).contains(u))?;
        if !at.is_finite() {
            return None;
        }
        let brk = match p.get("break") {
            Some(Value::Null) => false,
            Some(Value::String(s)) if s == "gap" => false,
            Some(Value::String(s)) if s == "reset" => true,
            _ => return None,
        };
        if at < since || at > now + 60_000.0 {
            continue;
        }
        out.push(Point { at, used, brk });
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    Some(thin_points(out, 240))
}

/** At most `max` points, picked evenly with the first and the last; a break on a dropped point goes to the next one picked */
fn thin_points(points: Vec<Point>, max: usize) -> Vec<Point> {
    if points.len() <= max {
        return points;
    }
    let n = points.len() as f64;
    let mut picked: Vec<usize> = Vec::new();
    for k in 0..max {
        let i = js_round((k as f64 * (n - 1.0)) / (max as f64 - 1.0)) as usize;
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    let mut out: Vec<Point> = Vec::new();
    let mut prev: isize = -1;
    for i in picked {
        let brk = ((prev + 1) as usize..=i).any(|j| points[j].brk);
        let first = out.is_empty();
        out.push(Point {
            brk: if first { points[i].brk } else { brk },
            ..points[i].clone()
        });
        prev = i as isize;
    }
    out
}

// ---- Events ----

const EVENT_KINDS: [&str; 8] = [
    "threshold",
    "limit",
    "reset",
    "soon",
    "anomalous",
    "provider_error",
    "collection_stopped",
    "collection_resumed",
];

/** An event the server judged (only the fields shown) */
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub seq: f64,
    pub created_at: Option<String>,
    pub kind: &'static str,
    pub provider: Option<&'static str>,
    pub window_id: Option<String>,
    pub label: Option<String>,
    pub scope: Option<String>,
    pub cycle: Option<String>,
    pub threshold: Option<f64>,
    pub used_percent: Option<f64>,
    pub eta_minutes: Option<f64>,
    pub resets_at: Option<String>,
    pub blocked: Option<bool>,
    pub error_code: Option<&'static str>,
    pub confirmed: Option<bool>,
    pub last_received_at: Option<String>,
    pub boundary: Option<String>,
}

/** The events read (GET /v2/events) */
#[derive(Clone, Debug, Serialize)]
pub struct Events {
    pub last_seq: f64,
    pub oldest_seq: Option<f64>,
    pub events: Vec<Event>,
}

fn safe_integer(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
        .filter(|x| x.fract() == 0.0 && x.abs() <= SAFE)
}

/** A boundary stamp: a time and a sequence number ("2026-11-16T13:05:00.000Z#12"), or empty */
pub fn is_stamp(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let Some((time, seq)) = s.split_once('#') else {
        return false;
    };
    time.len() <= 40
        && time
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'T' | b'Z' | b':' | b'.' | b'-'))
        && (1..=15).contains(&seq.len())
        && seq.bytes().all(|b| b.is_ascii_digit())
}

/** The events response, checked: a malformed event is left out, a malformed response is None */
pub fn sanitize_events(body: &Value) -> Option<Events> {
    let o = body.as_object()?;
    let last_seq = safe_integer(o.get("last_seq")).filter(|x| *x >= 0.0)?;
    let list = o.get("events")?.as_array().filter(|l| l.len() <= 1000)?;
    let mut events = Vec::new();
    for e in list {
        let Some(e) = e.as_object() else { continue };
        let Some(seq) = safe_integer(e.get("seq")).filter(|x| *x >= 1.0) else {
            continue;
        };
        let Some(kind) = one_of(e.get("kind"), &EVENT_KINDS) else {
            continue;
        };
        let window_id = e
            .get("window_id")
            .and_then(Value::as_str)
            .filter(|id| crate::model::is_window_id(id))
            .map(str::to_string);
        events.push(Event {
            seq,
            created_at: text(e.get("created_at"), 40),
            kind,
            provider: one_of(e.get("provider"), &PROVIDER_ORDER),
            window_id,
            label: text(e.get("label"), 24),
            scope: text(e.get("scope"), 32),
            cycle: text(e.get("cycle"), 40),
            threshold: num(e.get("threshold")),
            used_percent: num(e.get("used_percent")),
            eta_minutes: num(e.get("eta_minutes")),
            resets_at: text(e.get("resets_at"), 40),
            blocked: e.get("blocked").and_then(Value::as_bool),
            error_code: one_of(e.get("error_code"), &ERROR_NAMES.map(|(k, _)| k)),
            confirmed: e.get("confirmed").and_then(Value::as_bool),
            last_received_at: text(e.get("last_received_at"), 40),
            boundary: e
                .get("boundary")
                .and_then(Value::as_str)
                .filter(|b| is_stamp(b))
                .map(str::to_string),
        });
    }
    events.sort_by(|a, b| a.seq.total_cmp(&b.seq));
    Some(Events {
        last_seq,
        oldest_seq: safe_integer(o.get("oldest_seq")),
        events,
    })
}

/** An event in a few words, led by its symbol ("◑ 20% left", "⊘ Limit reached", "↻ Reset (estimated)") */
pub fn event_phrase(e: &Event) -> String {
    let left = |x: f64| js_number(x);
    match e.kind {
        "threshold" => format!(
            "◑ {}% left",
            left((100.0 - e.threshold.unwrap_or(0.0)).max(0.0))
        ),
        "limit" if e.window_id.is_some() => "⊘ Limit reached".to_string(),
        "limit" => "⊘ At its limit".to_string(),
        "reset" => format!(
            "↻ Reset{}",
            if e.confirmed == Some(true) {
                ""
            } else {
                " (estimated)"
            }
        ),
        "soon" => format!(
            "⚠\u{fe0e} ~{} min left",
            e.threshold
                .map(js_number)
                .unwrap_or_else(|| "?".to_string())
        ),
        "anomalous" => "⇡ Sudden use".to_string(),
        "provider_error" => format!(
            "⚠\u{fe0e} {}",
            e.error_code
                .and_then(|c| ERROR_NAMES.iter().find(|(k, _)| *k == c).map(|(_, n)| *n))
                .unwrap_or("Error")
        ),
        "collection_stopped" => "⏸\u{fe0e} No new values from the PCs".to_string(),
        "collection_resumed" => "▶\u{fe0e} Values updating again".to_string(),
        _ => String::new(),
    }
}

/** The short name of an event's limit ("5h", "Weekly", "Argon weekly"), None for one without a limit */
pub fn event_limit(e: &Event) -> Option<String> {
    let id = e.window_id.as_deref()?;
    let name = window_name_of(id, e.label.as_deref().unwrap_or(""));
    Some(match e.scope.as_deref().filter(|s| !s.is_empty()) {
        Some(scope) => format!("{} {}", scope_name(scope), name.to_lowercase()),
        None => name,
    })
}

/** The limit in a row of the history, where only an icon or a dot tells the provider: Gemini's Claude models say whose they are */
fn history_limit(e: &Event) -> Option<String> {
    let limit = event_limit(e)?;
    Some(match limit.strip_prefix("Claude ") {
        Some(rest) if e.scope.as_deref() == Some("Claude and GPT") => {
            format!("Claude (Gemini) {rest}")
        }
        _ => limit,
    })
}

// ---- Days and times in the local time zone ----

fn local(ms: f64, tz: &TimeZone) -> Option<jiff::Zoned> {
    Timestamp::from_millisecond(ms as i64)
        .ok()
        .map(|t| t.to_zoned(tz.clone()))
}

/** The start of a local day (a midnight skipped by a clock change moves forward, as JavaScript's new Date(y, m, d) does) */
fn midnight(date: jiff::civil::Date, tz: &TimeZone) -> f64 {
    date.to_zoned(tz.clone())
        .map(|z| z.timestamp().as_millisecond() as f64)
        .unwrap_or(f64::NAN)
}

/** This week's days in local time: Sunday 00:00 to the next Sunday 00:00 (8 times; a day may be 23 or 25 hours) */
pub fn week_days(now: f64, tz: &TimeZone) -> [f64; 8] {
    let mut out = [f64::NAN; 8];
    let Some(z) = local(now, tz) else { return out };
    let date = z.date();
    let back = date.weekday().to_sunday_zero_offset() as i64;
    for (i, d) in out.iter_mut().enumerate() {
        *d = date
            .checked_add(jiff::Span::new().days(i as i64 - back))
            .map(|day| midnight(day, tz))
            .unwrap_or(f64::NAN);
    }
    out
}

/** "14:10": the time of day on the 24-hour clock with a two-digit hour */
pub fn time_of_day(ms: f64, tz: &TimeZone) -> String {
    local(ms, tz)
        .map(|z| format!("{:02}:{:02}", z.hour(), z.minute()))
        .unwrap_or_default()
}

/** A history day's heading: Today, Yesterday, or "Wed, Nov 18" (local days) */
pub fn day_label(ms: f64, now: f64, tz: &TimeZone) -> String {
    let (Some(d), Some(n)) = (local(ms, tz), local(now, tz)) else {
        return String::new();
    };
    let diff = js_round((midnight(n.date(), tz) - midnight(d.date(), tz)) / 86_400_000.0);
    if diff == 0.0 {
        return "Today".to_string();
    }
    if diff == 1.0 {
        return "Yesterday".to_string();
    }
    let date = d.date();
    format!(
        "{}, {} {}",
        WEEKDAYS[date.weekday().to_sunday_zero_offset() as usize],
        MONTHS[(date.month() - 1) as usize],
        date.day()
    )
}

// ---- The history ----

#[derive(Clone, Debug, Serialize)]
pub struct HistoryRow {
    pub time: String,
    pub provider: Option<&'static str>,
    pub limit: Option<String>,
    pub what: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryDay {
    pub day: String,
    pub rows: Vec<HistoryRow>,
}

/** The last 30 events (one provider's and those of none, when one is given), newest first, by local day */
pub fn history_model(
    events: &[Event],
    provider: Option<&str>,
    now: f64,
    tz: &TimeZone,
) -> Vec<HistoryDay> {
    let shown: Vec<&Event> = events
        .iter()
        .filter(|e| provider.is_none() || e.provider == provider || e.provider.is_none())
        .collect();
    let mut days: Vec<HistoryDay> = Vec::new();
    for e in shown[shown.len().saturating_sub(30)..].iter().rev() {
        let at = parse_time(e.created_at.as_deref());
        let day = if at.is_finite() {
            day_label(at, now, tz)
        } else {
            String::new()
        };
        if days.last().map(|d| &d.day) != Some(&day) {
            days.push(HistoryDay {
                day,
                rows: Vec::new(),
            });
        }
        if let Some(d) = days.last_mut() {
            d.rows.push(HistoryRow {
                time: if at.is_finite() {
                    time_of_day(at, tz)
                } else {
                    String::new()
                },
                provider: e.provider,
                limit: history_limit(e),
                what: event_phrase(e),
            });
        }
    }
    days
}

// ---- The chart ----

#[derive(Clone, Debug, Serialize)]
pub struct Mark {
    pub x: f64,
    pub color: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Segment {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub color: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Forecast {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub color: &'static str,
    pub runs_out: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Lines {
    pub provider: &'static str,
    pub color: &'static str,
    /** Split at each reset; a line of one point is drawn as a dot */
    pub lines: Vec<Vec<[f64; 2]>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Label {
    pub x: f64,
    pub text: &'static str,
    pub today: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Scale {
    pub y: f64,
    pub text: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Legend {
    pub provider: &'static str,
    pub name: &'static str,
    pub color: &'static str,
}

/** What the weekly chart draws, in pixels of its plot */
#[derive(Clone, Debug, Serialize)]
pub struct Chart {
    /** The lines between days */
    pub days: Vec<f64>,
    /** The 0, 50 and 100% lines */
    pub grid: Vec<f64>,
    pub resets: Vec<Mark>,
    /** Each provider's even pace through its current cycle */
    pub guides: Vec<Segment>,
    /** The usage lines, lower ones last (in front) */
    pub lines: Vec<Lines>,
    pub forecasts: Vec<Forecast>,
    pub labels: Vec<Label>,
    pub scale: Vec<Scale>,
    /** The providers drawn; None: no provider has a series this week yet */
    pub legend: Option<Vec<Legend>>,
}

struct Range {
    start: f64,
    end: f64,
    days: [f64; 8],
}

fn round1(x: f64) -> f64 {
    js_round(x * 10.0) / 10.0
}

fn trend_y(used: f64, height: f64) -> f64 {
    let pad = INSET.max(1.5);
    round1(pad + (1.0 - used / 100.0) * (height - 2.0 * pad))
}

fn trend_x(at: f64, r: &Range, width: f64) -> f64 {
    let span = r.end - r.start;
    round1(INSET + ((at - r.start) / span).clamp(0.0, 1.0) * (width - 2.0 * INSET))
}

/** The end of the weekly cycle containing now (a reset that has passed moved on by whole weeks) */
fn cycle_end(w: &Window, now: f64) -> Option<f64> {
    let mut reset = parse_time(w.resets_at.as_deref());
    if !reset.is_finite() {
        return None;
    }
    if reset <= now {
        reset += ((now - reset + 1.0) / WEEK_MS).ceil() * WEEK_MS;
    }
    Some(reset)
}

/** The part of a-b ([time, used]) inside the range, interpolated at the edges */
fn clip(a: [f64; 2], b: [f64; 2], r: &Range) -> Option<[[f64; 2]; 2]> {
    let t0 = a[0].max(r.start);
    let t1 = b[0].min(r.end);
    if t1.partial_cmp(&t0) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let at = |t: f64| a[1] + ((b[1] - a[1]) * (t - a[0])) / (b[0] - a[0]);
    Some([[t0, at(t0)], [t1, at(t1)]])
}

/** The forecast's continuation: from the latest value to the run-out (ending at 100%) or the reset; and whether it runs out there */
fn forecast_segment(w: &Window, r: &Range, now: f64) -> Option<([[f64; 2]; 2], bool)> {
    let (runs_out, run_out_at) = projection_raw(w, now)?;
    let pace = pace_of(w)?;
    let fetched = parse_time(w.fetched_at.as_deref());
    let from = if fetched.is_finite() { fetched } else { now };
    let end = if runs_out {
        run_out_at.unwrap_or(f64::NAN)
    } else {
        parse_time(w.resets_at.as_deref())
    };
    let used = if runs_out {
        100.0
    } else {
        let u = w.used_percent + (pace * (end - from)) / HOUR;
        if u.is_nan() {
            f64::NAN
        } else {
            u.min(100.0)
        }
    };
    let seg = clip([from, w.used_percent], [end, used], r)?;
    Some((seg, runs_out && seg[1][0] == end))
}

/** The usage line of a series in the week, split at each reset */
fn spark_lines(points: &[Point], r: &Range, width: f64, height: f64) -> Vec<Vec<[f64; 2]>> {
    let span = r.end - r.start;
    let mut lines = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    for p in points {
        if p.at < r.start || p.at >= r.end {
            continue;
        }
        if p.brk && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        let x = INSET
            + (((p.at - r.start) / span) * (width - 2.0 * INSET)).clamp(0.0, width - 2.0 * INSET);
        current.push([round1(x), trend_y(p.used, height)]);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/** The weekly chart of the shown providers (the details' own: the widget's default ones), from their weekly series; None when none
 * of them has a weekly limit */
pub fn chart_model(
    view: &View,
    series: &[(&str, Vec<Point>)],
    now: f64,
    tz: &TimeZone,
    width: f64,
    height: f64,
) -> Option<Chart> {
    let days = week_days(now, tz);
    let r = Range {
        start: days[0],
        end: days[7],
        days,
    };
    let shown: Vec<(&'static str, &Window, Option<Vec<Point>>)> = default_providers(view)
        .into_iter()
        .filter_map(|p| {
            let w = view
                .provider(p)?
                .windows
                .iter()
                .find(|w| w.id == TREND_WINDOW)?;
            let points = series.iter().find(|(q, _)| *q == p).map(|(_, list)| {
                list.iter()
                    .filter(|x| x.at >= r.start && x.at < r.end)
                    .cloned()
                    .collect()
            });
            Some((p, w, points))
        })
        .collect();
    if shown.is_empty() {
        return None;
    }
    let point = |[t, used]: [f64; 2]| [trend_x(t, &r, width), trend_y(used, height)];
    let mut chart = Chart {
        days: r.days[1..7]
            .iter()
            .map(|t| trend_x(*t, &r, width))
            .collect(),
        grid: [0.0, 50.0, 100.0]
            .iter()
            .map(|l| trend_y(*l, height))
            .collect(),
        resets: Vec::new(),
        guides: Vec::new(),
        lines: Vec::new(),
        forecasts: Vec::new(),
        labels: Vec::new(),
        scale: vec![
            Scale {
                y: trend_y(100.0, height) + 10.0,
                text: "100%",
            },
            Scale {
                y: trend_y(0.0, height) - 3.0,
                text: "0%",
            },
        ],
        legend: None,
    };
    for (p, w, _) in &shown {
        let color = brand_color(p);
        if let Some(reset) = cycle_end(w, now) {
            for k in [-1.0, 0.0, 1.0] {
                let t = reset + k * WEEK_MS;
                if t >= r.start && t < r.end {
                    chart.resets.push(Mark {
                        x: trend_x(t, &r, width),
                        color,
                    });
                }
            }
            if let Some([a, b]) = clip([reset - WEEK_MS, 0.0], [reset, 100.0], &r) {
                chart.guides.push(Segment {
                    from: point(a),
                    to: point(b),
                    color,
                });
            }
        }
        if let Some(([a, b], runs_out)) = forecast_segment(w, &r, now) {
            chart.forecasts.push(Forecast {
                from: point(a),
                to: point(b),
                color,
                runs_out,
            });
        }
    }
    // Lower lines in front: drawn in falling order of their mean
    let mut drawn: Vec<(&'static str, &Vec<Point>)> = shown
        .iter()
        .filter_map(|(p, _, pts)| pts.as_ref().filter(|l| !l.is_empty()).map(|l| (*p, l)))
        .collect();
    let mean = |l: &Vec<Point>| l.iter().map(|x| x.used).sum::<f64>() / l.len() as f64;
    drawn.sort_by(|a, b| mean(b.1).total_cmp(&mean(a.1)));
    chart.lines = drawn
        .iter()
        .map(|(p, l)| Lines {
            provider: p,
            color: brand_color(p),
            lines: spark_lines(l, &r, width, height),
        })
        .collect();
    let today = local(now, tz)
        .map(|z| z.weekday().to_sunday_zero_offset() as usize)
        .unwrap_or(7);
    chart.labels = WEEKDAYS
        .iter()
        .enumerate()
        .map(|(i, text)| Label {
            x: (trend_x(r.days[i], &r, width) + trend_x(r.days[i + 1], &r, width)) / 2.0,
            text,
            today: i == today,
        })
        .collect();
    if !drawn.is_empty() {
        chart.legend = Some(
            shown
                .iter()
                .map(|(p, _, _)| Legend {
                    provider: p,
                    name: provider_name(p),
                    color: brand_color(p),
                })
                .collect(),
        );
    }
    Some(chart)
}

/** Whether a weekly series read belongs with the view: read under the same account (the same boundary stamp) */
pub fn same_account(view: &View, provider: &str, body: &Value) -> bool {
    match (
        view.boundary(provider),
        body.get("boundary").and_then(Value::as_str),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{same_json, sanitize_view};

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/parity.json")).unwrap()
    }

    fn zone(f: &Value) -> TimeZone {
        TimeZone::get(f["time_zone"].as_str().unwrap()).unwrap()
    }

    fn series_of(case: &Value, now: f64) -> Vec<(&'static str, Vec<Point>)> {
        PROVIDER_ORDER
            .iter()
            .filter_map(|p| {
                let b = case["series"].get(*p)?;
                Some((*p, sanitize_history(b, p, TREND_WINDOW, now, TREND_HOURS)?))
            })
            .collect()
    }

    #[test]
    fn the_chart_is_the_widgets() {
        let f = fixture();
        let tz = zone(&f);
        let (w, h) = (
            f["chart_size"]["width"].as_f64().unwrap(),
            f["chart_size"]["height"].as_f64().unwrap(),
        );
        for c in f["charts"].as_array().unwrap() {
            let now = parse_time(c["now"].as_str());
            let view = sanitize_view(&c["body"]).unwrap();
            let chart = chart_model(&view, &series_of(c, now), now, &tz, w, h);
            let at = format!("{} at {}", c["name"], c["now"]);
            same_json(&serde_json::to_value(&chart).unwrap(), &c["chart"], &at).unwrap();
        }
    }

    #[test]
    fn the_series_are_taken_as_the_widget_takes_them() {
        let f = fixture();
        let now = parse_time(f["views"][0]["shown"][0]["now"].as_str());
        for c in f["histories"].as_array().unwrap() {
            let got = sanitize_history(&c["body"], "claude", TREND_WINDOW, now, TREND_HOURS);
            same_json(
                &serde_json::to_value(&got).unwrap(),
                &c["points"],
                c["name"].as_str().unwrap(),
            )
            .unwrap();
        }
    }

    #[test]
    fn the_events_and_the_history_are_the_widgets() {
        let f = fixture();
        let tz = zone(&f);
        let now = parse_time(f["views"][0]["shown"][0]["now"].as_str());
        for c in f["events"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let got = sanitize_events(&c["body"]);
            same_json(&serde_json::to_value(&got).unwrap(), &c["events"], name).unwrap();
            let history = got.map(|g| history_model(&g.events, c["provider"].as_str(), now, &tz));
            same_json(
                &serde_json::to_value(&history).unwrap(),
                &c["history"],
                name,
            )
            .unwrap();
        }
    }

    #[test]
    fn the_weeks_days_are_the_widgets() {
        for z in fixture()["weeks"].as_array().unwrap() {
            let tz = TimeZone::get(z["zone"].as_str().unwrap()).unwrap();
            for w in z["weeks"].as_array().unwrap() {
                let days = week_days(parse_time(w["now"].as_str()), &tz);
                let want: Vec<f64> = w["days"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|d| d.as_f64().unwrap())
                    .collect();
                assert_eq!(days.to_vec(), want, "{} {}", z["zone"], w["now"]);
            }
        }
    }

    #[test]
    fn the_sample_has_the_widgets_series() {
        let f = fixture();
        let tz = zone(&f);
        let (w, h) = (
            f["chart_size"]["width"].as_f64().unwrap(),
            f["chart_size"]["height"].as_f64().unwrap(),
        );
        let mut checked = 0;
        for (name, _) in crate::demo::SCENARIOS {
            for c in f["charts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["name"] == format!("demo {name}"))
            {
                let now = parse_time(c["now"].as_str());
                let view = sanitize_view(&crate::demo::body(name, now)).unwrap();
                let series = crate::demo::series(name, &view, now);
                let chart = chart_model(&view, &series, now, &tz, w, h);
                same_json(
                    &serde_json::to_value(&chart).unwrap(),
                    &c["chart"],
                    &format!("demo {name} at {}", c["now"]),
                )
                .unwrap();
                checked += 1;
            }
        }
        assert_eq!(checked, 2 * crate::demo::SCENARIOS.len());
    }
}
