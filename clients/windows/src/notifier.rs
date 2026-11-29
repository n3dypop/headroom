//! The notifications while the app runs, in live mode only (not the sample, not before the server is set), shown as the tray icon's
//! balloons (tray.rs). Both kinds can be turned off in Settings > Notifications:
//! - limit alerts: right after each view read that worked (no reads of their own), the server's new events are read and the
//!   widget's rules (notify.rs) choose what to tell. The first read for new settings only takes the server's last number (what
//!   happened before isn't told); a read that fails changes nothing
//! - time reminders: planned from the view each time it is taken again, with one timer on the tray's window for the earliest (only
//!   while one is planned); each is shown once in its cycle
//!
//! What was told is kept in notify.json beside the settings file (the cursor and the server it is for, the cycles told, the
//! reminders, the events shown; never a token), written when it changes. New settings start a fresh state.

use crate::model::View;
use crate::notify::{
    alert_notifications, reminder_id, reminder_plan, same_reminder, select_alerts, Opts, Planned,
    Record, Told, NOTIFY_KEEP_MS, REMINDER_WAIT_MS,
};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/** Reminders kept at most (every one waiting, then those shown, the latest first) */
const KEPT_REMINDERS: usize = 200;
/** Event numbers shown, the last ones kept */
const KEPT_DELIVERED: usize = 200;
/** Told cycles kept at most per list (they also go once their cycle no longer matters) */
const KEPT_MARKS: usize = 200;
/** A reminder this close to its time is shown now (a timer may come a moment early) */
const DUE_SLACK_MS: f64 = 1_000.0;
/** Notifications waiting to be shown at most (Windows shows one at a time) */
const MAX_WAITING: usize = 20;

/** A time reminder planned or shown */
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Timed {
    id: String,
    kind: String,
    provider: String,
    window_id: String,
    cycle: f64,
    fire_at: f64,
    #[serde(default)]
    boundary: Option<String>,
    #[serde(default)]
    fired: bool,
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: String,
}

impl Timed {
    fn key(&self) -> (&str, &str, &str, f64) {
        (&self.kind, &self.provider, &self.window_id, self.cycle)
    }

    fn of(id: String, item: &Planned) -> Timed {
        Timed {
            id,
            kind: item.kind.to_string(),
            provider: item.provider.to_string(),
            window_id: item.window_id.clone(),
            cycle: item.cycle,
            fire_at: item.fire_at,
            boundary: item.boundary.clone(),
            fired: false,
            title: item.title.clone(),
            body: item.body.clone(),
        }
    }

    /** As the alerts see it (known to be planned: the desktop plans it itself) */
    fn record(&self) -> Record {
        Record {
            id: self.id.clone(),
            kind: self.kind.clone(),
            provider: self.provider.clone(),
            cycle: self.cycle,
            fire_at: self.fire_at,
            boundary: self.boundary.clone(),
            confirmed: true,
        }
    }
}

/** What notify.json keeps */
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Kept {
    /** The server the rest is for */
    #[serde(default)]
    server: String,
    /** The last event number read (None: the next read only takes the server's) */
    #[serde(default)]
    cursor: Option<u64>,
    #[serde(default)]
    told: Told,
    #[serde(default)]
    reminders: Vec<Timed>,
    #[serde(default)]
    delivered: Vec<u64>,
}

impl Kept {
    fn fresh(server: &str) -> Kept {
        Kept {
            server: server.to_string(),
            ..Kept::default()
        }
    }

    /** Only what could have been written here, and no more than kept */
    fn checked(mut self) -> Kept {
        self.reminders.retain(|r| {
            matches!(r.kind.as_str(), "back" | "runout")
                && crate::model::PROVIDER_ORDER.contains(&r.provider.as_str())
                && r.cycle.is_finite()
                && r.fire_at.is_finite()
        });
        self.reminders.truncate(KEPT_REMINDERS);
        self.told.limits.truncate(KEPT_MARKS);
        self.told.warned.truncate(KEPT_MARKS);
        let from = self.delivered.len().saturating_sub(KEPT_DELIVERED);
        self.delivered.drain(..from);
        self
    }
}

struct State {
    /** The settings' generation it is for: a read or a plan for other settings is not taken */
    generation: u64,
    kept: Kept,
    /** Not written yet (writing failed, or new settings started it) */
    unsaved: bool,
    /** Titles and bodies waiting to be shown */
    waiting: VecDeque<(String, String)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/** notify.json beside the settings file (none in the tests: they never touch the real one) */
fn path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(crate::server::settings_path()?.with_file_name("notify.json"))
}

