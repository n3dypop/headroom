//! The Overview's weekly series and events: read from the server only while the Overview is shown, off the window's thread (the
//! view's read is not held up), on a schedule of their own like the view's (5 minutes after a read; after failures in a row 10,
//! 20, then 30), which outlives the window, so closing and opening it again never reads sooner. What was read (a few kilobytes) is
//! kept for the settings it was read for, so the window opened again within the wait shows it; a read under way when the window
//! closes stops before its next request. A series is kept with the account boundary it was read under, so one read under another
//! account is never drawn with the view.

use crate::model::{default_providers, View};
use crate::schedule::Schedule;
use crate::server::ReadError;
use crate::week::{self, Event, Point, TREND_HOURS, TREND_WINDOW};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/** Told to the Overview when a read is over */
pub const WM_APP_WEEK: u32 = WM_APP + 5;

/** What was read: each provider's series with the boundary it was read under, and the events (None: they couldn't be read) */
pub struct Read {
    pub series: Vec<(&'static str, String, Vec<Point>)>,
    pub events: Option<Vec<Event>>,
}

/** Each server's own wait and whether a read of it is under way (moving to another server and back keeps them) */
#[derive(Default)]
struct Wait {
    schedule: Schedule,
    busy: bool,
}

#[derive(Default)]
struct State {
    waits: HashMap<String, Wait>,
    /** What was read, and the settings' generation it was read for (only the generation in use is kept) */
    got: Option<(u64, Read)>,
    /** The settings' generation in use when they last changed: a read for an older one is never kept */
    floor: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/** Moves on when the window closes: a read under way stops before its next request, and what it read is not kept */
static OPEN: AtomicU64 = AtomicU64::new(0);
/** The Overview is shown (its page chosen, the window not minimized): a read stops before its next request when it isn't */
static SHOWN: AtomicBool = AtomicBool::new(false);

/** The Overview was shown or hidden */
pub fn shown(on: bool) {
    SHOWN.store(on, Ordering::SeqCst);
}

/** Reads when the schedule allows it and no read is under way. Live mode only */
pub fn want(hwnd: HWND, view: &Arc<View>) {
    // Only for the view read last (not the values saved before the start, nor one replaced meanwhile: the next drawing asks again)
    if !crate::is_read_view(view) {
        return;
    }
    let Some((generation, url, settings)) = crate::live_job() else {
        return;
    };
    let now = crate::mono_ms();
    let Ok(mut s) = STATE.lock() else { return };
    let st = s.get_or_insert_with(State::default);
    // What was read for other settings is not shown again: it goes at once
    if st.got.as_ref().is_some_and(|(g, _)| *g != generation) {
        st.got = None;
    }
    // Under way, or not yet time (a wait holds for new settings on the same server too)
    let wait = st.waits.entry(url.clone()).or_default();
    if wait.busy || !wait.schedule.may_read(now) {
        return;
    }
    wait.busy = true;
    drop(s);
    let epoch = OPEN.load(Ordering::SeqCst);
    let view = view.clone();
    let to = hwnd.0 as isize;
    std::thread::spawn(move || {
        // Still wanted: the window not closed, the Overview shown, and the settings the ones the read started for (a token removed
        // meanwhile is not used again)
        let open = || {
            OPEN.load(Ordering::SeqCst) == epoch
                && SHOWN.load(Ordering::SeqCst)
                && crate::live_job().is_some_and(|(g, _, _)| g == generation)
        };
        let result = crate::server::read_token(&settings)
            .ok_or(ReadError::NotSetUp)
            .and_then(|token| fetch(&url, &token, &view, &open));
        let now = crate::mono_ms();
        // Taken before the lock below (the state's lock is never held while it waits for this one)
        let current = crate::live_job().map(|(g, _, _)| g);
        if let Ok(mut s) = STATE.lock() {
            if let Some(st) = s.as_mut() {
                let wait = st.waits.entry(url.clone()).or_default();
                wait.busy = false;
                match result {
                    Ok(read) => {
                        wait.schedule.succeeded(now);
                        // Kept only for the settings still in use, and never over a read for newer settings
                        let newer = st.got.as_ref().is_some_and(|(g, _)| *g > generation);
                        if current == Some(generation) && generation >= st.floor && !newer {
                            st.got = Some((generation, read));
                        }
                    }
                    Err(_) => wait.schedule.failed(now),
                }
            }
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(to as *mut _)), WM_APP_WEEK, WPARAM(0), LPARAM(0));
        }
    });
}

