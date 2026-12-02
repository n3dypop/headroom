// Headroom for Windows: a notch on the right edge of the screen and a tray icon, showing the usage limits the Headroom server
// has (read with a read token, every 5 minutes at most). It never touches Claude, Codex or Gemini itself.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod cache;
mod demo;
mod details;
mod gfx;
mod glass;
mod keep;
mod model;
mod notch;
mod notifier;
mod notify;
mod prefs;
mod ringicon;
mod schedule;
mod screens;
mod selfupdate;
mod server;
mod settings;
mod startup;
mod theme;
mod tray;
mod update;
mod week;
mod weekly;

mod icons {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

use model::View;
use schedule::Schedule;
use server::{ReadError, Settings};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES,
    INITCOMMONCONTROLSEX,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/** The reader's state changed: the notch takes it again */
pub const WM_APP_STATE: u32 = WM_APP + 1;
/** The tray icon was clicked */
pub const WM_APP_TRAY: u32 = WM_APP + 2;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/** Milliseconds on a clock the PC's time setting doesn't move: the waits between reads are counted on it */
pub fn mono_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64 + 1
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    /** A read token is kept for the server in the settings */
    has_token: bool,
    /** Removed tokens' entries that couldn't be deleted (never read): Remove token tries them again while the app runs */
    left: Vec<(String, u64)>,
    /** Moves on with every change of the server, the token or the sample switch: a read started before it isn't taken */
    generation: u64,
    /** When the server in the settings may be read next */
    schedule: Schedule,
    /** The same for servers used before (moving away and back doesn't read sooner) */
    waits: std::collections::HashMap<String, Schedule>,
    /** The last view the server gave that could be shown (checked) */
    view: Option<Arc<View>>,
    error: Option<String>,
    fetched_at: Option<i64>,
    /** The view shown is the one saved before the app started (when it was saved): until a read works, the note says so */
    cached_at: Option<String>,
    /** The view saved last, so the same one isn't written on every read */
    saved: Option<cache::Saved>,
}

impl Inner {
    /** The schedule of a server: the current one's, or one used before */
    fn schedule_of(&mut self, url: &str) -> &mut Schedule {
        if url == self.settings.url {
            &mut self.schedule
        } else {
            self.waits.entry(url.to_string()).or_default()
        }
    }

    /** Another server in the settings: its own wait (none for one never read) */
    fn switch_server(&mut self, old: &str, new: &str) {
        let wait = std::mem::take(&mut self.schedule);
        if !old.is_empty() {
            self.waits.insert(old.to_string(), wait);
        }
        self.schedule = self.waits.remove(new).unwrap_or_default();
    }

    /** New settings: what was read before is dropped and a read started before is not taken (its timing still counts) */
    fn start_over(&mut self) {
        self.generation += 1;
        // The Overview's weekly series and events too, and what the notifications told (their locks are taken after this one,
        // never the other way)
        weekly::forget(self.generation);
        notifier::forget(self.generation, &self.settings.url);
        self.view = None;
        self.error = None;
        self.fetched_at = None;
        self.cached_at = None;
        self.saved = None;
    }

    /** At the start, in live mode: the view saved for this server, shown until the first read (none for another server's) */
    fn take_cache(&mut self, saved: Option<(View, String)>) {
        if mode_of(self) != Mode::Live {
            return;
        }
        if let Some((view, at)) = saved {
            self.saved = Some((
                self.settings.url.clone(),
                view.data_version,
                model::parse_time(Some(&at)),
            ));
            self.view = Some(Arc::new(view));
            self.cached_at = Some(at);
        }
    }
}

struct Shared {
    inner: Mutex<Inner>,
    wake: Mutex<mpsc::Sender<()>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn inner() -> std::sync::MutexGuard<'static, Inner> {
    let shared = SHARED.get().expect("started");
    shared.inner.lock().unwrap_or_else(|e| e.into_inner())
}