/** What was kept for a server (a file for another, or one that can't be read: a fresh state) */
fn load(server: &str) -> Kept {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Kept>(&s).ok())
        .filter(|k| k.server == server)
        .map_or_else(|| Kept::fresh(server), Kept::checked)
}

fn save(k: &Kept) -> bool {
    let Some(path) = path() else { return true };
    let write = || -> Option<()> {
        std::fs::create_dir_all(path.parent()?).ok()?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(k).ok()?).ok()?;
        std::fs::rename(&tmp, &path).ok()
    };
    write().is_some()
}

/** Changes the state, and writes it when it changed */
fn edit<R>(st: &mut State, f: impl FnOnce(&mut State) -> R) -> R {
    let before = st.kept.clone();
    let r = f(st);
    if st.unsaved || st.kept != before {
        st.unsaved = !save(&st.kept);
    }
    r
}

/** The state of these settings (read from the file the first time), or None when it is another generation's */
fn with<R>(generation: u64, server: &str, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let mut s = lock();
    let st = s.get_or_insert_with(|| State {
        generation,
        kept: load(server),
        unsaved: false,
        waiting: VecDeque::new(),
    });
    if st.generation != generation || st.kept.server != server {
        return None;
    }
    Some(edit(st, f))
}

/** New settings (a server or a token): a fresh state for them, and nothing waiting from the earlier ones */
pub fn forget(generation: u64, server: &str) {
    *lock() = Some(State {
        generation,
        kept: Kept::fresh(server),
        unsaved: true,
        waiting: VecDeque::new(),
    });
}

/** The next notification to show, if any */
pub fn next() -> Option<(String, String)> {
    lock().as_mut()?.waiting.pop_front()
}

fn show(st: &mut State, title: String, body: String) {
    if st.waiting.len() < MAX_WAITING {
        st.waiting.push_back((title, body));
    }
}

/** A run mark of 8 hex digits: a reminder planned again gets an identifier of its own */
fn run_mark() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(crate::now_ms());
    format!("{:08x}", h.finish() as u32)
}

/** Right after a view read that worked (the reader's thread): the new events read and told. `alerts` and `reminders` are the
 * switches as they were for the read */
pub fn after_read(
    generation: u64,
    server: &str,
    token: &str,
    view: &View,
    alerts: bool,
    reminders: bool,
) {
    // Off: the cursor is forgotten, so turning them on again starts from then (old events are not told)
    let Some(cursor) = with(generation, server, |st| {
        if !alerts {
            st.kept.cursor = None;
        }
        st.kept.cursor
    }) else {
        return;
    };
    if !alerts {
        return;
    }
    // A failed read changes nothing (the cursor stays)
    let Ok(body) = crate::server::read_events(server, token, cursor.unwrap_or(0)) else {
        return;
    };
    let Some(events) = crate::week::sanitize_events(&body) else {
        return;
    };
    let now = crate::now_ms() as f64;
    let tz = TimeZone::system();
    let told = with(generation, server, |st| {
        take_events(st, cursor, &events, view, now, &tz, reminders)
    });
    if told == Some(true) {
        crate::tray::post_notify();
    }
}

