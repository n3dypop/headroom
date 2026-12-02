//! The notifications while the app runs, in live mode only (not the sample, not before the server is set), shown as the tray icon's
//! balloons (tray.rs). Both kinds can be turned off in Settings > Notifications:
//! - limit alerts: right after each view read that worked (no reads of their own), the server's new events are read and the
//!   widget's rules (notify.rs) choose what to tell. The first read for new settings only takes the server's last number (what
//!   happened before isn't told); a read that fails changes nothing
//! - time reminders: planned from the view each time a new one is taken (or the settings change), with one timer on the tray's
//!   window for the earliest (only while one is planned); each is shown once in its cycle, and only up to 10 minutes late
//!
//! What was told is kept in notify.json beside the settings file (the cursor and the server it is for, the cycles told, the
//! reminders, the events shown, the alerts not shown yet; never a token), written when it changes (off the state's lock;
//! one that failed is written again with the next read, and when the app quits). New settings start a fresh state (a new token for
//! the same server keeps the reminders shown, the cycles told and the events shown).

use crate::model::View;
use crate::notify::{
    alert_notifications, reminder_id, reminder_plan, same_reminder, select_alerts, Opts, Planned,
    Record, Told, ALERT_MAX_AGE_MINUTES, NOTIFY_KEEP_MS, REMINDER_WAIT_MS,
};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    /** Waits for a new view before it may be shown: one not shown before the app quit (planned again), or one whose time passed
     * long ago (the PC slept). A new view that still plans it shows it, worded from that view; one that no longer does drops it */
    #[serde(default)]
    held: bool,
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
            held: false,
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
    /** Notifications not shown yet (one at a time), so quitting meanwhile doesn't lose them: an alert is shown at the next start, a
     * reminder is planned again */
    #[serde(default)]
    waiting: VecDeque<Notice>,
}

impl Kept {
    fn fresh(server: &str) -> Kept {
        Kept {
            server: server.to_string(),
            ..Kept::default()
        }
    }