/** Wakes the reader (it reads only when the schedule allows it) */
pub fn nudge() {
    if let Some(s) = SHARED.get() {
        if let Ok(tx) = s.wake.lock() {
            let _ = tx.send(());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /** The built-in sample */
    Demo,
    /** No server or token yet */
    Setup,
    Live,
}

fn mode_of(i: &Inner) -> Mode {
    if i.settings.demo {
        Mode::Demo
    } else if i.settings.url.is_empty() || !i.has_token {
        Mode::Setup
    } else {
        Mode::Live
    }
}

/** What the notch shows, taken from the reader's state */
pub struct Snapshot {
    pub mode: Mode,
    pub view: Option<Arc<View>>,
    pub error: Option<String>,
    pub fetched_at: Option<i64>,
    /** The sample chosen (shown in the sample mode) */
    pub demo: &'static str,
    /** The values shown were saved before (when): the sample's that shows that, or the view saved before the start */
    pub cached_at: Option<String>,
}

pub fn snapshot() -> Snapshot {
    let i = inner();
    let mode = mode_of(&i);
    let demo = i.settings.prefs.demo_scenario;
    Snapshot {
        mode,
        demo,
        cached_at: match mode {
            Mode::Demo => demo::cached_at(demo, now_ms() as f64),
            Mode::Live => i.cached_at.clone(),
            Mode::Setup => None,
        },
        view: if mode == Mode::Live {
            i.view.clone()
        } else {
            None
        },
        error: if mode == Mode::Setup {
            Some(ReadError::NotSetUp.text())
        } else {
            i.error.clone()
        },
        fetched_at: i.fetched_at,
    }
}

/** In live mode: the settings' generation, the server and the settings (to take the token from, off the window's thread) */
/** Whether a view is the one read last for these settings (not the values saved before the start, nor a view replaced since) */
pub fn is_read_view(view: &Arc<View>) -> bool {
    let i = inner();
    i.cached_at.is_none() && i.view.as_ref().is_some_and(|v| Arc::ptr_eq(v, view))
}

pub fn live_job() -> Option<(u64, String, Settings)> {
    let i = inner();
    (mode_of(&i) == Mode::Live).then(|| (i.generation, i.settings.url.clone(), i.settings.clone()))
}

/** What the notifications go by, taken together: whether in live mode, the settings' generation, the server, the view shown and
 * the two switches */
pub struct NotifyJob {
    pub live: bool,
    pub generation: u64,
    pub server: String,
    pub view: Option<Arc<View>>,
    pub alerts: bool,
    pub reminders: bool,
}

pub fn notify_job() -> NotifyJob {
    let i = inner();
    let live = mode_of(&i) == Mode::Live;
    NotifyJob {
        live,
        generation: i.generation,
        server: i.settings.url.clone(),
        // The values saved before the app started are not a view read: nothing is planned from them until a read
        view: if live && i.cached_at.is_none() {
            i.view.clone()
        } else {
            None
        },
        alerts: i.settings.prefs.notify_alerts,
        reminders: i.settings.prefs.notify_reminders,
    }
}

/** The line under the card: where the values come from and how old they are; and whether it warns */
pub fn footer(s: &Snapshot, now: i64) -> (String, bool) {
    // Values saved before, as the widget says over them (also when the first read failed)
    if let (Mode::Demo | Mode::Live, Some(at)) = (s.mode, &s.cached_at) {
        return (cache::note(at, now as f64), true);
    }
    match s.mode {
        Mode::Demo => ("Sample data (Settings to connect)".to_string(), false),
        Mode::Setup => (
            s.error
                .clone()
                .unwrap_or_else(|| "Set the server in Settings".to_string()),
            true,
        ),
        Mode::Live => match (&s.error, s.fetched_at) {
            (Some(e), _) => (format!("⚠ {e}"), true),
            (None, None) => ("Reading…".to_string(), false),
            (None, Some(at)) => {
                let minutes = (now - at).div_euclid(60_000);
                (
                    if minutes < 1 {
                        "Read just now".to_string()
                    } else {
                        format!("Read {minutes} min ago")
                    },
                    false,
                )
            }
        },
    }
}

/** A click on a ring: reads now if the schedule allows it, else says how long until it may (minutes, rounded up) */
pub fn refresh_now() -> i64 {
    let wait = inner().schedule.wait_ms(mono_ms());
    if wait == 0 {
        nudge();
    }
    (wait + 59_999) / 60_000
}

pub fn refresh_from_menu() {
    if inner().schedule.may_read(mono_ms()) {
        nudge();
    }
}

/** The server address, whether a token is kept for it, and the sample switch */
pub fn settings_now() -> (String, bool, bool) {
    let i = inner();
    (i.settings.url.clone(), i.has_token, i.settings.demo)
}

/** Saves the server and (when given) its token. The token goes to the credential store only, never to a file or a log, and is
 * kept with the server it was given for: another server never receives it */
pub fn save_settings(url: &str, token: Option<String>, demo: bool) -> Result<(), String> {
    // All under the state's lock, which the reader also takes to pick the server, its token and the generation together
    let mut i = inner();
    apply_save(&mut i, &OsKeep, url, token, demo)?;
    drop(i);
    nudge();
    notch::post_state();
    Ok(())
}

/** How the notch looks and behaves now */
pub fn prefs() -> prefs::Prefs {
    inner().settings.prefs.clone()
}

/** Takes new prefs and shows them; with `write`, also writes them to the settings file (with the server and the token as they
 * are). When the file can't be written they are still shown, until the app ends, and the error says so */
pub fn set_prefs(p: prefs::Prefs, write: bool) -> Result<(), String> {
    let turned_on = p.check_updates;
    let (saved, was_on) = {
        let mut i = inner();
        let was_on = i.settings.prefs.check_updates;
        (apply_prefs(&mut i, &OsKeep, p, write), was_on)
    };
    // The update check turned on: asked at once (unless asked within the hour); turned off: nothing more is told
    if turned_on != was_on {
        update::tick(turned_on);
    }
    notch::post_place();
    // The notifications' switches may have changed: the reminders planned again
    notch::post_state();
    saved
}

fn apply_prefs(
    i: &mut Inner,
    keep: &impl Keep,
    p: prefs::Prefs,
    write: bool,
) -> Result<(), String> {
    let next = Settings {
        prefs: p,
        ..i.settings.clone()
    };
    let written = if write { keep.write(&next) } else { Ok(()) };
    i.settings = next;
    written
}

/** What Remove token did */
#[derive(Debug, PartialEq, Eq)]
pub enum Removed {
    /** The token is forgotten and its entry deleted */
    Gone,
    /** Forgotten, but an entry stayed in the credential store (it couldn't be deleted; it is never read again) */
    Kept,
    /** There was no token to remove */
    Nothing,
}

/** Forgets the token */
pub fn remove_token() -> Result<Removed, String> {
    let mut i = inner();
    let left = apply_remove(&mut i, &OsKeep)?;
    drop(i);
    nudge();
    notch::post_state();
    Ok(left)
}

/** Where the settings and the token are kept: the settings file and the credential store (a stand-in in the tests) */
trait Keep {
    fn write(&self, s: &Settings) -> Result<(), String>;
    /** The view saved for the next start goes (new settings never show it) */
    fn forget_cache(&self);
    fn store(&self, origin: &str, slot: u64, token: &str) -> Result<(), String>;
    fn delete(&self, origin: &str, slot: u64) -> Result<(), String>;
    fn read(&self, s: &Settings) -> Option<String>;
    fn has(&self, origin: &str, slot: u64) -> bool;
    fn new_slot(&self) -> u64;
}

struct OsKeep;

impl Keep for OsKeep {
    fn write(&self, s: &Settings) -> Result<(), String> {
        server::save_settings(s)
    }
    fn forget_cache(&self) {
        cache::forget();
    }
    fn store(&self, origin: &str, slot: u64, token: &str) -> Result<(), String> {
        server::store_token(origin, slot, token)
    }
    fn delete(&self, origin: &str, slot: u64) -> Result<(), String> {
        server::delete_token(origin, slot)
    }
    fn read(&self, s: &Settings) -> Option<String> {
        server::read_token(s)
    }
    fn has(&self, origin: &str, slot: u64) -> bool {
        server::has_entry(origin, slot)
    }
    fn new_slot(&self) -> u64 {
        server::new_slot()
    }
}

/** Saves the server and (when given) its token. The token goes to the credential store only, never to a file or a log; each
 * saved token gets an entry of its own, which only the settings file names, so the save takes effect when the file is written
 * and an entry the file doesn't name (a failed save's, one that couldn't be removed) is never read */
fn apply_save(
    i: &mut Inner,
    keep: &impl Keep,
    url: &str,
    token: Option<String>,
    demo: bool,
) -> Result<(), String> {
    let url = if url.trim().is_empty() {
        String::new()
    } else {
        server::normalize_base_url(url)
            .ok_or("Enter an https:// address with the host name only (no path)")?
    };
    let token = token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    if token.is_some() && url.is_empty() {
        return Err("Enter the server the token is for".into());
    }
    let same_server = url == i.settings.url;
    if !demo && (url.is_empty() || (token.is_none() && !(same_server && i.has_token))) {
        return Err("Enter the server and its read token, or choose the sample".into());
    }
    let old = i.settings.clone();
    // The same token for the same server again: nothing to store, and what is shown stays
    let token = token.filter(|t| !(same_server && keep.read(&old).as_deref() == Some(t.as_str())));
    let token_slot = match &token {
        Some(t) => {
            // A slot no entry of this server has (and never the one in use), so storing can't touch the token in use
            let slot = (0..8)
                .map(|_| keep.new_slot())
                .find(|&n| n != 0 && !(url == old.url && n == old.token_slot) && !keep.has(&url, n))
                .ok_or("Couldn't find a free place for the token")?;
            keep.store(&url, slot, t)?;
            slot
        }
        None if same_server => old.token_slot,
        None => 0,
    };
    let settings = Settings {
        url,
        demo,
        token_slot,
        prefs: old.prefs.clone(),
    };
    let new_entry = token.is_some();
    if let Err(e) = keep.write(&settings) {
        // The old settings and token stay as they were; the new entry goes
        if new_entry {
            let _ = keep.delete(&settings.url, token_slot);
        }
        return Err(e);
    }
    // The old entry is no longer named
    if (old.url.as_str(), old.token_slot) != (settings.url.as_str(), token_slot) {
        let _ = keep.delete(&old.url, old.token_slot);
    }
    let has_token = keep.read(&settings).is_some();
    let new_server = old.url != settings.url;
    if new_server {
        i.switch_server(&old.url, &settings.url);
    }
    // A new token: the wait is cut back to 5 minutes after the server's last read (failures were likely the old token's)
    if new_entry {
        i.schedule.new_token();
    }
    let new_source = new_server || new_entry || i.has_token != has_token;
    i.settings = settings;
    i.has_token = has_token;
    if new_source {
        keep.forget_cache();
        i.start_over();
    }
    Ok(())
}

/** Forgets the token: the settings stop naming it first, then its entry goes (tried twice), and the entries earlier removals left
 * (while the app ran) are tried again */
fn apply_remove(i: &mut Inner, keep: &impl Keep) -> Result<Removed, String> {
    if i.settings.token_slot == 0 && i.left.is_empty() {
        return Ok(Removed::Nothing);
    }
    let gone = |e: &(String, u64)| keep.delete(&e.0, e.1).is_ok() || keep.delete(&e.0, e.1).is_ok();
    if i.settings.token_slot != 0 {
        let settings = Settings {
            token_slot: 0,
            ..i.settings.clone()
        };
        keep.write(&settings)?;
        i.left.push((i.settings.url.clone(), i.settings.token_slot));
        i.settings = settings;
        i.has_token = false;
        keep.forget_cache();
        i.start_over();
    }
    i.left.retain(|e| !gone(e));
    Ok(if i.left.is_empty() {
        Removed::Gone
    } else {
        Removed::Kept
    })
}

/** Quit Headroom was chosen: an update finished meanwhile doesn't start the app again */
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn quit() {
    QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
    // A watcher (started at sign-in) doesn't start it again, also when this copy was started by hand while it waited
    keep::quit();
    notifier::flush();
    tray::remove();
    unsafe { PostQuitMessage(0) };
}

/** Ends with the update's exit code: the watcher starts the app again from the new program */
static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/** A newer version is in this program's place (the window's thread): the app starts again from it. Started by the watcher, it
 * ends asking the watcher to start it again; started by hand, it starts the new program (which waits for this one to end) and
 * ends. When the new program couldn't be started, this one goes on (the new one starts next time) */
pub fn restart_after_update() {
    if QUITTING.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let watched = std::env::var_os(keep::KEPT).is_some() && keep::watching();
    if !watched && !selfupdate::start_new() {
        return;
    }
    RESTART.store(watched, std::sync::atomic::Ordering::SeqCst);
    notifier::flush();
    tray::remove();
    unsafe { PostQuitMessage(0) };
}

/** What a read brought, applied to the state of the generation it was started in. Whether the view read is the one shown now */
fn take_result(
    i: &mut Inner,
    result: Result<Option<View>, ReadError>,
    now: i64,
    mono: i64,
) -> bool {
    match result {
        Ok(Some(view)) => {
            // A view older than the one shown (it arrived late, or the server read an earlier copy) is not shown, as on the widget
            let taken = i
                .view
                .as_ref()
                .is_none_or(|v| view.data_version >= v.data_version);
            // The values saved before stay under their note when the read brought older ones (a server whose data started over)
            if taken {
                i.view = Some(Arc::new(view));
                i.cached_at = None;
            }
            i.error = None;
            i.fetched_at = Some(now);
            i.schedule.succeeded(mono);
            return taken;
        }
        // A view the widget would refuse isn't shown either: the last one stays, and the error says why
        Ok(None) => {
            i.error = Some(ReadError::BadBody.text());
            i.schedule.failed(mono);
        }
        Err(e) => {
            i.error = Some(e.text());
            i.schedule.failed(mono);
        }
    }
    false
}

/** The view just read, written for the next start when it is due: staged off the lock, put in place only while its settings are
 * still the ones in use */
fn save_cache(generation: u64, url: &str, body: &serde_json::Value, data_version: u64) {
    let now = now_ms() as f64;
    if !cache::due(inner().saved.as_ref(), url, data_version, now) {
        return;
    }
    let Some(tmp) = cache::stage(&cache::text(url, body, now)) else {
        return;
    };
    let mut i = inner();
    let current = i.generation == generation && mode_of(&i) == Mode::Live;
    if cache::commit(&tmp, current) {
        i.saved = Some((url.to_string(), data_version, now));
    }
}

/** Reads the server when the schedule allows it, and tells the notch. Sleeps until the next allowed time or a nudge */
fn reader(rx: mpsc::Receiver<()>) {
    loop {
        // The server, its token and the generation are taken together, so a change in Settings meanwhile can't mix them
        let job = {
            let i = inner();
            (mode_of(&i) == Mode::Live && i.schedule.may_read(mono_ms())).then(|| {
                (
                    i.generation,
                    i.settings.url.clone(),
                    server::read_token(&i.settings),
                )
            })
        };
        if let Some((generation, url, token)) = job {
            let result = token
                .as_deref()
                .ok_or(ReadError::NotSetUp)
                .and_then(|token| server::read_view(&url, token, &server::local_time_zone()));
            // Checked before taking the lock (a large answer doesn't hold up the screen); the answer kept to save it
            let (checked, body) = match result {
                Ok(body) => (Ok(model::sanitize_view(&body)), Some(body)),
                Err(e) => (Err(e), None),
            };
            let read = matches!(checked, Ok(Some(_)));
            let mut taken = false;
            let view = {
                let mut i = inner();
                if i.generation == generation {
                    taken = take_result(&mut i, checked, now_ms(), mono_ms());
                    i.view.clone().filter(|_| read)
                } else {
                    // Settings changed meanwhile: the result isn't shown, but the server was read, so its 5 minutes count
                    i.schedule_of(&url).read_anyway(mono_ms());
                    None
                }
            };
            // After a read that worked, the new events (shown first: the events' read doesn't hold up the view)
            if let (Some(view), Some(token)) = (view, token.as_deref()) {
                notch::post_state();
                // The view shown is the one read: kept for the next start
                if let (true, Some(body)) = (taken, body.as_ref()) {
                    save_cache(generation, &url, body, view.data_version);
                }
                notifier::after_read(generation, &url, token, &view);
            }
        }
        let wait = {
            let i = inner();
            if mode_of(&i) == Mode::Live {
                i.schedule.wait_ms(mono_ms()).max(1_000)
            } else {
                3_600_000
            }
        };
        notch::post_state();
        let _ = rx.recv_timeout(Duration::from_millis(wait as u64));
    }
}

fn main() -> windows::core::Result<()> {
    // Started at sign-in: a watcher that starts the app, and starts it again after a crash
    if std::env::args().any(|a| a == keep::FLAG) {
        keep::run();
        return Ok(());
    }
    // Started from a newer version by the copy before it (started by hand): that copy ends first
    selfupdate::wait_for_the_copy_before();
    unsafe {
        // One notch per sign-in
        let _single = CreateMutexW(None, true, w!("Local\\HeadroomDesktop"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        // Started by the watcher just as a copy started by hand was quit: that Quit stands
        if std::env::var_os(keep::KEPT).is_some() && keep::quit_asked() {
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_TAB_CLASSES | ICC_BAR_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }
    let (tx, rx) = mpsc::channel();
    let settings = server::load_settings();
    let has_token = server::read_token(&settings).is_some();
    let mut state = Inner {
        settings,
        has_token,
        ..Inner::default()
    };
    // The values read last, shown at once until the first read (live mode, the same server only)
    if mode_of(&state) == Mode::Live {
        state.take_cache(cache::load(&state.settings.url));
    }
    let _ = SHARED.set(Shared {
        inner: Mutex::new(state),
        wake: Mutex::new(tx),
    });

    // HEADROOM_DESKTOP_OPEN=1 keeps the notch open with its first card (for checking the look without the pointer)
    let pinned = std::env::var_os("HEADROOM_DESKTOP_OPEN").is_some();
    // A Run value from an earlier version gets the restart after a crash (before Settings can be opened to change it)
    startup::update();
    // What an update renamed aside a day ago, and what the program on disk is now
    selfupdate::clean_up();
    selfupdate::remember_own();
    tray::create()?;
    // The update check, when chosen and a day has passed since the last
    update::tick(false);
    notch::create(pinned)?;
    std::thread::spawn(move || reader(rx));
    // First run with nothing set: open Settings (development builds: also with HEADROOM_DESKTOP_SETTINGS=1, for checking it)
    let check_settings =
        cfg!(debug_assertions) && std::env::var_os("HEADROOM_DESKTOP_SETTINGS").is_some();
    if mode_of(&inner()) == Mode::Setup || check_settings {
        settings::open();
    }
    unsafe {
        let mut msg = MSG::default();
        // 0 is WM_QUIT, -1 a failure: both end the loop
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if settings::key(&msg) {
                continue;
            }
            if let Some(h) = settings::hwnd() {
                if IsDialogMessageW(h, &msg).as_bool() {
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    tray::remove();
    // A switch of programs under way ends first; none starts after
    let _switches = selfupdate::no_more_switches();
    if RESTART.load(std::sync::atomic::Ordering::SeqCst) {
        std::process::exit(selfupdate::RESTART_CODE);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(mode: Mode, error: Option<&str>, fetched_at: Option<i64>) -> Snapshot {
        Snapshot {
            mode,
            view: None,
            error: error.map(str::to_string),
            fetched_at,
            demo: demo::DEFAULT,
            cached_at: None,
        }
    }

    #[test]
    fn values_saved_before_carry_the_widgets_note() {
        let now = 1_794_834_300_000;
        let cached = |mode, at: &str, error| Snapshot {
            cached_at: Some(at.to_string()),
            ..snap(mode, error, None)
        };
        let want = (
            "\u{26a0}\u{fe0e} Can't update · data from 25m ago".to_string(),
            true,
        );
        assert_eq!(
            footer(&cached(Mode::Live, "2026-11-16T12:40:00.000Z", None), now),
            want
        );
        // The first read failed: still the note
        assert_eq!(
            footer(
                &cached(
                    Mode::Live,
                    "2026-11-16T12:40:00.000Z",
                    Some("Couldn't reach the server")
                ),
                now
            ),
            want
        );
        // The offline sample says the same
        let offline = Snapshot {
            demo: "offline",
            cached_at: demo::cached_at("offline", now as f64),
            ..snap(Mode::Demo, None, None)
        };
        assert_eq!(footer(&offline, now), want);
    }

    #[test]
    fn the_saved_view_shows_until_a_read_works() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        let saved = || cache::read(&cache::text(A, &demo::body("three", 1_000.0), 1_000.0), A);
        i.take_cache(saved());
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(1));
        assert!(i.cached_at.is_some() && i.fetched_at.is_none());
        assert!(i.schedule.may_read(1), "showing it is not a read");
        // A failed read keeps it, with its note
        take_result(&mut i, Err(ReadError::Network), 2_000, 2);
        assert!(i.view.is_some() && i.cached_at.is_some());
        // So does a read of older values (not shown over the ones saved)
        i.view = Some(Arc::new(view(3).unwrap().unwrap()));
        assert!(!take_result(&mut i, view(2), 2_500, 3));
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(3));
        assert!(i.cached_at.is_some(), "still under the note");
        // A read that works replaces it
        assert!(take_result(&mut i, view(5), 3_000, 300_003));
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(5));
        assert!(i.cached_at.is_none());
        // Not in the sample mode, nor without a token
        let mut d = Inner::default();
        apply_save(&mut d, &keep, A, Some("two".into()), true).unwrap();
        d.take_cache(saved());
        assert!(d.view.is_none() && d.cached_at.is_none());
    }

    #[test]
    fn new_settings_or_a_removed_token_drop_the_saved_view() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        let forgot = keep.forgot.get();
        // The sample switch alone keeps it
        apply_save(&mut i, &keep, A, None, true).unwrap();
        assert_eq!(keep.forgot.get(), forgot);
        apply_save(&mut i, &keep, A, Some("two".into()), false).unwrap();
        assert_eq!(keep.forgot.get(), forgot + 1, "another token");
        apply_save(&mut i, &keep, B, Some("b".into()), false).unwrap();
        assert_eq!(keep.forgot.get(), forgot + 2, "another server");
        i.cached_at = Some("x".into());
        apply_remove(&mut i, &keep).unwrap();
        assert_eq!(keep.forgot.get(), forgot + 3, "the token removed");
        assert!(i.cached_at.is_none() && i.saved.is_none());
    }

    #[test]
    fn the_footer_says_where_the_values_come_from() {
        assert_eq!(
            footer(&snap(Mode::Demo, None, None), 0).0,
            "Sample data (Settings to connect)"
        );
        assert!(footer(&snap(Mode::Setup, Some("Set up"), None), 0).1);
        assert_eq!(footer(&snap(Mode::Live, None, None), 0).0, "Reading…");
        assert_eq!(
            footer(&snap(Mode::Live, None, Some(0)), 59_000).0,
            "Read just now"
        );
        assert_eq!(
            footer(&snap(Mode::Live, None, Some(0)), 3 * 60_000).0,
            "Read 3 min ago"
        );
        assert_eq!(
            footer(
                &snap(Mode::Live, Some("Can't reach the server"), Some(0)),
                0
            ),
            ("⚠ Can't reach the server".to_string(), true)
        );
    }

    fn view(version: u64) -> Result<Option<View>, ReadError> {
        Ok(model::sanitize_view(&serde_json::json!({
            "view_version": 1, "data_version": version, "claude": null, "codex": null
        })))
    }

    #[test]
    fn an_older_view_never_replaces_a_newer_one() {
        let mut i = Inner::default();
        take_result(&mut i, view(42), 1_000, 1);
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(42));
        take_result(&mut i, view(41), 2_000, 2);
        assert_eq!(
            i.view.as_ref().map(|v| v.data_version),
            Some(42),
            "a late answer with older data"
        );
        assert_eq!(i.fetched_at, Some(2_000), "the read itself worked");
        take_result(&mut i, view(43), 3_000, 3);
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(43));
    }

    #[test]
    fn a_failed_or_refused_read_keeps_the_view_and_says_why() {
        let mut i = Inner::default();
        take_result(&mut i, view(7), 1_000, 1);
        take_result(
            &mut i,
            Ok(model::sanitize_view(
                &serde_json::json!({ "view_version": 2 }),
            )),
            2_000,
            2,
        );
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(7));
        assert_eq!(i.error, Some(ReadError::BadBody.text()));
        take_result(&mut i, Err(ReadError::Network), 3_000, 3);
        assert_eq!(i.view.as_ref().map(|v| v.data_version), Some(7));
        assert_eq!(i.schedule.failures, 2);
        i.start_over();
        assert!(
            i.view.is_none() && i.error.is_none() && i.generation == 1,
            "new settings drop what was read"
        );
    }

    /** A settings file and credential store in memory, which fail when told to */
    #[derive(Default)]
    struct FakeKeep {
        file: std::cell::RefCell<Option<Settings>>,
        entries: std::cell::RefCell<std::collections::HashMap<(String, u64), String>>,
        fail_write: std::cell::Cell<bool>,
        fail_store: std::cell::Cell<bool>,
        fail_delete: std::cell::Cell<bool>,
        /** The slot numbers handed out, in turn (then counting on) */
        slots: std::cell::RefCell<Vec<u64>>,
        next: std::cell::Cell<u64>,
        /** How many times the saved view was deleted */
        forgot: std::cell::Cell<u32>,
    }

    impl Keep for FakeKeep {
        fn forget_cache(&self) {
            self.forgot.set(self.forgot.get() + 1);
        }
        fn write(&self, s: &Settings) -> Result<(), String> {
            if self.fail_write.get() {
                return Err("Couldn't write the settings".into());
            }
            *self.file.borrow_mut() = Some(s.clone());
            Ok(())
        }
        fn store(&self, origin: &str, slot: u64, token: &str) -> Result<(), String> {
            if self.fail_store.get() {
                return Err("Couldn't save the token".into());
            }
            self.entries
                .borrow_mut()
                .insert((origin.to_string(), slot), token.to_string());
            Ok(())
        }
        fn delete(&self, origin: &str, slot: u64) -> Result<(), String> {
            if self.fail_delete.get() {
                return Err("Couldn't remove the token".into());
            }
            self.entries
                .borrow_mut()
                .remove(&(origin.to_string(), slot));
            Ok(())
        }
        fn read(&self, s: &Settings) -> Option<String> {
            self.entries
                .borrow()
                .get(&(s.url.clone(), s.token_slot))
                .cloned()
        }
        fn has(&self, origin: &str, slot: u64) -> bool {
            self.entries
                .borrow()
                .contains_key(&(origin.to_string(), slot))
        }
        fn new_slot(&self) -> u64 {
            let mut given = self.slots.borrow_mut();
            if !given.is_empty() {
                return given.remove(0);
            }
            self.next.set(self.next.get() + 1);
            self.next.get()
        }
    }

    /** What the reader would send, and what a restart would read */
    fn used(i: &Inner, keep: &FakeKeep) -> (Option<String>, Option<String>) {
        let after_restart = keep.file.borrow().as_ref().and_then(|s| keep.read(s));
        (keep.read(&i.settings), after_restart)
    }

    const A: &str = "https://a.example";
    const B: &str = "https://b.example";

    #[test]
    fn a_failed_save_leaves_the_token_in_use_as_it_was() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        assert_eq!(used(&i, &keep), (Some("one".into()), Some("one".into())));
        // Same server, new token, the file can't be written: the old token stays in use, now and after a restart
        keep.fail_write.set(true);
        assert!(apply_save(&mut i, &keep, A, Some("two".into()), false).is_err());
        assert_eq!(used(&i, &keep), (Some("one".into()), Some("one".into())));
        // Another server: the same
        assert!(apply_save(&mut i, &keep, B, Some("three".into()), false).is_err());
        assert_eq!(used(&i, &keep), (Some("one".into()), Some("one".into())));
        assert_eq!(i.settings.url, A);
        assert_eq!(
            keep.entries.borrow().len(),
            1,
            "the failed saves' entries went"
        );
        // The token store fails: nothing changes either
        keep.fail_write.set(false);
        keep.fail_store.set(true);
        assert!(apply_save(&mut i, &keep, B, Some("four".into()), false).is_err());
        assert_eq!(used(&i, &keep), (Some("one".into()), Some("one".into())));
    }

    #[test]
    fn an_entry_the_settings_dont_name_is_never_taken_up() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        // A's entry can't be removed when moving to B
        keep.fail_delete.set(true);
        apply_save(&mut i, &keep, B, Some("two".into()), false).unwrap();
        assert_eq!(used(&i, &keep), (Some("two".into()), Some("two".into())));
        // Back to A without a token: A's old entry is still there, but isn't named, so it isn't used
        assert!(
            apply_save(&mut i, &keep, A, None, false).is_err(),
            "a token is needed for A"
        );
        apply_save(&mut i, &keep, A, None, true).unwrap();
        assert_eq!(used(&i, &keep), (None, None));
        assert!(!i.has_token);
        // A failed write while moving leaves its entry behind (removal failing too); a later save with no token doesn't take it
        keep.fail_write.set(true);
        assert!(apply_save(&mut i, &keep, B, Some("three".into()), true).is_err());
        keep.fail_write.set(false);
        apply_save(&mut i, &keep, B, None, true).unwrap();
        assert_eq!(used(&i, &keep), (None, None));
    }

    #[test]
    fn removing_the_token_stops_its_use_even_if_its_entry_stays() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        keep.fail_delete.set(true);
        assert_eq!(
            apply_remove(&mut i, &keep).unwrap(),
            Removed::Kept,
            "told that the entry stayed"
        );
        assert_eq!(used(&i, &keep), (None, None));
        // Asked again: still there, then gone once it can be deleted
        assert_eq!(apply_remove(&mut i, &keep).unwrap(), Removed::Kept);
        keep.fail_delete.set(false);
        assert_eq!(apply_remove(&mut i, &keep).unwrap(), Removed::Gone);
        assert_eq!(apply_remove(&mut i, &keep).unwrap(), Removed::Nothing);
        assert!(keep.entries.borrow().is_empty(), "the entry went");
        keep.fail_delete.set(true);
        keep.fail_write.set(true);
        apply_save(&mut i, &keep, A, Some("two".into()), false).unwrap_err();
        assert_eq!(used(&i, &keep), (None, None));
    }

    #[test]
    fn a_slot_in_use_is_never_written_over() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        keep.slots.borrow_mut().push(7);
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        assert_eq!(i.settings.token_slot, 7);
        // The clock gives the same number again, and the file can't be written: the token in use stays
        keep.slots.borrow_mut().extend([7, 7]);
        keep.fail_write.set(true);
        assert!(apply_save(&mut i, &keep, A, Some("two".into()), false).is_err());
        assert_eq!(used(&i, &keep), (Some("one".into()), Some("one".into())));
        // Another server with the same number: a save that works removes only A's entry
        keep.fail_write.set(false);
        keep.slots.borrow_mut().push(7);
        apply_save(&mut i, &keep, B, Some("three".into()), false).unwrap();
        assert_eq!(
            used(&i, &keep),
            (Some("three".into()), Some("three".into()))
        );
        assert_eq!(keep.entries.borrow().len(), 1);
    }

    #[test]
    fn the_prefs_and_the_server_never_lose_each_other() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        let glass = prefs::Prefs {
            theme: prefs::Theme::Glass,
            position: 10,
            ..prefs::Prefs::default()
        };
        let generation = i.generation;
        apply_prefs(&mut i, &keep, glass.clone(), true).unwrap();
        assert_eq!(
            i.generation, generation,
            "the prefs don't read the server again"
        );
        assert_eq!(used(&i, &keep), (Some("one".into()), Some("one".into())));
        assert_eq!(
            keep.file.borrow().as_ref().map(|s| s.prefs.clone()),
            Some(glass.clone())
        );
        // A new token keeps the prefs
        apply_save(&mut i, &keep, A, Some("two".into()), false).unwrap();
        assert_eq!(i.settings.prefs, glass);
        assert_eq!(
            keep.file.borrow().as_ref().map(|s| s.prefs.clone()),
            Some(glass.clone())
        );
        // A file that can't be written: shown anyway, and said
        keep.fail_write.set(true);
        assert!(apply_prefs(&mut i, &keep, prefs::Prefs::default(), true).is_err());
        assert_eq!(i.settings.prefs, prefs::Prefs::default());
        assert_eq!(used(&i, &keep).0, Some("two".into()));
    }

    #[test]
    fn the_same_token_saved_again_changes_nothing() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        take_result(&mut i, view(1), 1_000, 1);
        let generation = i.generation;
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        assert_eq!(i.generation, generation);
        assert!(i.view.is_some(), "what is shown stays");
    }

    #[test]
    fn the_wait_is_kept_for_the_same_server_after_a_success() {
        let keep = FakeKeep::default();
        let mut i = Inner::default();
        apply_save(&mut i, &keep, A, Some("one".into()), false).unwrap();
        take_result(&mut i, view(1), 1_000, 1);
        assert!(!i.schedule.may_read(2));
        // A new token, or the token removed and entered again: no sooner read
        apply_save(&mut i, &keep, A, Some("two".into()), false).unwrap();
        assert!(!i.schedule.may_read(2));
        assert_eq!(
            apply_remove(&mut i, &keep).unwrap(),
            Removed::Gone,
            "the entry went"
        );
        apply_save(&mut i, &keep, A, Some("two".into()), false).unwrap();
        assert!(!i.schedule.may_read(2));
        // Away to B and back to A: A's wait is still there
        apply_save(&mut i, &keep, B, Some("b".into()), false).unwrap();
        assert!(i.schedule.may_read(2), "B was never read");
        apply_save(&mut i, &keep, A, Some("two".into()), false).unwrap();
        assert!(!i.schedule.may_read(2), "A's wait came back");
        // The sample switch alone changes nothing of it
        let generation = i.generation;
        apply_save(&mut i, &keep, A, None, true).unwrap();
        assert_eq!(i.generation, generation);
        // After failures, a new token waits only until 5 minutes after the last read, and never less
        take_result(&mut i, Err(ReadError::TokenRejected), 2_000, 300_001);
        take_result(&mut i, Err(ReadError::TokenRejected), 3_000, 600_002);
        assert!(
            !i.schedule.may_read(1_000_000),
            "20 minutes after two failures"
        );
        apply_save(&mut i, &keep, A, Some("three".into()), false).unwrap();
        assert!(!i.schedule.may_read(900_001));
        assert!(i.schedule.may_read(900_002));
        // An answer to a read made before the change: 5 minutes from it, no backoff
        take_result(&mut i, Ok(None), 4_000, 900_002);
        apply_save(&mut i, &keep, A, Some("four".into()), false).unwrap();
        let mut late = i.schedule.clone();
        late.read_anyway(1_000_000);
        assert_eq!(late.next_at, Some(1_300_000));
    }
}
