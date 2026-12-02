//! What the notifications tell: the widget's own rules (packages/scriptable/Headroom.js: reminderPlan, sameReminder, reminderId,
//! accountMark, marksAccount, selectAlerts, alertNotifications, fullLimitName, notifyTitle), ported so the desktop tells the same
//! things in the same words. tests/parity.json holds the widget's answers (scripts/make-parity.mjs writes it); the tests at the end
//! check these give the same. notifier.rs runs them while the app is open.

use crate::model::{
    at_display_time, clock_text, detail_scope_name, held_by_weekly, parse_time, projection_of,
    provider_name, reset_date, window_name_of, Provider, View, Window, PROVIDER_ORDER,
    SYMBOL_RESET, SYMBOL_RUNOUT,
};
use crate::week::{event_limit, event_phrase, Event};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const MINUTE: f64 = 60_000.0;
const DAY: f64 = 24.0 * 60.0 * MINUTE;
/** The run-out reminder rings this many minutes before the forecast run-out time */
const RUNOUT_LEAD_MINUTES: f64 = 15.0;
/** Events older than this when read are not told (the moment has passed) */
pub const ALERT_MAX_AGE_MINUTES: f64 = 12.0 * 60.0;
/** Most alerts listed in one notification */
const MAX_ALERT_LINES: usize = 5;
/** How long told cycles and fired reminders are remembered */
pub const NOTIFY_KEEP_MS: f64 = 8.0 * DAY;
/** Reset times this close are the same cycle (providers' reset times jitter by seconds to minutes) */
const CYCLE_TOLERANCE_MS: f64 = 10.0 * MINUTE;
/** How long past its time a reminder not shown yet holds its reset back (it is shown in a moment) */
pub const REMINDER_WAIT_MS: f64 = 10.0 * MINUTE;
/** Errors worth a notification (the kinds the server makes provider_error events of) */
const ALERT_ERRORS: [&str; 3] = ["login_required", "safety_stop", "access_denied"];

/** A notification's title: the provider's name, then the limit's full name ("Claude · 5h limit") */
fn notify_title(provider: &str, limit: Option<&str>) -> String {
    match limit.filter(|l| !l.is_empty()) {
        Some(l) => format!("{} · {l}", provider_name(provider)),
        None => provider_name(provider).to_string(),
    }
}

/** The full name of a limit, as notification titles say it ("5h limit", "Weekly limit", "Fable weekly limit") */
fn full_limit_name(id: &str, scope: Option<&str>, label: Option<&str>) -> String {
    let name = window_name_of(id, label.unwrap_or(""));
    match scope.filter(|s| !s.is_empty()) {
        Some(s) => format!("{} {} limit", detail_scope_name(s), name.to_lowercase()),
        None => format!("{name} limit"),
    }
}

fn window_full_name(w: &Window) -> String {
    full_limit_name(&w.id, w.scope.as_deref(), Some(&w.label))
}

/** Math.round */
fn js_round(x: f64) -> f64 {
    crate::model::js_round(x)
}

// ---- Time reminders ----

/** A time reminder planned from the view */
#[derive(Clone, Debug, Serialize)]
pub struct Planned {
    /** "back" (usable again at the reset) or "runout" (shortly before a forecast run-out) */
    pub kind: &'static str,
    pub provider: &'static str,
    pub window_id: String,
    /** The reset time the reminder is for (ms) */
    pub cycle: f64,
    pub fire_at: f64,
    /** The provider's account boundary stamp in the view */
    pub boundary: Option<String>,
    pub title: String,
    pub body: String,
}

/** Time reminders planned from the view (overall limits only):
 * - back: a provider at the limit gets one reminder at the latest reset among its overall limits at 100% (it can't be used until all
 *   of them reset)
 * - runout: an overall limit forecast to run out before its reset gets one reminder RUNOUT_LEAD_MINUTES before the run-out time, or
 *   right away if that has passed */