    /** Only what could have been written here, and no more than kept. Of the notifications not shown before the app quit, an
     * alert stays to be shown (unless the widget would no longer tell it); a reminder is not shown as it was but planned again,
     * so its time, its account and the forecast are judged anew (one past REMINDER_WAIT_MS goes unshown). So is one whose time came
     * while the app wasn't running: it waits for the first view, not shown as it was planned */
    fn checked(mut self, now: f64) -> Kept {
        let unshown: HashSet<String> = self
            .waiting
            .iter()
            .filter_map(|n| n.reminder.clone())
            .collect();
        for r in &mut self.reminders {
            if unshown.contains(&r.id) {
                r.fired = false;
                r.held = true;
            } else if !r.fired && r.fire_at <= now {
                r.held = true;
            }
        }
        // A warning ("~15 min left") is not shown later as it was worded: only what happened (a limit reached, a reset, a stop), the
        // words for those alone where a notification had both
        for n in &mut self.waiting {
            if n.warning {
                if let Some((title, body)) = n.facts.take() {
                    (n.title, n.body, n.warning) = (title, body, false);
                }
            }
        }
        self.waiting.retain(|n| {
            n.alert
                && !n.warning
                && n.at.is_finite()
                && n.at <= now
                && now - n.at <= ALERT_MAX_AGE_MINUTES * 60_000.0
        });
        self.waiting.truncate(MAX_WAITING);
        // Numbers past what the server writes (a file edited by hand): none
        const SAFE: u64 = 9_007_199_254_740_991;
        self.cursor = self.cursor.filter(|c| *c <= SAFE);
        self.delivered.retain(|n| *n <= SAFE);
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

/** A notification waiting to be shown: a limit alert's or a time reminder's, and when it was queued */
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    alert: bool,
    pub title: String,
    pub body: String,
    #[serde(default)]
    at: f64,
    /** A time reminder's identifier */
    #[serde(default)]
    reminder: Option<String>,
    /** An alert that warns of what is to come (its words hold only now) */
    #[serde(default)]
    warning: bool,
    /** For one that also tells what happened: the words of that alone (title, body), shown instead after a restart */
    #[serde(default)]
    facts: Option<(String, String)>,
}

struct State {
    /** The settings' generation it is for: a read or a plan for other settings is not taken */
    generation: u64,
    kept: Kept,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/** Counts the state's changes (under its lock), so a copy written late never replaces a newer one */
static CHANGES: AtomicU64 = AtomicU64::new(0);
/** The change last written */
static WRITTEN: Mutex<u64> = Mutex::new(0);
/** The last write failed: the state is written again at the next chance */
static UNSAVED: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/** A change of the state to write: its number and a copy */
type Change = Option<(u64, Kept)>;

fn change_of(k: &Kept) -> Change {
    Some((CHANGES.fetch_add(1, Ordering::SeqCst) + 1, k.clone()))
}

/** Writes a change (outside the state's lock), unless a newer one was written. One that fails is written again with the next
 * use of the state (each read), or when the app quits */
fn write_out(change: Change) {
    let Some((n, kept)) = change else { return };
    let mut last = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    if n > *last {
        UNSAVED.store(!save(&kept), Ordering::SeqCst);
        *last = n;
    }
}

/** The state as it is, written when the last write failed */
fn retry_of(st: &State) -> Change {
    if UNSAVED.load(Ordering::SeqCst) {
        change_of(&st.kept)
    } else {
        None
    }
}

/** The app is quitting: a write that failed (also one under way now) is tried once more */
pub fn flush() {
    drop(WRITTEN.lock().unwrap_or_else(|e| e.into_inner()));
    let change = lock().as_ref().and_then(retry_of);
    write_out(change);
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
        .map_or_else(
            || Kept::fresh(server),
            |k| k.checked(crate::now_ms() as f64),
        )
}

/** Whether it was written (true in the tests, which write nothing) */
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

/** Changes the state: what it returns, and the change to write when it changed */
fn edit<R>(st: &mut State, f: impl FnOnce(&mut State) -> R) -> (R, Change) {
    let before = st.kept.clone();
    let r = f(st);
    let change = if st.kept != before {
        change_of(&st.kept)
    } else {
        None
    };
    (r, change)
}

/** The state of these settings (read from the file the first time), or None when it is another generation's. Written after, when
 * it changed */
fn with<R>(generation: u64, server: &str, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let (r, change, left) = {
        let mut s = lock();
        let loaded = s.is_none();
        let st = s.get_or_insert_with(|| State {
            generation,
            kept: load(server),
        });
        // Notifications left from before the app quit are shown now
        let left = loaded && !st.kept.waiting.is_empty();
        if st.generation != generation || st.kept.server != server {
            return None;
        }
        let (r, change) = edit(st, f);
        (r, change.or_else(|| retry_of(st)), left)
    };
    write_out(change);
    if left {
        crate::tray::post_notify();
    }
    Some(r)
}

/** New settings (a server or a token): a fresh state for them, and nothing waiting from the earlier ones. A new token for the same
 * server keeps what was shown (the reminders, the cycles told, the events), so none is shown twice */
pub fn forget(generation: u64, server: &str) {
    let change = {
        let mut s = lock();
        let kept = match s.as_ref() {
            Some(st) => fresh_after(&st.kept, server),
            None => fresh_after(&load(server), server),
        };
        let change = change_of(&kept);
        *s = Some(State { generation, kept });
        change
    };
    write_out(change);
}

/** A fresh state for a server after `prev`: what was shown (the reminders, the cycles told, the events) is kept when it is the
 * same server */
fn fresh_after(prev: &Kept, server: &str) -> Kept {
    if prev.server != server {
        return Kept::fresh(server);
    }
    Kept {
        reminders: prev.reminders.iter().filter(|r| r.fired).cloned().collect(),
        told: prev.told.clone(),
        delivered: prev.delivered.clone(),
        ..Kept::fresh(server)
    }
}

/** The next notification to show, if any (it leaves the file too) */
pub fn next() -> Option<Notice> {
    let (n, change) = {
        let mut s = lock();
        let st = s.as_mut()?;
        edit(st, |st| st.kept.waiting.pop_front())
    };
    write_out(change);
    n
}

/** A notification that couldn't be shown: first again, for when the icon is back in the tray */
pub fn put_back(n: Notice) {
    let change = {
        let mut s = lock();
        let Some(st) = s.as_mut() else { return };
        edit(st, |st| {
            st.kept.waiting.push_front(n);
            st.kept.waiting.truncate(MAX_WAITING);
        })
        .1
    };
    write_out(change);
}

/** A switch turned off: what of its kind still waits isn't shown either */
fn keep_waiting(st: &mut State, alerts: bool, reminders: bool) {
    st.kept
        .waiting
        .retain(|n| if n.alert { alerts } else { reminders });
}

/** Queues a notification: an alert (`reminder` None; `warning` when it warns of what is to come, with `facts` the words of what
 * else it tells) or a time reminder's */
fn show(
    st: &mut State,
    reminder: Option<String>,
    warning: bool,
    facts: Option<(String, String)>,
    title: String,
    body: String,
) {
    if st.kept.waiting.len() < MAX_WAITING {
        st.kept.waiting.push_back(Notice {
            alert: reminder.is_none(),
            title,
            body,
            at: crate::now_ms() as f64,
            reminder,
            warning,
            facts,
        });
    }
}

/** A run mark of 8 hex digits: a reminder planned again gets an identifier of its own */
fn run_mark() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(crate::now_ms());
    format!("{:08x}", h.finish() as u32)
}

/** Right after a view read that worked (the reader's thread): the new events read and told, with the switches as they are now
 * (one turned on during the view's read counts) */
pub fn after_read(generation: u64, server: &str, token: &str, view: &View) {
    let alerts = crate::prefs().notify_alerts;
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
    // The switches as they are now (changed during the read: a warning is chosen by the time reminders' switch it will meet; read
    // before the state's lock, never inside it)
    let prefs = crate::prefs();
    if !prefs.notify_alerts {
        return;
    }
    let reminders = prefs.notify_reminders;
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
    // The warnings among them (told once per cycle, as "warned"), and the notifications of the rest alone (kept with a notification
    // that has both, for after a restart)
    let is_warning = |a: &crate::notify::Alert| a.mark.as_ref().is_some_and(|m| m.list == "warned");
    let warnings: Vec<f64> = picked
        .alerts
        .iter()
        .filter(|a| is_warning(a))
        .map(|a| a.seq)
        .collect();
    let facts: Vec<crate::notify::Alert> = picked
        .alerts
        .iter()
        .filter(|a| !is_warning(a))
        .cloned()
        .collect();
    let fact_notes = alert_notifications(&facts);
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
        let warning = n.seqs.iter().any(|s| warnings.contains(s));
        let rest = warning
            .then(|| fact_notes.iter().find(|f| f.provider == n.provider))
            .flatten()
            .map(|f| (f.title.clone(), f.body.clone()));
        show(st, None, warning, rest, n.title.clone(), n.body.clone());
    }
    !notes.is_empty()
}