/** The events, and the series of the providers the details show that have a weekly limit and a known boundary. A failed request
 * (the server busy, not reached, …) or an answer that isn't what the server sends fails the read, so what was shown stays and the
 * wait grows; one stopped because it is no longer wanted, too. A series read under another account is left out */
fn fetch(url: &str, token: &str, view: &View, open: &dyn Fn() -> bool) -> Result<Read, ReadError> {
    let now = crate::now_ms() as f64;
    if !open() {
        return Err(ReadError::NotSetUp);
    }
    // Only the last 30 are shown
    let events = week::sanitize_events(&crate::server::read_events(url, token, 0)?)
        .map(|e| {
            let from = e.events.len().saturating_sub(30);
            e.events[from..].to_vec()
        })
        .ok_or(ReadError::BadBody)?;
    let mut series = Vec::new();
    for p in default_providers(view) {
        let weekly = view
            .provider(p)
            .is_some_and(|x| x.windows.iter().any(|w| w.id == TREND_WINDOW));
        let Some(boundary) = view.boundary(p).filter(|_| weekly) else {
            continue;
        };
        if !open() {
            return Err(ReadError::NotSetUp);
        }
        let body = crate::server::read_history(url, token, p)?;
        // An answer without its boundary stamp isn't what the server sends; one under another account is left out
        if body
            .get("boundary")
            .and_then(serde_json::Value::as_str)
            .is_none()
        {
            return Err(ReadError::BadBody);
        }
        if !week::same_account(view, p, &body) {
            continue;
        }
        let points = week::sanitize_history(&body, p, TREND_WINDOW, now, TREND_HOURS)
            .ok_or(ReadError::BadBody)?;
        series.push((p, boundary.to_string(), points));
    }
    Ok(Read {
        series,
        events: Some(events),
    })
}

/** What was read for the settings in use, if anything: the series drawn with this view (same boundaries) and the events */
pub fn with<R>(
    view: &View,
    f: impl FnOnce(&[(&'static str, Vec<Point>)], Option<&[Event]>) -> R,
) -> R {
    let generation = crate::live_job().map(|(g, _, _)| g);
    // Copied out (a few kilobytes), so nothing is held while drawing
    let (series, events) = {
        let s = STATE.lock().ok();
        let got = s
            .as_ref()
            .and_then(|s| s.as_ref())
            .and_then(|st| st.got.as_ref())
            .filter(|(g, _)| Some(*g) == generation)
            .map(|(_, r)| r);
        let series: Vec<(&'static str, Vec<Point>)> = got
            .map(|g| {
                g.series
                    .iter()
                    .filter(|(p, b, _)| view.boundary(p) == Some(b.as_str()))
                    .map(|(p, _, pts)| (*p, pts.clone()))
                    .collect()
            })
            .unwrap_or_default();
        (series, got.and_then(|g| g.events.clone()))
    };
    f(&series, events.as_deref())
}

/** The settings changed (to this generation): what was read for the earlier ones goes at once, and a read for them still under
 * way is not kept when it ends */
pub fn forget(generation: u64) {
    if let Ok(mut s) = STATE.lock() {
        let st = s.get_or_insert_with(State::default);
        st.got = None;
        st.floor = st.floor.max(generation);
    }
}

/** The window closed: a read under way stops before its next request */
pub fn close() {
    OPEN.fetch_add(1, Ordering::SeqCst);
}