pub fn reminder_plan(view: &View, now: f64, tz: &TimeZone) -> Vec<Planned> {
    let mut out = Vec::new();
    for provider in PROVIDER_ORDER {
        let Some(p) = view.provider(provider) else {
            continue;
        };
        let boundary = view.boundary(provider).map(str::to_string);
        let windows: Vec<(crate::model::Shown, bool)> = p
            .main_window_ids
            .iter()
            .filter_map(|id| p.window(id))
            .map(|w| {
                (
                    at_display_time(w, now, Some(p)),
                    held_by_weekly(w, Some(p), now).is_some(),
                )
            })
            .collect();
        // A 5-hour limit held by the weekly one is not its own reason: the weekly one is named
        let full: Vec<&crate::model::Shown> = windows
            .iter()
            .filter(|(s, held)| !s.reset_passed && s.w.used_percent >= 100.0 && !held)
            .map(|(s, _)| s)
            .collect();
        if !full.is_empty() {
            // Usable again only once every limit at 100% resets: with a reset time unknown there is no time to remind at
            if !full.iter().all(|s| reset_date(s, now).is_some()) {
                continue;
            }
            let last = full.iter().skip(1).fold(full[0], |a, s| {
                if parse_time(s.w.resets_at.as_deref()) > parse_time(a.w.resets_at.as_deref()) {
                    s
                } else {
                    a
                }
            });
            let at = parse_time(last.w.resets_at.as_deref());
            out.push(Planned {
                kind: "back",
                provider,
                window_id: last.w.id.clone(),
                cycle: at,
                fire_at: at,
                boundary,
                title: notify_title(provider, Some(&window_full_name(&last.w))),
                body: format!("{SYMBOL_RESET} Reset · usable again"),
            });
            continue;
        }
        for (s, _) in &windows {
            let Some(at) = projection_of(s, now)
                .filter(|p| p.runs_out)
                .and_then(|p| p.at)
                .filter(|at| *at != 0.0)
            else {
                continue;
            };
            let fire = now.max(at - RUNOUT_LEAD_MINUTES * MINUTE);
            let minutes = js_round((at - fire) / MINUTE).max(1.0);
            out.push(Planned {
                kind: "runout",
                provider,
                window_id: s.w.id.clone(),
                cycle: parse_time(s.w.resets_at.as_deref()),
                fire_at: fire,
                boundary: boundary.clone(),
                title: notify_title(provider, Some(&window_full_name(&s.w))),
                body: format!(
                    "{SYMBOL_RUNOUT} ~{} min left (runs out {})",
                    crate::model::js_number(minutes),
                    clock_text(at, now, tz)
                ),
            });
        }
    }
    out
}

/** The same reminder in the same cycle (a back reminder is per provider) */
pub fn same_reminder(a: (&str, &str, &str, f64), b: (&str, &str, &str, f64)) -> bool {
    a.0 == b.0
        && a.1 == b.1
        && (a.0 == "back" || a.2 == b.2)
        && (a.3 - b.3).abs() <= CYCLE_TOLERANCE_MS
}

/** A reminder's identifier: the settings generation (16 hex digits), what it is, its cycle in minutes, its account's mark and the
 * operation that planned it (8 hex digits) */
pub fn reminder_id(generation: &str, item: &Planned, op: &str) -> String {
    format!(
        "headroom.{generation}.{}.{}.{}.{}.{}.{op}",
        item.kind,
        item.provider,
        if item.kind == "back" {
            "all"
        } else {
            &item.window_id
        },
        crate::model::js_number(js_round(item.cycle / MINUTE)),
        account_mark(item.boundary.as_deref())
    )
}

/** A short mark of the account a reminder is for (its provider's boundary stamp): "x" when there is none, else two 32-bit FNV-1a
 * passes over its UTF-16 units from different offsets ("" is the first account's stamp, a mark of its own) */
pub fn account_mark(boundary: Option<&str>) -> String {
    let Some(b) = boundary else {
        return "x".to_string();
    };
    let pass = |mut h: u32| {
        for c in b.encode_utf16() {
            h = (h ^ u32::from(c)).wrapping_mul(0x0100_0193);
        }
        format!("{h:08x}")
    };
    pass(0x811c_9dc5) + &pass(0x050c_5d1f)
}

fn lower_hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/** Whether a reminder's identifier names its account (".<minutes>.<16 hex>.<8 hex>" at its end) */
pub fn marks_account(id: &str) -> bool {
    let parts: Vec<&str> = id.rsplitn(4, '.').collect();
    parts.len() == 4
        && lower_hex(parts[0], 8)
        && lower_hex(parts[1], 16)
        && !parts[2].is_empty()
        && parts[2].bytes().all(|b| b.is_ascii_digit())
}