/** What the reminders were last planned from: in live mode, the settings' generation, the server, the view's data version, and
 * the two switches */
type Basis = (bool, u64, String, Option<u64>, bool, bool);

thread_local! {
    static LAST: RefCell<Option<Basis>> = const { RefCell::new(None) };
}

/** The notch took the state again (the window's thread): the reminders planned again only when what they go by changed (a new
 * view, other settings or switches), not on every redraw */
pub fn changed() {
    let job = crate::notify_job();
    let basis = basis_of(&job);
    if LAST.with(|l| l.borrow().as_ref() == Some(&basis)) {
        return;
    }
    plan_from(job);
}

/** A reminder's time came (the window's thread): planned again now */
pub fn replan() {
    plan_from(crate::notify_job());
}

fn basis_of(job: &crate::NotifyJob) -> Basis {
    (
        job.live,
        job.generation,
        job.server.clone(),
        job.view.as_ref().map(|v| v.data_version),
        job.alerts,
        job.reminders,
    )
}

/** The time reminders planned again, those due shown, and the timer set for the next one (or stopped) */
fn plan_from(job: crate::NotifyJob) {
    // A view not planned from before (a reminder long overdue is planned again only from one: its time came while the PC slept)
    let version = job.view.as_ref().map(|v| v.data_version);
    let fresh = LAST.with(|l| l.borrow().as_ref().map(|b| b.3)) != Some(version);
    LAST.with(|l| *l.borrow_mut() = Some(basis_of(&job)));
    let now = crate::now_ms() as f64;
    // The settings' generation and the server, as 16 hex digits (identifiers of two servers' reminders never meet)
    let generation =
        crate::notify::account_mark(Some(&format!("{}#{}", job.server, job.generation)));
    let planned = if job.live {
        with(job.generation, &job.server, |st| {
            // Limit alerts off: the cursor is forgotten (turned on again, they start from then)
            if !job.alerts {
                st.kept.cursor = None;
            }
            keep_waiting(st, job.alerts, job.reminders);
            // No view yet (just started, not read): the plan isn't known, so the reminders stay as they were
            let plan = match (&job.view, job.reminders) {
                (Some(v), true) => Some(reminder_plan(v, now, &TimeZone::system())),
                (None, true) => None,
                (_, false) => Some(Vec::new()),
            };
            // A provider whose account switched since a reset reminder was planned: that reminder was for the other account
            let switched = |r: &Timed| {
                let current = job.view.as_ref().and_then(|v| v.boundary(&r.provider));
                matches!((r.boundary.as_deref(), current), (Some(a), Some(b)) if a != b)
            };
            reconcile(
                st,
                plan.as_deref(),
                now,
                job.reminders,
                &generation,
                &switched,
                fresh,
            )
        })
    } else {
        // Not live: nothing is planned or shown, and what was read is not followed any more
        let (planned, change) = match lock().as_mut() {
            Some(st) => {
                let (r, change) = edit(st, |st| {
                    st.kept.waiting.clear();
                    st.kept.cursor = None;
                    reconcile(st, Some(&[]), now, false, &generation, &|_| false, true)
                });
                (Some(r), change)
            }
            None => (None, None),
        };
        write_out(change);
        planned
    };
    let (next, shown) = planned.unwrap_or((None, false));
    crate::tray::remind_in(next.map(|at| at - now));
    if shown {
        crate::tray::post_notify();
    }
}

