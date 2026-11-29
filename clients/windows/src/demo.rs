//! The samples the client shows until it is connected (or when chosen in Settings): the widget's own (its DEMO_SCENARIOS), each
//! built the way the widget's demoResult builds it, relative to now.

use serde_json::{json, Map, Value};

const MINUTE: f64 = 60_000.0;

/** The samples, as the widget offers them: name and title, in its order */
pub const SCENARIOS: [(&str, &str); 11] = [
    ("three", "Everyday (Codex, Claude and Gemini)"),
    ("normal", "Gemini off (Codex and Claude)"),
    ("runout", "Runs out before the reset"),
    ("reached", "Limit reached (0% until the reset)"),
    ("reset", "Reset time passed (estimated)"),
    ("firstuse", "Not used yet (starts on first use)"),
    ("no5h", "Codex with a weekly limit only"),
    ("stale", "Old values (the PCs asleep)"),
    ("offline", "Can't update (iPhone offline)"),
    ("attention", "Needs you (sign in, account changed)"),
    ("nochart", "Just set up (no chart yet)"),
];

/** The sample shown when none is chosen */
pub const DEFAULT: &str = "three";

/** A sample's own name, when it is one */
pub fn scenario(name: &str) -> Option<&'static str> {
    SCENARIOS.iter().find(|(n, _)| *n == name).map(|(n, _)| *n)
}

#[derive(Default, Clone, Copy)]
struct W {
    scope: Option<&'static str>,
    recent: Option<f64>,
    rate: Option<f64>,
    resets: Option<Option<f64>>,
    /** Minutes since it was fetched (1 when not given) */
    age: Option<f64>,
    detail: bool,
}

fn at(now: f64, minutes: f64) -> String {
    jiff::Timestamp::from_millisecond((now + minutes * MINUTE) as i64)
        .map(|t| format!("{t:.3}"))
        .unwrap_or_default()
}

fn win(now: f64, id: &str, used: f64, o: W) -> Value {
    let five = id.contains("five_hour");
    let resets = match o.resets {
        Some(None) => Value::Null,
        Some(Some(m)) => Value::String(at(now, m)),
        None => Value::String(at(now, if five { 180.0 } else { 3.0 * 1440.0 })),
    };
    json!({
        "id": id, "label": id, "scope": o.scope, "used_percent": used,
        "recent_consumed_percent": o.recent, "recent_quality": if o.recent.is_some() { "exact" } else { "unknown" },
        "recent_minutes": if five { 60 } else { 1440 }, "confidence": "high", "fetched_at": at(now, -o.age.unwrap_or(1.0)),
        "resets_at": resets, "eta_at": null, "reset_first": null, "eta_minutes": null, "rate_15m": null,
        "rate_60m": o.rate, "rate_24h": o.rate, "rate_pace": o.rate.unwrap_or(0.0), "detail_only": o.detail,
    })
}