// ---- Alerts from events ----

/** A cycle already told: the limit reached, or a warning, with the account it was told for */
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Mark {
    pub list: String,
    pub key: String,
    pub at: f64,
    #[serde(default)]
    pub event_at: Option<f64>,
    #[serde(default)]
    pub boundary: Option<String>,
    #[serde(default)]
    pub until: Option<f64>,
}

/** The cycles told: limits reached and warnings */
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Told {
    #[serde(default)]
    pub limits: Vec<Mark>,
    #[serde(default)]
    pub warned: Vec<Mark>,
}

/** A time reminder as the alerts see it: planned or fired */
#[derive(Clone, Debug, Deserialize)]
pub struct Record {
    pub id: String,
    pub kind: String,
    pub provider: String,
    pub cycle: f64,
    pub fire_at: f64,
    #[serde(default)]
    pub boundary: Option<String>,
    /** Known to be planned (the desktop's always are) */
    #[serde(default)]
    pub confirmed: bool,
}

/** What the alerts are told was done already. The widget's `since` (a provider's last accepted switch it saved) is always empty on
 * the desktop, and so is its delivered stamps' list */
pub struct Opts<'a> {
    pub told: Told,
    pub reminders: &'a [Record],
    /** Time reminders are on */
    pub times: bool,
    /** The reminders planned and not shown yet (None: not known) */
    pub pending: Option<&'a HashSet<String>>,
    /** Event numbers already shown */
    pub delivered: &'a HashSet<u64>,
    /** The reminders shown */
    pub delivered_ids: &'a HashSet<String>,
}

