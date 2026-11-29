//! The Overview's weekly series and events: read from the server only while the Overview is shown, at most every 5 minutes and off
//! the window's thread (the view's read is not held up), and let go when the window closes. A series is kept with the account
//! boundary it was read under, so one read under another account is never drawn with the view.

use crate::model::{default_providers, View};
use crate::week::{self, Event, Point, TREND_HOURS, TREND_WINDOW};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/** Told to the Overview when a read is over */
pub const WM_APP_WEEK: u32 = WM_APP + 5;
/** The least time between reads */
const EVERY_MS: i64 = 5 * 60_000;

/** What was read: each provider's series with the boundary it was read under, and the events (None: they couldn't be read) */
pub struct Read {
    pub series: Vec<(&'static str, String, Vec<Point>)>,
    pub events: Option<Vec<Event>>,
}

struct State {
    /** The settings' generation it was read for */
    generation: u64,
    /** When the last read started (the app's clock) */
    started: i64,
    busy: bool,
    got: Option<Read>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/** Moves on when the window closes: a read started before is dropped */
static OPEN: AtomicU64 = AtomicU64::new(0);

/** Reads again when the last read is 5 minutes old or was for other settings (none while one is under way). Live mode only */
pub fn want(hwnd: HWND, view: &Arc<View>) {
    let Some((generation, url, settings)) = crate::live_job() else {
        return;
    };
    let now = crate::mono_ms();
    let Ok(mut s) = STATE.lock() else { return };
    let kept = match s.take() {
        Some(st) if st.generation == generation => {
            if st.busy || now - st.started < EVERY_MS {
                *s = Some(st);
                return;
            }
            st.got
        }
        _ => None,
    };
    *s = Some(State {
        generation,
        started: now,
        busy: true,
        got: kept,
    });
    drop(s);
    let epoch = OPEN.load(Ordering::SeqCst);
    let view = view.clone();
    let to = hwnd.0 as isize;
    std::thread::spawn(move || {
        let read = crate::server::read_token(&settings).map(|token| fetch(&url, &token, &view));
        if let Ok(mut s) = STATE.lock() {
            if OPEN.load(Ordering::SeqCst) == epoch {
                if let Some(st) = s.as_mut().filter(|st| st.generation == generation) {
                    st.busy = false;
                    if read.is_some() {
                        st.got = read;
                    }
                }
            }
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(to as *mut _)), WM_APP_WEEK, WPARAM(0), LPARAM(0));
        }
    });
}

/** The events, and the series of the providers the details show that have a weekly limit and a known boundary */
fn fetch(url: &str, token: &str, view: &View) -> Read {
    let now = crate::now_ms() as f64;
    let events = crate::server::read_events(url, token)
        .ok()
        .and_then(|b| week::sanitize_events(&b))
        .map(|e| e.events);
    let mut series = Vec::new();
    for p in default_providers(view) {
        let weekly = view
            .provider(p)
            .is_some_and(|x| x.windows.iter().any(|w| w.id == TREND_WINDOW));
        let Some(boundary) = view.boundary(p).filter(|_| weekly) else {
            continue;
        };
        let Ok(body) = crate::server::read_history(url, token, p) else {
            continue;
        };
        if !week::same_account(view, p, &body) {
            continue;
        }
        if let Some(points) = week::sanitize_history(&body, p, TREND_WINDOW, now, TREND_HOURS) {
            series.push((p, boundary.to_string(), points));
        }
    }
    Read { series, events }
}

/** What was read for the settings in use, if anything: the series drawn with this view (same boundaries) and the events */
pub fn with<R>(
    view: &View,
    f: impl FnOnce(&[(&'static str, Vec<Point>)], Option<&[Event]>) -> R,
) -> R {
    let generation = crate::live_job().map(|(g, _, _)| g);
    let s = STATE.lock().ok();
    let got = s
        .as_ref()
        .and_then(|s| s.as_ref())
        .filter(|st| Some(st.generation) == generation)
        .and_then(|st| st.got.as_ref());
    let series: Vec<(&'static str, Vec<Point>)> = got
        .map(|g| {
            g.series
                .iter()
                .filter(|(p, b, _)| view.boundary(p) == Some(b.as_str()))
                .map(|(p, _, pts)| (*p, pts.clone()))
                .collect()
        })
        .unwrap_or_default();
    f(&series, got.and_then(|g| g.events.as_deref()))
}

/** The window closed: what was read goes, and a read under way is dropped when it ends */
pub fn close() {
    OPEN.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut s) = STATE.lock() {
        *s = None;
    }
}