/** The events read after `cursor`, told: whether there is something to show */
fn take_events(
    st: &mut State,
    cursor: Option<u64>,
    events: &crate::week::Events,
    view: &View,
    now: f64,
    tz: &TimeZone,
    reminders: bool,
) -> bool {
    let last = events.last_seq as u64;
    // Moved meanwhile: this read is not taken
    if st.kept.cursor != cursor {
        return false;
    }
    // The first read for these settings only takes where the server is
    let Some(after) = cursor else {
        st.kept.cursor = Some(last);
        return false;
    };
    let delivered: HashSet<u64> = st.kept.delivered.iter().copied().collect();
    // Those passed and those shown are not chosen again
    let open: Vec<crate::week::Event> = events
        .events
        .iter()
        .filter(|e| e.seq as u64 > after && !delivered.contains(&(e.seq as u64)))
        .cloned()
        .collect();
    let pending: HashSet<String> = st
        .kept
        .reminders
        .iter()
        .filter(|r| !r.fired)
        .map(|r| r.id.clone())
        .collect();
    let shown: HashSet<String> = st
        .kept
        .reminders
        .iter()
        .filter(|r| r.fired)
        .map(|r| r.id.clone())
        .collect();
    let records: Vec<Record> = st.kept.reminders.iter().map(Timed::record).collect();
    let picked = select_alerts(
        &open,
        Some(view),
        now,
        tz,
        &Opts {
            told: st.kept.told.clone(),
            reminders: &records,
            times: reminders,
            pending: Some(&pending),
            delivered: &delivered,
            delivered_ids: &shown,
        },
    );
    let notes = alert_notifications(&picked.alerts);
    st.kept.told = picked.told;
    for list in [&mut st.kept.told.limits, &mut st.kept.told.warned] {
        let from = list.len().saturating_sub(KEPT_MARKS);
        list.drain(..from);
    }
    // Told, and a stop and its resumption that cancelled out: handled
    for seq in picked
        .alerts
        .iter()
        .map(|a| a.seq)
        .chain(picked.cancelled.iter().copied())
    {
        if !st.kept.delivered.contains(&(seq as u64)) {
            st.kept.delivered.push(seq as u64);
        }
    }
    let from = st.kept.delivered.len().saturating_sub(KEPT_DELIVERED);
    st.kept.delivered.drain(..from);
    // The cursor stays before an event held (it is read again next time)
    let wait = picked
        .held
        .iter()
        .map(|n| *n as u64)
        .filter(|n| *n > after)
        .min();
    st.kept.cursor = Some(wait.map_or(last, |n| after.max(n - 1)));
    for n in &notes {
        show(st, n.title.clone(), n.body.clone());
    }
    !notes.is_empty()
}

/** The view was taken again, or a reminder's time came (the window's thread): the time reminders planned again, those due shown,
 * and the timer set for the next one (or stopped) */
pub fn replan() {
    let job = crate::notify_job();
    let now = crate::now_ms() as f64;
    let generation = format!("{:016x}", job.generation);
    let planned = if job.live {
        with(job.generation, &job.server, |st| {
            // Limit alerts off: the cursor is forgotten (turned on again, they start from then)
            if !job.alerts {
                st.kept.cursor = None;
            }
            let plan = match (&job.view, job.reminders) {
                (Some(v), true) => reminder_plan(v, now, &TimeZone::system()),
                _ => Vec::new(),
            };
            reconcile(st, &plan, now, job.reminders, &generation)
        })
    } else {
        // Not live: nothing is planned, and what was read is not followed any more
        lock().as_mut().map(|st| {
            edit(st, |st| {
                st.kept.cursor = None;
                reconcile(st, &[], now, false, &generation)
            })
        })
    };
    let (next, shown) = planned.unwrap_or((None, false));
    crate::tray::remind_in(next.map(|at| at - now));
    if shown {
        crate::tray::post_notify();
    }
}

/** The reminders kept and the plan put together: one still planned keeps its identifier (and is never shown twice in its cycle),
 * one no longer planned goes (unless its time has just come: a reset reminder leaves the plan at its own time), those due are
 * shown. With reminders off, only those shown stay. The next time one is due, and whether one was shown */