/** One thing to tell */
#[derive(Clone, Debug, Serialize)]
pub struct Alert {
    pub seq: f64,
    pub provider: Option<&'static str>,
    /** The limit's short name, and its full name for a title */
    pub limit: Option<String>,
    pub title_limit: Option<String>,
    pub text: String,
    /** The told cycle it adds */
    pub mark: Option<Mark>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Selected {
    pub alerts: Vec<Alert>,
    pub told: Told,
    /** Events not decided yet (their reminder may show in a moment): the cursor waits before them */
    pub held: Vec<f64>,
    /** A stop and its resumption in one batch: both handled, nothing told */
    pub cancelled: Vec<f64>,
}

/** A text as JavaScript's template puts it: none is "null" */
fn js_text(s: Option<&str>) -> &str {
    s.unwrap_or("null")
}

fn key_of(e: &Event) -> String {
    format!(
        "{}.{}.{}",
        js_text(e.provider),
        js_text(e.window_id.as_deref()),
        js_text(e.cycle.as_deref())
    )
}

/** When a stamp's account was accepted ("" and "#0" name none: NaN) */
fn stamp_time(b: Option<&str>) -> f64 {
    match b {
        Some(b) => parse_time(Some(b.split('#').next().unwrap_or(""))),
        None => f64::NAN,
    }
}

/** Choose what to tell from new events, so a limit that runs out rings at most three times per cycle (the widget's selectAlerts):
 * the limit reached, a reset after a told limit, 80% of a weekly or monthly limit, collection stopped or resumed (both in one batch
 * cancel out), sign-in required, safety stop, access denied; the warnings (~30 and ~15 minutes left, 95%) only when time reminders
 * are off. Events older than ALERT_MAX_AGE_MINUTES are not told */
pub fn select_alerts(
    events: &[Event],
    view: Option<&View>,
    now: f64,
    tz: &TimeZone,
    opts: &Opts,
) -> Selected {
    let t = now;
    let mut held = Vec::new();
    let event_at = |e: &Event| {
        let x = parse_time(e.created_at.as_deref());
        if x.is_finite() {
            x
        } else {
            t
        }
    };
    // The latest switch an event's own stamp names
    let cut_of = |e: &Event| stamp_time(e.boundary.as_deref());
    // Whether a mark (or another event) belongs to the same account as event e: by the boundary stamps both were judged under,
    // otherwise by which side of a switch the stamps name each was made on
    let same_account = |boundary: Option<&str>, at: f64, e: &Event| {
        if let (Some(a), Some(b)) = (boundary, e.boundary.as_deref()) {
            return a == b;
        }
        let cuts: Vec<f64> = [stamp_time(e.boundary.as_deref()), stamp_time(boundary)]
            .into_iter()
            .filter(|c| c.is_finite())
            .collect();
        if cuts.is_empty() {
            return true;
        }
        if !at.is_finite() {
            return false;
        }
        let (lo, hi) = (at.min(event_at(e)), at.max(event_at(e)));
        !cuts.iter().any(|c| lo < *c && *c <= hi)
    };
    let mark_at = |x: &Mark| match x.event_at.filter(|v| v.is_finite()) {
        Some(v) => v,
        None if x.boundary.is_some() => x.at,
        None => f64::NAN,
    };
    let has = |list: &[Mark], e: &Event| {
        let key = key_of(e);
        list.iter()
            .any(|x| x.key == key && same_account(x.boundary.as_deref(), mark_at(x), e))
    };
    // The view says something about an event only if it was built under the same account
    let view_for = |e: &Event| -> Option<&View> {
        let view = view?;
        let b = e.provider.and_then(|p| view.boundary(p));
        match (b, e.boundary.as_deref()) {
            (Some(b), Some(eb)) => return (b == eb).then_some(view),
            (None, Some(eb)) => return (!stamp_time(Some(eb)).is_finite()).then_some(view),
            _ => {}
        }
        let accepted = stamp_time(b);
        (!(accepted.is_finite() && event_at(e) < accepted)).then_some(view)
    };
    let provider_for = |e: &Event| -> Option<&Provider> { view_for(e)?.provider(e.provider?) };
    // A limit the view shows used up (on its own, or a 5-hour one held by a used-up weekly one): none of it is left, whatever the
    // event saw before
    let used_up_now = |e: &Event| {
        provider_for(e).is_some_and(|p| {
            p.window(e.window_id.as_deref().unwrap_or(""))
                .is_some_and(|w| {
                    let s = at_display_time(w, now, Some(p));
                    !s.reset_passed && s.w.used_percent >= 100.0
                })
        })
    };
    // A reminder counts for an event of the same account only: by stamps, and one without a stamp only while no switch is known
    let reminder_of = |r: &Record, e: &Event| match (r.boundary.as_deref(), e.boundary.as_deref()) {
        (Some(a), Some(b)) => a == b,
        _ => !cut_of(e).is_finite(),
    };
    let alive = |x: &Mark| {
        x.until
            .filter(|u| u.is_finite())
            .unwrap_or(x.at + NOTIFY_KEEP_MS)
            > t
    };
    let mut limits: Vec<Mark> = opts
        .told
        .limits
        .iter()
        .filter(|x| alive(x))
        .cloned()
        .collect();
    let mut warned: Vec<Mark> = opts
        .told
        .warned
        .iter()
        .filter(|x| alive(x))
        .cloned()
        .collect();
    let future = |iso: Option<&str>| {
        let x = parse_time(iso);
        x.is_finite() && x > t
    };
    let until_of = |e: &Event| {
        let reset = parse_time(e.resets_at.as_deref());
        (t + NOTIFY_KEEP_MS).max(if reset.is_finite() { reset } else { 0.0 } + DAY)
    };
    let list: Vec<&Event> = events
        .iter()
        .filter(|e| {
            let created = parse_time(e.created_at.as_deref());
            created.is_finite() && t - created <= ALERT_MAX_AGE_MINUTES * MINUTE
        })
        .collect();
    // Stopped and resumed in one batch cancel out, only when neither was shown already
    let untold: Vec<&&Event> = list
        .iter()
        .filter(|e| !opts.delivered.contains(&(e.seq as u64)))
        .collect();
    let first = |kind: &str| untold.iter().find(|e| e.kind == kind).map(|e| e.seq);
    let both = first("collection_stopped").zip(first("collection_resumed"));
    let cancelled = both.map_or_else(Vec::new, |(a, b)| vec![a, b]);
    let limits_in_batch: Vec<&&Event> = list
        .iter()
        .filter(|e| e.kind == "limit" && e.window_id.is_some())
        .collect();
    let limit_in_batch = |e: &Event| {
        limits_in_batch
            .iter()
            .any(|l| key_of(l) == key_of(e) && same_account(l.boundary.as_deref(), event_at(l), e))
    };
    let still_full = |e: &Event| {
        provider_for(e).is_some_and(|p| {
            p.main_window_ids
                .iter()
                .filter_map(|id| p.window(id))
                .any(|w| {
                    let s = at_display_time(w, now, Some(p));
                    !s.reset_passed && s.w.used_percent >= 100.0
                })
        })
    };
    let mut alerts = Vec::new();
    let push = |alerts: &mut Vec<Alert>, e: &Event, text: String, mark: Option<Mark>| {
        alerts.push(Alert {
            seq: e.seq,
            provider: e.provider,
            limit: event_limit(e),
            title_limit: e
                .window_id
                .as_deref()
                .map(|id| full_limit_name(id, e.scope.as_deref(), e.label.as_deref())),
            text,
            mark,
        })
    };
    let mark_of = |list: &str, e: &Event| Mark {
        list: list.to_string(),
        key: key_of(e),
        at: t,
        event_at: Some(event_at(e)),
        boundary: e.boundary.clone(),
        until: Some(until_of(e)),
    };
    for e in list.iter().copied() {
        let overall = e.window_id.is_some() && e.scope.is_none();
        // When the limit comes back, after the phrase: "⊘ Limit reached · ↻ 15:00"
        let back = if future(e.resets_at.as_deref()) {
            format!(
                " · {SYMBOL_RESET} {}",
                clock_text(parse_time(e.resets_at.as_deref()), now, tz)
            )
        } else {
            String::new()
        };
        let seq = e.seq as u64;
        match e.kind {
            "limit" => {
                if e.provider.is_none() {
                    continue;
                }
                if e.window_id.is_none() {
                    push(&mut alerts, e, event_phrase(e), None);
                    continue;
                }
                // Its reset passed: not told (but one already shown is remembered, so its reset is handled)
                if !future(e.resets_at.as_deref()) && !opts.delivered.contains(&seq) {
                    continue;
                }
                let mark = mark_of("limits", e);
                limits.push(mark.clone());
                push(
                    &mut alerts,
                    e,
                    format!("{}{back}", event_phrase(e)),
                    Some(mark),
                );
            }
            "reset" => {
                if e.provider.is_none() || e.window_id.is_none() || !has(&limits, e) {
                    continue;
                }
                let cycle = parse_time(e.cycle.as_deref());
                // A reset reminder that showed (or shows within a minute) already said so
                let due: Vec<&Record> = opts
                    .reminders
                    .iter()
                    .filter(|r| {
                        r.kind == "back"
                            && Some(r.provider.as_str()) == e.provider
                            && r.fire_at <= t + MINUTE
                            && cycle.is_finite()
                            && (r.cycle - cycle).abs() <= CYCLE_TOLERANCE_MS
                            && reminder_of(r, e)
                    })
                    .collect();
                // Whether its reminder showed can't be told without the list of those waiting: held
                if !due.is_empty() && opts.pending.is_none() {
                    held.push(e.seq);
                    continue;
                }
                let waiting = |r: &Record| opts.pending.is_some_and(|p| p.contains(&r.id));
                // It showed if it is among those shown (an identifier that names this account), or it is known to be planned and no
                // longer waits
                let rang = due.iter().any(|r| {
                    (marks_account(&r.id) && opts.delivered_ids.contains(&r.id))
                        || (!waiting(r) && r.confirmed)
                });
                if rang || still_full(e) {
                    continue;
                }
                // Still waiting though due (it shows in a moment): held, so it and the reset aren't both told. Not for long past its
                // time. With time reminders off it is being dropped: not held
                if opts.times
                    && due
                        .iter()
                        .any(|r| waiting(r) && r.fire_at > t - REMINDER_WAIT_MS)
                {
                    held.push(e.seq);
                    continue;
                }
                push(
                    &mut alerts,
                    e,
                    format!("{} · usable again", event_phrase(e)),
                    None,
                );
            }
            "soon" | "threshold"
                if (e.kind == "soon"
                    && (e.threshold == Some(30.0) || e.threshold == Some(15.0)))
                    || (e.kind == "threshold" && e.threshold == Some(95.0)) =>
            {
                if opts.times
                    || !overall
                    || e.provider.is_none()
                    || has(&warned, e)
                    || limit_in_batch(e)
                    || has(&limits, e)
                    || used_up_now(e)
                {
                    continue;
                }
                let mut text = format!("{}{back}", event_phrase(e));
                if e.kind == "soon" {
                    // The run-out time: the view's forecast now if it has the limit (a forecast that lasts drops the warning),
                    // otherwise at the latest the event's creation plus its minutes
                    let p = provider_for(e);
                    let w = p.and_then(|p| p.window(e.window_id.as_deref().unwrap_or("")));
                    let proj = match (p, w) {
                        (Some(p), Some(w)) => projection_of(&at_display_time(w, now, Some(p)), now),
                        _ => None,
                    };
                    let runs = proj.as_ref().filter(|p| p.runs_out);
                    if w.is_some() && runs.is_none() {
                        continue;
                    }
                    let at = match runs {
                        Some(p) => p.at.unwrap_or(f64::NAN),
                        None => {
                            parse_time(e.created_at.as_deref())
                                + e.eta_minutes.unwrap_or(0.0) * MINUTE
                        }
                    };
                    if at.is_nan() || at <= t {
                        continue;
                    }
                    text = format!(
                        "{SYMBOL_RUNOUT} ~{} min left at this pace",
                        crate::model::js_number(js_round((at - t) / MINUTE).max(1.0))
                    );
                } else if !future(e.resets_at.as_deref()) {
                    continue;
                }
                let mark = mark_of("warned", e);
                warned.push(mark.clone());
                push(&mut alerts, e, text, Some(mark));
            }
            "threshold" if e.threshold == Some(80.0) => {
                let name = window_name_of(e.window_id.as_deref().unwrap_or(""), "");
                if !overall
                    || e.provider.is_none()
                    || (name != "Weekly" && name != "Monthly")
                    || !future(e.resets_at.as_deref())
                {
                    continue;
                }
                push(&mut alerts, e, format!("{}{back}", event_phrase(e)), None);
            }
            "collection_stopped" | "collection_resumed" => {
                if both.is_some() {
                    continue;
                }
                let last = parse_time(e.last_received_at.as_deref());
                let text = if e.kind == "collection_stopped" && last.is_finite() {
                    format!("{} since {}", event_phrase(e), clock_text(last, now, tz))
                } else {
                    event_phrase(e)
                };
                push(&mut alerts, e, text, None);
            }
            "provider_error"
                if e.provider.is_some()
                    && e.error_code.is_some_and(|c| ALERT_ERRORS.contains(&c)) =>
            {
                push(&mut alerts, e, event_phrase(e), None);
            }
            _ => {}
        }
    }
    Selected {
        alerts,
        told: Told { limits, warned },
        held,
        cancelled,
    }
}

/** One notification: its provider, title and body, and the events it tells */
#[derive(Clone, Debug, Serialize)]
pub struct Note {
    pub provider: Option<&'static str>,
    pub title: String,
    pub body: String,
    pub seqs: Vec<f64>,
}

/** The notifications for the alerts of a read: one per provider (Codex, Claude, Gemini, then those without one). One alert: "Claude ·
 * 5h limit" / "⊘ Limit reached · ↻ 15:00". Several: "Claude · 2 updates" with a line each, up to MAX_ALERT_LINES */
pub fn alert_notifications(alerts: &[Alert]) -> Vec<Note> {
    let mut out = Vec::new();
    for provider in PROVIDER_ORDER.map(Some).into_iter().chain([None]) {
        let list: Vec<&Alert> = alerts
            .iter()
            .filter(|a| a.provider.filter(|p| PROVIDER_ORDER.contains(p)) == provider)
            .collect();
        if list.is_empty() {
            continue;
        }
        let title = |limit: Option<&str>| match provider {
            Some(p) => notify_title(p, limit),
            None => "Headroom".to_string(),
        };
        let seqs = list.iter().map(|a| a.seq).collect();
        if let [one] = list[..] {
            out.push(Note {
                provider,
                title: title(one.title_limit.as_deref().or(one.limit.as_deref())),
                body: one.text.clone(),
                seqs,
            });
            continue;
        }
        let mut lines: Vec<String> = list
            .iter()
            .take(MAX_ALERT_LINES)
            .map(|a| match a.title_limit.as_deref().or(a.limit.as_deref()) {
                Some(l) if !l.is_empty() => format!("{l} {}", a.text),
                _ => a.text.clone(),
            })
            .collect();
        if list.len() > MAX_ALERT_LINES {
            lines.push(format!("+{} more", list.len() - MAX_ALERT_LINES));
        }
        out.push(Note {
            provider,
            title: format!("{} · {} updates", title(None), list.len()),
            body: lines.join("\n"),
            seqs,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{same_json, sanitize_view};
    use crate::week::sanitize_events;
    use serde_json::Value;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/parity.json")).unwrap()
    }

    fn zone(f: &Value) -> TimeZone {
        TimeZone::get(f["time_zone"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn the_time_reminders_are_the_widgets() {
        let f = fixture();
        let tz = zone(&f);
        let mut planned = 0;
        for c in f["reminders"].as_array().unwrap() {
            let now = parse_time(c["now"].as_str());
            let view = sanitize_view(&c["body"]).unwrap();
            let plan = reminder_plan(&view, now, &tz);
            planned += plan.len();
            let at = format!("{} at {}", c["name"], c["now"]);
            same_json(&serde_json::to_value(&plan).unwrap(), &c["reminders"], &at).unwrap();
        }
        assert!(planned > 5, "only {planned} reminders planned");
    }

    #[test]
    fn the_alerts_and_their_notifications_are_the_widgets() {
        let f = fixture();
        let tz = zone(&f);
        for c in f["alerts"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let now = parse_time(c["now"].as_str());
            let view = sanitize_view(&c["body"]).unwrap();
            let events = sanitize_events(&c["events"]).unwrap().events;
            let o = &c["opts"];
            let told: Told = serde_json::from_value(o["told"].clone()).unwrap_or_default();
            let reminders: Vec<Record> =
                serde_json::from_value(o["reminders"].clone()).unwrap_or_default();
            let strings = |v: &Value| -> HashSet<String> {
                v.as_array()
                    .map(|l| {
                        l.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let pending = o["pending"].as_array().map(|_| strings(&o["pending"]));
            let delivered: HashSet<u64> = o["delivered"]
                .as_array()
                .map(|l| l.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default();
            let delivered_ids = strings(&o["deliveredIds"]);
            let opts = Opts {
                told,
                reminders: &reminders,
                times: o["times"].as_bool().unwrap_or(true),
                pending: pending.as_ref(),
                delivered: &delivered,
                delivered_ids: &delivered_ids,
            };
            let got = select_alerts(&events, Some(&view), now, &tz, &opts);
            same_json(&serde_json::to_value(&got).unwrap(), &c["result"], name).unwrap();
            same_json(
                &serde_json::to_value(alert_notifications(&got.alerts)).unwrap(),
                &c["notifications"],
                name,
            )
            .unwrap();
        }
    }

    #[test]
    fn the_account_marks_are_the_widgets() {
        for c in fixture()["account_marks"].as_array().unwrap() {
            assert_eq!(
                account_mark(c["boundary"].as_str()),
                c["mark"].as_str().unwrap(),
                "{}",
                c["boundary"]
            );
        }
    }

    #[test]
    fn a_reminders_identifier_names_its_account() {
        let item = Planned {
            kind: "back",
            provider: "claude",
            window_id: "five_hour".into(),
            cycle: 1_794_834_000_000.0,
            fire_at: 1_794_834_000_000.0,
            boundary: Some("#0".into()),
            title: String::new(),
            body: String::new(),
        };
        let id = reminder_id("0000000000000000", &item, "0123abcd");
        assert_eq!(
            id,
            "headroom.0000000000000000.back.claude.all.29913900.07c8788668f88a0c.0123abcd"
        );
        assert!(marks_account(&id));
        assert!(!marks_account(
            "headroom.0000000000000000.back.claude.all.29913900"
        ));
        assert!(!marks_account("headroom.g.back.claude.all.x.x.0123abcd"));
    }

    #[test]
    fn the_same_reminder_is_the_same_kind_provider_and_cycle() {
        let a = ("runout", "claude", "five_hour", 0.0);
        assert!(same_reminder(
            a,
            ("runout", "claude", "five_hour", 9.0 * MINUTE)
        ));
        assert!(!same_reminder(a, ("runout", "claude", "seven_day", 0.0)));
        assert!(!same_reminder(
            a,
            ("runout", "claude", "five_hour", 11.0 * MINUTE)
        ));
        assert!(same_reminder(
            ("back", "codex", "a", 0.0),
            ("back", "codex", "b", 0.0)
        ));
    }
}