fn provider(plan: &str, windows: Vec<Value>) -> Value {
    // The PC each sample's values came from
    let collector = match plan {
        "plus" => "laptop",
        _ => "desktop",
    };
    let ids = |main: bool| {
        windows
            .iter()
            .filter(|w| !main || w["scope"].is_null())
            .map(|w| w["id"].as_str().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut map = Map::new();
    for w in &windows {
        map.insert(w["id"].as_str().unwrap_or_default().to_string(), w.clone());
    }
    json!({
        "status": "ok", "plan": plan, "error_code": null, "collector": collector,
        "main_window_ids": ids(true), "window_ids": ids(false), "windows": map,
    })
}

/** A provider that stopped with an error (no limits) */
fn failed(plan: &str, code: &str) -> Value {
    json!({ "status": "error", "plan": plan, "error_code": code, "main_window_ids": "", "window_ids": "", "windows": {} })
}

/** Recent use and rate, fetched `age` minutes ago */
fn r(recent: f64, rate: f64, age: f64) -> W {
    W {
        recent: Some(recent),
        rate: Some(rate),
        age: Some(age),
        ..W::default()
    }
}

/** A sample's view at `now` (milliseconds), in the server's shape (a name that isn't a sample's draws "normal") */
pub fn body(name: &str, now: f64) -> Value {
    let w = |id, used, o| win(now, id, used, o);
    let age = if name == "offline" { 26.0 } else { 1.0 };
    let scoped = |scope, age| W {
        scope: Some(scope),
        age: Some(age),
        ..W::default()
    };
    let resets = |m: Option<f64>| W {
        resets: Some(m),
        ..W::default()
    };
    let claude = match name {
        "runout" => vec![
            w("five_hour", 70.0, r(25.0, 30.0, 1.0)),
            w("seven_day", 30.0, r(4.0, 0.3, 1.0)),
        ],
        "stale" => vec![
            w("five_hour", 35.0, r(6.0, 4.0, 30.0)),
            w("seven_day", 22.0, r(3.0, 0.4, 30.0)),
        ],
        "reset" => vec![
            w("five_hour", 80.0, resets(Some(-20.0))),
            w("seven_day", 45.0, r(5.0, 0.5, 1.0)),
        ],
        "reached" => vec![
            w("five_hour", 45.0, r(5.0, 3.0, 1.0)),
            w("seven_day", 30.0, r(4.0, 0.4, 1.0)),
        ],
        _ => vec![
            w("five_hour", 35.0, r(6.0, 4.0, age)),
            w("seven_day", 22.0, r(3.0, 0.4, age)),
            w("seven_day_fable", 10.0, scoped("Fable", age)),
        ],
    };
    let codex = match name {
        "runout" => vec![
            w("five_hour", 15.0, r(2.0, 2.0, 1.0)),
            w("seven_day", 65.0, r(12.0, 1.2, 1.0)),
        ],
        "no5h" => vec![
            w("seven_day", 41.0, r(5.0, 0.5, 1.0)),
            w("codex_other_seven_day", 12.0, scoped("codex_other", 1.0)),
        ],
        "stale" => vec![
            w("five_hour", 20.0, r(2.0, 3.0, 90.0)),
            w("seven_day", 41.0, r(5.0, 0.5, 90.0)),
        ],
        "reset" => vec![
            w("five_hour", 100.0, resets(Some(120.0))),
            w("seven_day", 60.0, r(6.0, 0.6, 1.0)),
        ],
        "reached" => vec![
            w("five_hour", 100.0, resets(Some(95.0))),
            w("seven_day", 58.0, r(6.0, 0.6, 1.0)),
        ],
        _ => vec![
            w("five_hour", 20.0, r(2.0, 3.0, age)),
            w("seven_day", 41.0, r(5.0, 0.5, age)),
        ],
    };
    // Gemini (in "three", "reached" and "firstuse"; turned off on the PCs in the others): its own model limit (Argon) at 100%,
    // and the Claude and GPT models it offers (in the details only). Not used yet: no reset time until the first use
    let gemini = || {
        let partner = W {
            detail: true,
            ..scoped("Claude and GPT", age)
        };
        vec![
            if name == "firstuse" {
                w(
                    "five_hour",
                    0.0,
                    W {
                        resets: Some(None),
                        age: Some(age),
                        ..W::default()
                    },
                )
            } else {
                w("five_hour", 28.0, r(4.0, 3.0, age))
            },
            w("seven_day", 33.0, r(4.0, 0.4, age)),
            w(
                "seven_day_argon",
                100.0,
                W {
                    resets: Some(Some(2.0 * 1440.0)),
                    ..scoped("Argon", age)
                },
            ),
            w("partner_five_hour", 8.0, partner),
            w("partner_seven_day", 5.0, partner),
        ]
    };
    let gemini = match name {
        // An account switch on a PC waits to be accepted there
        "attention" => failed("pro", "account_changed"),
        "three" | "reached" | "firstuse" => provider("pro", gemini()),
        _ => Value::Null,
    };
    json!({
        "view_version": 1, "data_version": 1, "boundaries": { "claude": "#0", "codex": "#0", "gemini": "#0" },
        "claude": if name == "attention" { failed("max", "login_required") } else { provider("max", claude) },
        "codex": provider("plus", codex), "gemini": gemini,
    })
}

/** When the sample's values were saved, for one that shows them as saved before (the widget's cachedAt) */
pub fn cached_at(name: &str, now: f64) -> Option<String> {
    (name == "offline").then(|| at(now, -25.0))
}

/** A sample's weekly series (the widget's demoResult draws the same sawtooth): rising from 0% at each weekly reset to the value
 * now, the cycle before it rising to 70% at most. A break on the point right after each reset. None for the samples without a
 * chart */
pub fn series(
    name: &str,
    view: &crate::model::View,
    now: f64,
) -> Vec<(&'static str, Vec<crate::week::Point>)> {
    use crate::week::{sanitize_history, TREND_HOURS, TREND_WINDOW};
    if matches!(name, "nochart" | "offline") {
        return Vec::new();
    }
    crate::model::PROVIDER_ORDER
        .iter()
        .filter_map(|p| {
            let w = view.provider(p)?.windows.iter().find(|w| w.id == TREND_WINDOW)?;
            let resets = crate::model::parse_time(w.resets_at.as_deref());
            let reset_ago = 7.0 * 1440.0 - (resets - now) / MINUTE;
            let mut list = Vec::new();
            let mut m = -TREND_HOURS * 60.0;
            while m <= 0.0 {
                let since = m + reset_ago;
                let used = if since >= 0.0 {
                    (w.used_percent * (since / reset_ago.max(1.0))).max(0.0)
                } else {
                    (70.0 * ((since + 7.0 * 1440.0) / (7.0 * 1440.0))).min(95.0)
                };
                let brk = if (0.0..120.0).contains(&since) {
                    Value::String("reset".into())
                } else {
                    Value::Null
                };
                list.push(json!({ "at": at(now, m), "used_percent": crate::model::js_round(used * 10.0) / 10.0, "break": brk }));
                m += 120.0;
            }
            let body = json!({ "provider": p, "windows": { TREND_WINDOW: list } });
            Some((*p, sanitize_history(&body, p, TREND_WINDOW, now, TREND_HOURS)?))
        })
        .collect()
}