fn reconcile(
    st: &mut State,
    plan: &[Planned],
    now: f64,
    on: bool,
    generation: &str,
) -> (Option<f64>, bool) {
    let prev = std::mem::take(&mut st.kept.reminders);
    let mut used = vec![false; prev.len()];
    let mut out: Vec<Timed> = Vec::new();
    // Only times that can be kept (a reset time unread is not one)
    for item in plan
        .iter()
        .filter(|p| p.cycle.is_finite() && p.fire_at.is_finite())
    {
        let key = (
            item.kind,
            item.provider,
            item.window_id.as_str(),
            item.cycle,
        );
        // Another account's reminder is never taken over
        let found = prev.iter().enumerate().position(|(i, r)| {
            !used[i]
                && same_reminder(r.key(), key)
                && (item.boundary.is_none() || r.boundary == item.boundary)
        });
        match found {
            Some(i) => {
                used[i] = true;
                let r = &prev[i];
                out.push(if r.fired {
                    r.clone()
                } else {
                    Timed::of(r.id.clone(), item)
                });
            }
            None => out.push(Timed::of(reminder_id(generation, item, &run_mark()), item)),
        }
    }
    for (i, r) in prev.into_iter().enumerate() {
        if used[i] {
            continue;
        }
        let keep = if r.fired {
            r.fire_at > now - NOTIFY_KEEP_MS
        } else {
            on && r.fire_at <= now + DUE_SLACK_MS && r.fire_at > now - REMINDER_WAIT_MS
        };
        if keep {
            out.push(r);
        }
    }
    let mut shown = false;
    for r in out
        .iter_mut()
        .filter(|r| !r.fired && r.fire_at <= now + DUE_SLACK_MS)
    {
        r.fired = true;
        shown = true;
        show(st, r.title.clone(), r.body.clone());
    }
    // Every one waiting, then those shown, the latest first
    out.sort_by(|a, b| a.fired.cmp(&b.fired).then(b.fire_at.total_cmp(&a.fire_at)));
    out.truncate(KEPT_REMINDERS);
    let next = out
        .iter()
        .filter(|r| !r.fired)
        .map(|r| r.fire_at)
        .reduce(f64::min);
    st.kept.reminders = out;
    (next, shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::week::{sanitize_events, Events};
    use serde_json::json;

    const NOW: f64 = 1_794_834_300_000.0;
    const MIN: f64 = 60_000.0;

    fn state() -> State {
        State {
            generation: 1,
            kept: Kept::fresh("https://a.example"),
            unsaved: false,
            waiting: VecDeque::new(),
        }
    }

    fn planned(kind: &'static str, window: &str, cycle: f64, fire_at: f64) -> Planned {
        Planned {
            kind,
            provider: "claude",
            window_id: window.into(),
            cycle,
            fire_at,
            boundary: Some("#0".into()),
            title: "Claude · 5h limit".into(),
            body: format!("{kind} at {fire_at}"),
        }
    }

    #[test]
    fn a_reminder_is_shown_once_in_its_cycle_and_keeps_its_identifier() {
        let mut st = state();
        let cycle = NOW + 120.0 * MIN;
        let item = planned("runout", "five_hour", cycle, NOW + 30.0 * MIN);
        let (next, shown) = reconcile(
            &mut st,
            std::slice::from_ref(&item),
            NOW,
            true,
            "0000000000000001",
        );
        assert_eq!((next, shown), (Some(NOW + 30.0 * MIN), false));
        let id = st.kept.reminders[0].id.clone();
        assert!(id.starts_with("headroom.0000000000000001.runout.claude.five_hour."));
        // The forecast moves: the same reminder, a new time
        let moved = planned("runout", "five_hour", cycle + 2.0 * MIN, NOW + 20.0 * MIN);
        let (next, _) = reconcile(
            &mut st,
            std::slice::from_ref(&moved),
            NOW,
            true,
            "0000000000000001",
        );
        assert_eq!(next, Some(NOW + 20.0 * MIN));
        assert_eq!(st.kept.reminders[0].id, id);
        // Its time: shown, then never again in the cycle
        let at = NOW + 20.0 * MIN;
        let (next, shown) = reconcile(&mut st, std::slice::from_ref(&moved), at, true, "x");
        assert_eq!((next, shown), (None, true));
        assert_eq!(st.waiting.len(), 1);
        let again = planned("runout", "five_hour", cycle, at + 5.0 * MIN);
        let (next, shown) = reconcile(&mut st, &[again], at + MIN, true, "x");
        assert_eq!((next, shown), (None, false));
        assert_eq!(st.kept.reminders.len(), 1);
        assert!(st.kept.reminders[0].fired && st.kept.reminders[0].id == id);
    }

    #[test]
    fn a_reset_reminder_is_shown_as_it_leaves_the_plan() {
        let mut st = state();
        let reset = NOW + 60.0 * MIN;
        reconcile(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        // At the reset the view no longer plans it (the limit has reset): it is shown now
        let (next, shown) = reconcile(&mut st, &[], reset + 500.0, true, "g");
        assert_eq!((next, shown), (None, true));
        assert!(st.waiting[0].1.starts_with("back"));
        // Long past its time (the PC slept), one no longer planned isn't shown late
        let mut st = state();
        reconcile(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        let (_, shown) = reconcile(&mut st, &[], reset + 30.0 * MIN, true, "g");
        assert!(!shown && st.kept.reminders.is_empty());
    }

    #[test]
    fn turning_reminders_off_drops_those_planned_and_keeps_those_shown() {
        let mut st = state();
        let a = planned("runout", "five_hour", NOW + 100.0 * MIN, NOW);
        let b = planned("runout", "seven_day", NOW + 900.0 * MIN, NOW + 60.0 * MIN);
        let (next, shown) = reconcile(&mut st, &[a, b], NOW, true, "g");
        assert_eq!((next, shown), (Some(NOW + 60.0 * MIN), true));
        let (next, shown) = reconcile(&mut st, &[], NOW + MIN, false, "g");
        assert_eq!((next, shown), (None, false));
        assert_eq!(st.kept.reminders.len(), 1);
        assert!(st.kept.reminders[0].fired);
        // Shown ones are forgotten after a while
        reconcile(&mut st, &[], NOW + NOTIFY_KEEP_MS + MIN, false, "g");
        assert!(st.kept.reminders.is_empty());
    }

    #[test]
    fn another_accounts_reminder_is_not_taken_over() {
        let mut st = state();
        let cycle = NOW + 100.0 * MIN;
        reconcile(
            &mut st,
            &[planned("runout", "five_hour", cycle, NOW)],
            NOW,
            true,
            "g",
        );
        let other = Planned {
            boundary: Some("2026-11-16T13:05:00.000Z#1".into()),
            ..planned("runout", "five_hour", cycle, NOW + MIN)
        };
        let (_, shown) = reconcile(&mut st, &[other], NOW + MIN, true, "g");
        assert!(shown, "the new account's reminder is its own");
        assert_eq!(st.kept.reminders.len(), 2);
    }

    fn events(list: serde_json::Value, last: u64) -> Events {
        sanitize_events(&json!({ "last_seq": last, "oldest_seq": 1, "events": list })).unwrap()
    }

    fn view() -> View {
        crate::model::sanitize_view(&json!({
            "view_version": 1, "data_version": 1, "claude": null, "codex": null
        }))
        .unwrap()
    }

    fn signed_out(seq: u64) -> serde_json::Value {
        json!({ "seq": seq, "kind": "provider_error", "provider": "gemini", "error_code": "login_required",
            "created_at": "2026-11-16T13:00:00.000Z" })
    }

    #[test]
    fn the_first_read_only_takes_where_the_server_is() {
        let tz = TimeZone::UTC;
        let mut st = state();
        let read = events(json!([signed_out(3)]), 3);
        assert!(!take_events(&mut st, None, &read, &view(), NOW, &tz, true));
        assert_eq!(st.kept.cursor, Some(3));
        assert!(st.waiting.is_empty());
        // Then what is new is told once
        let read = events(json!([signed_out(3), signed_out(4)]), 4);
        assert!(take_events(
            &mut st,
            Some(3),
            &read,
            &view(),
            NOW,
            &tz,
            true
        ));
        assert_eq!(st.kept.cursor, Some(4));
        assert_eq!(st.waiting.len(), 1);
        assert_eq!(st.kept.delivered, vec![4]);
        assert!(!take_events(
            &mut st,
            Some(4),
            &read,
            &view(),
            NOW,
            &tz,
            true
        ));
        assert!(
            !take_events(&mut st, Some(3), &read, &view(), NOW, &tz, true),
            "a cursor that moved"
        );
        assert_eq!(st.waiting.len(), 1);
    }

    #[test]
    fn the_cursor_waits_before_a_held_event() {
        let tz = TimeZone::UTC;
        let mut st = state();
        let reset = NOW - 5.0 * MIN;
        let cycle = "2026-11-16T13:00:00.000Z";
        st.kept.cursor = Some(10);
        st.kept.told.limits.push(crate::notify::Mark {
            list: "limits".into(),
            key: format!("claude.five_hour.{cycle}"),
            at: NOW - 60.0 * MIN,
            event_at: Some(NOW - 60.0 * MIN),
            boundary: Some("#0".into()),
            until: Some(NOW + NOTIFY_KEEP_MS),
        });
        // Its reset reminder is due and not shown yet: the reset event waits for it
        st.kept.reminders.push(Timed {
            id: "headroom.0000000000000001.back.claude.all.1.07c8788668f88a0c.0123abcd".into(),
            kind: "back".into(),
            provider: "claude".into(),
            window_id: "five_hour".into(),
            cycle: reset,
            fire_at: reset,
            boundary: Some("#0".into()),
            fired: false,
            title: String::new(),
            body: String::new(),
        });
        let read = events(
            json!([{ "seq": 12, "kind": "reset", "provider": "claude", "window_id": "five_hour", "label": "five_hour",
                "cycle": cycle, "created_at": "2026-11-16T13:04:00.000Z", "confirmed": true, "boundary": "#0" },
                signed_out(13)]),
            13,
        );
        assert!(take_events(
            &mut st,
            Some(10),
            &read,
            &view(),
            NOW,
            &tz,
            true
        ));
        assert_eq!(st.kept.cursor, Some(11), "read again from before the reset");
        assert_eq!(st.kept.delivered, vec![13]);
        assert_eq!(st.waiting.len(), 1);
    }
}