/** The reminders kept and the plan put together: one still planned keeps its identifier (and is never shown twice in its cycle),
 * one no longer planned goes (but a reset reminder whose time has just come is shown: it leaves the plan at its own time), those
 * due are shown. With the plan unknown (None), those kept stay as they were (one held waits for a view). A due one is shown only
 * up to REMINDER_WAIT_MS past its time; later (the PC slept, Headroom wasn't running) it goes without being shown, unless a new
 * view (`fresh`) still plans it (then it is shown now, worded from that view). With reminders off, only those shown stay. The
 * next time one is due, and whether one was shown */
fn reconcile(
    st: &mut State,
    plan: Option<&[Planned]>,
    now: f64,
    on: bool,
    generation: &str,
    switched: &dyn Fn(&Timed) -> bool,
    fresh: bool,
) -> (Option<f64>, bool) {
    let prev = std::mem::take(&mut st.kept.reminders);
    let mut used = vec![false; prev.len()];
    let mut out: Vec<Timed> = Vec::new();
    // Only times that can be kept (a reset time unread is not one)
    for item in plan
        .unwrap_or(&[])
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
                // Waiting for a new view (held, or long past its time) and this isn't one: it waits on, as it was
                if !r.fired && !fresh && (r.held || r.fire_at <= now - REMINDER_WAIT_MS) {
                    out.push(Timed {
                        held: true,
                        ..r.clone()
                    });
                    continue;
                }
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
        let due = r.fire_at <= now + DUE_SLACK_MS;
        let keep = if r.fired {
            r.fire_at > now - NOTIFY_KEEP_MS
        } else if !on {
            false
        } else if plan.is_none() || (r.held && !fresh) {
            // No view yet, or one held and this view isn't new: as it was
            true
        } else {
            // A run-out reminder no longer planned is not shown (the forecast eased), nor another account's reset
            r.kind == "back" && due && !switched(&r)
        };
        if keep {
            // Judged against a new view now: no longer held
            out.push(Timed {
                held: r.held && !r.fired && (plan.is_none() || !fresh),
                ..r
            });
        }
    }
    // Too late to be shown: dropped, not counted as shown (one held waits for a new view, but not for ever)
    out.retain(|r| {
        r.fired
            || r.fire_at > now - REMINDER_WAIT_MS
            || (r.held && r.fire_at > now - NOTIFY_KEEP_MS)
    });
    let mut shown = false;
    for r in out
        .iter_mut()
        .filter(|r| !r.fired && !r.held && r.fire_at <= now + DUE_SLACK_MS)
    {
        r.fired = true;
        shown = true;
        show(
            st,
            Some(r.id.clone()),
            false,
            None,
            r.title.clone(),
            r.body.clone(),
        );
    }
    // Every one waiting, then those shown, the latest first
    out.sort_by(|a, b| a.fired.cmp(&b.fired).then(b.fire_at.total_cmp(&a.fire_at)));
    out.truncate(KEPT_REMINDERS);
    let next = out
        .iter()
        .filter(|r| !r.fired && !r.held)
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
        }
    }

    #[test]
    fn a_switch_turned_off_drops_what_of_its_kind_waits() {
        let mut st = state();
        show(&mut st, None, false, None, "a".into(), "alert".into());
        show(
            &mut st,
            Some("x".into()),
            false,
            None,
            "r".into(),
            "reminder".into(),
        );
        keep_waiting(&mut st, true, false);
        assert_eq!(st.kept.waiting.len(), 1);
        assert!(st.kept.waiting[0].alert);
        keep_waiting(&mut st, false, true);
        assert!(st.kept.waiting.is_empty());
    }

    #[test]
    fn a_file_edited_by_hand_is_taken_safely() {
        let k: Kept = serde_json::from_value(json!({
            "server": "https://a.example", "cursor": 18_446_744_073_709_551_615u64,
            "delivered": [3, 18_446_744_073_709_551_615u64],
            "reminders": [{ "id": "x", "kind": "other", "provider": "claude", "window_id": "five_hour", "cycle": 1, "fire_at": 1 }]
        }))
        .unwrap();
        let k = k.checked(NOW);
        assert_eq!(
            (k.cursor, k.delivered, k.reminders.len()),
            (None, vec![3], 0)
        );
        // Notifications not shown before the app quit: an alert is shown after, unless it waited too long; a reminder is planned
        // again (not shown as it was)
        let k: Kept = serde_json::from_value(json!({
            "server": "https://a.example",
            "reminders": [
                { "id": "r1", "kind": "back", "provider": "claude", "window_id": "five_hour", "cycle": NOW, "fire_at": NOW, "fired": true },
                { "id": "r2", "kind": "back", "provider": "codex", "window_id": "five_hour", "cycle": NOW, "fire_at": NOW, "fired": true }
            ],
            "waiting": [
                { "alert": true, "title": "a", "body": "recent alert", "at": NOW - 60.0 * MIN },
                { "alert": true, "title": "a", "body": "old alert", "at": NOW - 13.0 * 60.0 * MIN },
                { "alert": false, "title": "r", "body": "reminder", "at": NOW - 5.0 * MIN, "reminder": "r1" },
                { "alert": true, "warning": true, "title": "a", "body": "~15 min left", "at": NOW - 5.0 * MIN },
                { "alert": true, "warning": true, "title": "a", "body": "reached, and ~15 min left", "at": NOW - 5.0 * MIN, "facts": ["a", "reached"] },
                { "alert": true, "title": "a", "body": "no time" }
            ]
        }))
        .unwrap();
        let k = k.checked(NOW);
        let bodies: Vec<&str> = k.waiting.iter().map(|n| n.body.as_str()).collect();
        assert_eq!(bodies, ["recent alert", "reached"]);
        let fired: Vec<(&str, bool)> = k
            .reminders
            .iter()
            .map(|r| (r.id.as_str(), r.fired))
            .collect();
        assert_eq!(fired, [("r1", false), ("r2", true)]);
        // Not numbers where numbers go: the file isn't taken (a fresh state), never a panic
        assert!(serde_json::from_value::<Kept>(json!({ "cursor": -1 })).is_err());
        assert!(serde_json::from_value::<Kept>(json!({ "cursor": 1.5 })).is_err());
    }

    /** Put together with a known plan */
    fn rec(
        st: &mut State,
        plan: &[Planned],
        now: f64,
        on: bool,
        generation: &str,
    ) -> (Option<f64>, bool) {
        reconcile(st, Some(plan), now, on, generation, &|_| false, true)
    }

    #[test]
    fn with_no_view_yet_the_reminders_stay_and_the_due_ones_are_shown() {
        let mut st = state();
        let reset = NOW + 60.0 * MIN;
        let back = planned("back", "five_hour", reset, reset);
        let soon = planned("runout", "seven_day", NOW + 900.0 * MIN, NOW + 30.0 * MIN);
        rec(&mut st, &[back, soon], NOW, true, "g");
        // Started again just after the reset, before the first read: the reset one is shown with its words; the run-out one,
        // 35 minutes late, goes without being shown
        let later = reset + 5.0 * MIN;
        let (next, shown) = reconcile(&mut st, None, later, true, "g", &|_| false, true);
        assert!(shown);
        assert_eq!(next, None);
        assert_eq!(st.kept.waiting.len(), 1);
        assert!(st.kept.waiting[0].body.starts_with("back") && !st.kept.waiting[0].alert);
        assert_eq!(st.kept.reminders.len(), 1, "only the one shown is kept");
        // Started more than 10 minutes after it: not shown, and not counted as shown
        let mut st = state();
        rec(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        let (next, shown) = reconcile(
            &mut st,
            None,
            reset + 11.0 * MIN,
            true,
            "g",
            &|_| false,
            true,
        );
        assert_eq!((next, shown), (None, false));
        assert!(st.kept.reminders.is_empty() && st.kept.waiting.is_empty());
        // Before either is due, both stay as they were
        let mut st = state();
        rec(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        let id = st.kept.reminders[0].id.clone();
        let (next, shown) = reconcile(&mut st, None, NOW + MIN, true, "g", &|_| false, true);
        assert_eq!((next, shown), (Some(reset), false));
        assert_eq!(st.kept.reminders[0].id, id);
        // Reminders off: dropped even then
        let (next, _) = reconcile(&mut st, None, NOW + MIN, false, "g", &|_| false, true);
        assert_eq!(next, None);
        assert!(st.kept.reminders.is_empty());
    }

    #[test]
    fn a_run_out_reminder_no_longer_planned_is_not_shown() {
        let mut st = state();
        let at = NOW + 20.0 * MIN;
        rec(
            &mut st,
            &[planned("runout", "five_hour", NOW + 100.0 * MIN, at)],
            NOW,
            true,
            "g",
        );
        // At its time the forecast eased: it goes
        let (next, shown) = rec(&mut st, &[], at + 500.0, true, "g");
        assert_eq!((next, shown), (None, false));
        assert!(st.kept.reminders.is_empty() && st.kept.waiting.is_empty());
    }

    #[test]
    fn a_new_token_for_the_same_server_keeps_the_reminders_shown() {
        let mut st = state();
        let item = planned("runout", "five_hour", NOW + 100.0 * MIN, NOW);
        let other = planned("runout", "seven_day", NOW + 900.0 * MIN, NOW + 60.0 * MIN);
        rec(&mut st, &[item.clone(), other], NOW, true, "g");
        st.kept.cursor = Some(9);
        // The same server: the one shown stays (the one waiting is planned again), the rest starts afresh
        let mut again = State {
            kept: fresh_after(&st.kept, "https://a.example"),
            ..state()
        };
        assert_eq!(again.kept.cursor, None);
        assert_eq!(again.kept.reminders.len(), 1);
        let (_, shown) = rec(
            &mut again,
            std::slice::from_ref(&item),
            NOW + MIN,
            true,
            "g",
        );
        assert!(!shown, "not shown twice in its cycle");
        // What was told and shown stays too
        st.kept.delivered = vec![4, 5];
        st.kept.told.limits.push(crate::notify::Mark {
            list: "limits".into(),
            key: "claude.five_hour".into(),
            at: NOW,
            event_at: None,
            boundary: None,
            until: Some(NOW + 60.0 * MIN),
        });
        let kept = fresh_after(&st.kept, "https://a.example");
        assert_eq!((kept.delivered.len(), kept.told.limits.len()), (2, 1));
        // Another server: nothing kept
        assert!(fresh_after(&st.kept, "https://b.example")
            .reminders
            .is_empty());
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
        let (next, shown) = rec(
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
        let (next, _) = rec(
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
        let (next, shown) = rec(&mut st, std::slice::from_ref(&moved), at, true, "x");
        assert_eq!((next, shown), (None, true));
        assert_eq!(st.kept.waiting.len(), 1);
        let again = planned("runout", "five_hour", cycle, at + 5.0 * MIN);
        let (next, shown) = rec(&mut st, &[again], at + MIN, true, "x");
        assert_eq!((next, shown), (None, false));
        assert_eq!(st.kept.reminders.len(), 1);
        assert!(st.kept.reminders[0].fired && st.kept.reminders[0].id == id);
    }

    #[test]
    fn a_reminder_unshown_when_the_app_quit_waits_for_a_view() {
        let mut st = state();
        let reset = NOW + 60.0 * MIN;
        rec(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        let (_, shown) = rec(&mut st, &[], reset + 500.0, true, "g");
        assert!(shown);
        // The app quit before it was shown: planned again, held until a view is read
        let k: Kept = serde_json::from_value(serde_json::to_value(&st.kept).unwrap()).unwrap();
        let mut st = State {
            kept: k.checked(reset + 2.0 * MIN),
            ..state()
        };
        assert!(st.kept.waiting.is_empty() && !st.kept.reminders[0].fired);
        let (next, shown) = reconcile(
            &mut st,
            None,
            reset + 2.0 * MIN,
            true,
            "g",
            &|_| false,
            true,
        );
        assert_eq!(
            (next, shown),
            (None, false),
            "no view yet: held, and no timer for it"
        );
        // Another restart before a view: still held
        let k: Kept = serde_json::from_value(serde_json::to_value(&st.kept).unwrap()).unwrap();
        st.kept = k.checked(reset + 2.5 * MIN);
        assert!(st.kept.reminders[0].held);
        let (next, shown) = reconcile(
            &mut st,
            None,
            reset + 2.5 * MIN,
            true,
            "g",
            &|_| false,
            true,
        );
        assert_eq!((next, shown), (None, false));
        // The first view: judged against it (here still due, the same account)
        let (_, shown) = rec(&mut st, &[], reset + 3.0 * MIN, true, "g");
        assert!(shown);
    }

    #[test]
    fn a_reminder_due_while_the_app_was_closed_waits_for_a_view() {
        let item = planned("runout", "five_hour", NOW + 100.0 * MIN, NOW);
        let mut st = state();
        rec(
            &mut st,
            std::slice::from_ref(&item),
            NOW - 2.0 * MIN,
            true,
            "g",
        );
        // The app quit before its time and starts again after it: not shown as planned before a view is read
        let k: Kept = serde_json::from_value(serde_json::to_value(&st.kept).unwrap()).unwrap();
        let mut st = State {
            kept: k.checked(NOW + 8.0 * MIN),
            ..state()
        };
        let (next, shown) = reconcile(&mut st, None, NOW + 8.0 * MIN, true, "g", &|_| false, true);
        assert_eq!((next, shown), (None, false));
        // The first view still plans it: shown now, worded from that view
        let mut now = item.clone();
        now.fire_at = NOW + 9.0 * MIN;
        let (_, shown) = rec(
            &mut st,
            std::slice::from_ref(&now),
            NOW + 9.0 * MIN,
            true,
            "g",
        );
        assert!(shown);
    }

    #[test]
    fn a_reminder_long_overdue_is_planned_again_only_from_a_new_view() {
        let item = planned("runout", "five_hour", NOW + 100.0 * MIN, NOW);
        let mut late = item.clone();
        late.fire_at = NOW + 12.0 * MIN;
        // The PC slept through it; the timer comes first, with the view from before
        let mut st = state();
        rec(&mut st, std::slice::from_ref(&item), NOW - MIN, true, "g");
        for at in [NOW + 12.0 * MIN, NOW + 20.0 * MIN] {
            let (next, shown) = reconcile(
                &mut st,
                Some(std::slice::from_ref(&late)),
                at,
                true,
                "g",
                &|_| false,
                false,
            );
            // Not shown, and kept (held) so a later plan from the same view doesn't take it for a new one
            assert_eq!((next, shown), (None, false));
            assert!(st.kept.reminders.len() == 1 && st.kept.reminders[0].held);
        }
        // Then a new view that still plans it: shown now
        let (_, shown) = rec(
            &mut st,
            std::slice::from_ref(&late),
            NOW + 21.0 * MIN,
            true,
            "g",
        );
        assert!(shown && !st.kept.reminders[0].held);
        // A new view still plans it: shown now
        let mut st = state();
        rec(&mut st, std::slice::from_ref(&item), NOW - MIN, true, "g");
        let (_, shown) = rec(
            &mut st,
            std::slice::from_ref(&late),
            NOW + 12.0 * MIN,
            true,
            "g",
        );
        assert!(shown);
    }

    #[test]
    fn a_reset_reminder_is_shown_as_it_leaves_the_plan() {
        let mut st = state();
        let reset = NOW + 60.0 * MIN;
        rec(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        // Another account's (the provider switched since): not shown
        let mut other = State {
            kept: st.kept.clone(),
            ..state()
        };
        let (_, shown) = reconcile(
            &mut other,
            Some(&[]),
            reset + 500.0,
            true,
            "g",
            &|r| r.boundary.as_deref() != Some("#1"),
            true,
        );
        assert!(!shown && other.kept.waiting.is_empty());
        // At the reset the view no longer plans it (the limit has reset): it is shown now
        let (next, shown) = rec(&mut st, &[], reset + 500.0, true, "g");
        assert_eq!((next, shown), (None, true));
        assert!(st.kept.waiting[0].body.starts_with("back"));
        // Long past its time (the PC slept), one no longer planned isn't shown late
        let mut st = state();
        rec(
            &mut st,
            &[planned("back", "five_hour", reset, reset)],
            NOW,
            true,
            "g",
        );
        let (_, shown) = rec(&mut st, &[], reset + 30.0 * MIN, true, "g");
        assert!(!shown && st.kept.reminders.is_empty());
    }

    #[test]
    fn turning_reminders_off_drops_those_planned_and_keeps_those_shown() {
        let mut st = state();
        let a = planned("runout", "five_hour", NOW + 100.0 * MIN, NOW);
        let b = planned("runout", "seven_day", NOW + 900.0 * MIN, NOW + 60.0 * MIN);
        let (next, shown) = rec(&mut st, &[a, b], NOW, true, "g");
        assert_eq!((next, shown), (Some(NOW + 60.0 * MIN), true));
        let (next, shown) = rec(&mut st, &[], NOW + MIN, false, "g");
        assert_eq!((next, shown), (None, false));
        assert_eq!(st.kept.reminders.len(), 1);
        assert!(st.kept.reminders[0].fired);
        // Shown ones are forgotten after a while
        rec(&mut st, &[], NOW + NOTIFY_KEEP_MS + MIN, false, "g");
        assert!(st.kept.reminders.is_empty());
    }

    #[test]
    fn another_accounts_reminder_is_not_taken_over() {
        let mut st = state();
        let cycle = NOW + 100.0 * MIN;
        rec(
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
        let (_, shown) = rec(&mut st, &[other], NOW + MIN, true, "g");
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
        assert!(st.kept.waiting.is_empty());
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
        assert_eq!(st.kept.waiting.len(), 1);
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
        assert_eq!(st.kept.waiting.len(), 1);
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
            held: false,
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
        assert_eq!(st.kept.waiting.len(), 1);
    }
}
