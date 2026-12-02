//! The update notice (off unless chosen in Settings > Behavior): once a day it asks GitHub which release is the newest (also when
//! the switch is turned on, unless it asked less than an hour before), and when it is newer than this one, tells it once (a
//! notification, recorded once Windows showed it; never an older version than one told) and offers it at the top of the tray's menu,
//! where choosing it installs it (see selfupdate.rs; a click on the notification opens its release page). The request is its own:
//! https only, no redirects, a small body, a generic User-Agent and nothing about the user, their server or their token. The page
//! opened is built here from the checked version, never taken from the answer. What it knows is kept in update.json beside the
//! settings (when it last asked, the newest version seen, the version already told), written when it changes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/n3dypop/headroom/releases/latest";
const RELEASES: &str = "https://github.com/n3dypop/headroom/releases/tag/";
/** A release's answer is a few kilobytes */
const MAX_BODY_BYTES: u64 = 64 * 1024;
const HOUR_MS: f64 = 3_600_000.0;
const DAY_MS: f64 = 24.0 * HOUR_MS;

/** A version: major, minor, patch */
pub type Version = (u64, u64, u64);

/** The version of a release tag written vX.Y.Z (digits only), else None */
pub fn parse_tag(tag: &str) -> Option<Version> {
    let mut parts = tag.strip_prefix('v')?.split('.');
    let mut num = || -> Option<u64> {
        let p = parts.next()?;
        (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    };
    let v = (num()?, num()?, num()?);
    parts.next().is_none().then_some(v)
}

/** This app's version (the release sets the crate's) */
pub fn own() -> Version {
    parse_tag(&format!("v{}", env!("CARGO_PKG_VERSION"))).unwrap_or((0, 0, 0))
}

/** The newest release in GitHub's answer when it is newer than `own`: its tag. Drafts, prereleases and other tags are left out */
pub fn newer_in(body: &Value, own: Version) -> Option<String> {
    let flag = |k: &str| body.get(k).and_then(Value::as_bool).unwrap_or(false);
    if flag("draft") || flag("prerelease") {
        return None;
    }
    let tag = body.get("tag_name")?.as_str()?;
    (parse_tag(tag)? > own).then(|| tag.to_string())
}

/** The release page of a version, built from the checked tag only */
pub fn release_url(tag: &str) -> Option<String> {
    parse_tag(tag).map(|_| format!("{RELEASES}{tag}"))
}

/** What update.json keeps */
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /** When GitHub was last asked (ms since the epoch; 0: never) */
    #[serde(default)]
    pub checked_at: f64,
    /** The newest version seen that is newer than the app was then */
    #[serde(default)]
    pub newest: Option<String>,
    /** The version already told */
    #[serde(default)]
    pub told: Option<String>,
}

/** Whether to ask now: at most once a day, or an hour after the last time when the switch was just turned on (a clock moved back
 * asks again) */
pub fn due(k: &Kept, now: f64, just_on: bool) -> bool {
    let since = now - k.checked_at;
    let never = k.checked_at <= 0.0 || !k.checked_at.is_finite();
    never || since < 0.0 || since >= if just_on { HOUR_MS } else { DAY_MS }
}

/** An answer (None: the request failed) taken: the time asked, and the newest version newer than this one */
pub fn took(k: &Kept, answer: Option<Option<String>>, now: f64) -> Kept {
    Kept {
        checked_at: now,
        // A failure keeps what was known, and is tried again at the next daily check
        newest: answer.unwrap_or_else(|| k.newest.clone()),
        told: k.told.clone(),
    }
}

/** The version to tell now, once per version: one newer than this app and than the one told (a newest release that goes back to
 * an older one isn't told again) */
pub fn to_tell(k: &Kept, own: Version) -> Option<String> {
    let newest = k.newest.as_ref()?;
    let v = parse_tag(newest)?;
    let after_told = k.told.as_deref().and_then(parse_tag).is_none_or(|t| v > t);
    (v > own && after_told).then(|| newest.clone())
}

/** A version shown as a notification: recorded as told (never an older one over a newer) */
pub fn told(k: &Kept, version: &str) -> Kept {
    let newer = match (parse_tag(version), k.told.as_deref().and_then(parse_tag)) {
        (Some(v), Some(t)) => v > t,
        (Some(_), None) => true,
        (None, _) => false,
    };
    Kept {
        told: if newer {
            Some(version.to_string())
        } else {
            k.told.clone()
        },
        ..k.clone()
    }
}

/** The version the tray's menu offers: the newest seen, while it is newer than this app */
pub fn offered(k: &Kept, own: Version) -> Option<String> {
    let newest = k.newest.as_ref()?;
    (parse_tag(newest)? > own).then(|| newest.clone())
}

struct State {
    kept: Kept,
    /** The version being installed (Update chosen in the tray's menu) */
    installing: Option<String>,
    /** The notification waiting to be shown (version, title, body) */
    waiting: Option<(String, String, String)>,
    /** The version of the notification last handed to the tray */
    shown: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/** A request is under way */
static BUSY: AtomicBool = AtomicBool::new(false);

fn lock() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/** update.json beside the settings file (none in the tests) */
fn path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(crate::server::settings_path()?.with_file_name("update.json"))
}

fn load() -> Kept {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Kept>(&s).ok())
        .map(|mut k| {
            // Only versions in the tag's form are kept
            k.newest = k.newest.filter(|t| parse_tag(t).is_some());
            k.told = k.told.filter(|t| parse_tag(t).is_some());
            k
        })
        .unwrap_or_default()
}

fn save(k: &Kept) {
    let Some(path) = path() else { return };
    let write = || -> Option<()> {
        std::fs::create_dir_all(path.parent()?).ok()?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(k).ok()?).ok()?;
        std::fs::rename(&tmp, &path).ok()
    };
    let _ = write();
}

/** What is kept, read from the file the first time */
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut s = lock();
    let st = s.get_or_insert_with(|| State {
        kept: load(),
        installing: None,
        waiting: None,
        shown: None,
    });
    f(st)
}

/** The switch, as the prefs have it now */
fn on() -> bool {
    crate::prefs().check_updates
}

/** Asks when it is due (the notch's clock calls this; also at the start). `just_on`: the switch was just turned on */
pub fn tick(just_on: bool) {
    if !on() {
        // Off: nothing is told, and the menu offers nothing
        with(|st| st.waiting = None);
        return;
    }
    let now = crate::now_ms() as f64;
    if !with(|st| due(&st.kept, now, just_on)) || BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let answer = ask();
        let now = crate::now_ms() as f64;
        // Turned off meanwhile: nothing is told (taken before this state's lock, never inside it)
        let still_on = on();
        let tell = with(|st| {
            let next = took(&st.kept, answer, now);
            // Recorded as told only once it is shown (see `next`), so a notice dropped because the switch went off is told later
            let tell = to_tell(&next, own()).filter(|_| still_on);
            if next != st.kept {
                save(&next);
                st.kept = next;
            }
            if let Some(t) = &tell {
                st.waiting = Some((
                    t.clone(),
                    format!("Headroom {t} is available"),
                    "Choose Update in the tray icon's menu to install it, or click here to open its release page."
                        .to_string(),
                ));
            }
            tell
        });
        BUSY.store(false, Ordering::SeqCst);
        if tell.is_some() {
            crate::tray::post_notify();
        }
    });
}

/** The notification waiting, if any (title, body): only while the switch is on (off, it is dropped untold). Its version is
 * recorded as told once the tray has shown it (`shown`) */
pub fn next() -> Option<(String, String)> {
    let on = on();
    with(|st| {
        let (version, title, body) = st.waiting.take()?;
        if !on {
            return None;
        }
        // Kept for shown and put_back
        st.shown = Some(version);
        Some((title, body))
    })
}

/** Windows showed the notification `next` gave: its version is recorded as told (once) */
pub fn shown() {
    with(|st| {
        let Some(version) = st.shown.take() else {
            return;
        };
        let next = told(&st.kept, &version);
        if next != st.kept {
            save(&next);
            st.kept = next;
        }
    });
}

/** A notification that couldn't be shown: kept for when the icon is back */
pub fn put_back(note: (String, String)) {
    with(|st| {
        if let Some(v) = st.shown.take() {
            st.waiting = Some((v, note.0, note.1));
        }
    });
}

/** The version the tray's menu offers now, if any */
pub fn menu_version() -> Option<String> {
    if !on() {
        return None;
    }
    with(|st| offered(&st.kept, own()))
}

/** The version being installed, if any (the tray's menu shows it, dimmed) */
pub fn installing() -> Option<String> {
    with(|st| st.installing.clone())
}

/** Update chosen in the tray's menu: installs the version offered, off the window's thread. Once it is in place the app starts
 * again from it; when it couldn't be, a notification says why (a click on it opens the release page) */
pub fn install_offered(tag: String) {
    // The version the menu showed, while it is still newer than this app
    if !on() || parse_tag(&tag).is_none_or(|v| v <= own()) {
        return;
    }
    let start = with(|st| {
        if st.installing.is_some() {
            return false;
        }
        st.installing = Some(tag.clone());
        true
    });
    if !start {
        return;
    }
    std::thread::spawn(move || {
        let result = crate::selfupdate::install(&tag);
        with(|st| {
            st.installing = None;
            if let Err(f) = &result {
                st.waiting = Some((
                    tag.clone(),
                    format!("Couldn't update to Headroom {tag}"),
                    format!("{} Click here to open its release page.", f.says()),
                ));
            }
        });
        match result {
            Ok(()) => crate::tray::post_restart(),
            Err(_) => crate::tray::post_notify(),
        }
    });
}

/** Opens the release page of the version offered, in the default browser */
pub fn open_release() {
    let Some(url) = menu_version().as_deref().and_then(release_url) else {
        return;
    };
    let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
    unsafe {
        use windows::core::{w, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/** One GET of GitHub's latest release, apart from the server's reads (no token, nothing of the user's): the newer version's tag,
 * Some(None) when none is newer, None when it failed */
fn ask() -> Option<Option<String>> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let response = agent
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "headroom-desktop")
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let text = response
        .into_body()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .ok()?;
    let body: Value = serde_json::from_str(&text).ok()?;
    body.is_object().then(|| newer_in(&body, own()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_tags_written_vx_y_z_are_versions() {
        assert_eq!(parse_tag("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_tag("v10.0.12"), Some((10, 0, 12)));
        for bad in [
            "1.2.3",
            "v1.2",
            "v1.2.3.4",
            "v1.2.3-beta",
            "v1..3",
            "V1.2.3",
            "v1.2.+3",
            "v1.2.3 ",
            "v١.2.3",
            "v99999999999999999999.0.0",
            "",
        ] {
            assert_eq!(parse_tag(bad), None, "{bad}");
        }
    }

    /** The release sets the agent's version; the client says the same one, or it would offer the version it is */
    #[test]
    fn the_app_has_the_releases_version() {
        let agent = include_str!("../../../agent/Cargo.toml");
        let version = agent
            .lines()
            .skip_while(|l| l.trim() != "[package]")
            .find_map(|l| l.trim().strip_prefix("version = \"")?.strip_suffix('"'))
            .expect("the agent's version");
        assert_eq!(env!("CARGO_PKG_VERSION"), version);
        assert_eq!(parse_tag(&format!("v{version}")), Some(own()));
    }

    #[test]
    fn only_a_newer_release_is_taken() {
        let own = (1, 4, 2);
        let rel = |tag: &str| json!({ "tag_name": tag, "draft": false, "prerelease": false, "html_url": "https://example.com" });
        assert_eq!(newer_in(&rel("v1.4.3"), own).as_deref(), Some("v1.4.3"));
        assert_eq!(
            newer_in(&rel("v1.10.0"), own).as_deref(),
            Some("v1.10.0"),
            "compared as numbers"
        );
        assert_eq!(newer_in(&rel("v2.0.0"), own).as_deref(), Some("v2.0.0"));
        assert_eq!(newer_in(&rel("v1.4.2"), own), None, "the same");
        assert_eq!(newer_in(&rel("v1.3.9"), own), None, "older");
        assert_eq!(newer_in(&rel("v1.5.0-rc1"), own), None);
        assert_eq!(newer_in(&rel("nightly"), own), None);
        let mut pre = rel("v9.0.0");
        pre["prerelease"] = json!(true);
        assert_eq!(newer_in(&pre, own), None);
        let mut draft = rel("v9.0.0");
        draft["draft"] = json!(true);
        assert_eq!(newer_in(&draft, own), None);
        assert_eq!(newer_in(&json!({ "tag_name": 9 }), own), None);
        assert_eq!(newer_in(&json!([]), own), None);
    }

    #[test]
    fn the_page_is_built_from_the_tag_only() {
        assert_eq!(
            release_url("v1.2.3").as_deref(),
            Some("https://github.com/n3dypop/headroom/releases/tag/v1.2.3")
        );
        assert_eq!(release_url("v1.2.3/../../evil"), None);
        assert_eq!(release_url("https://example.com"), None);
    }

    #[test]
    fn it_asks_once_a_day_and_tells_once_per_version() {
        let own = (1, 0, 0);
        let never = Kept::default();
        assert!(due(&never, 1_000.0, false));
        let k = took(&never, Some(Some("v1.1.0".into())), 1_000.0);
        assert!(!due(&k, 1_000.0 + DAY_MS - 1.0, false));
        assert!(due(&k, 1_000.0 + DAY_MS, false));
        // Just turned on: an hour after the last time is enough
        assert!(!due(&k, 1_000.0 + HOUR_MS - 1.0, true));
        assert!(due(&k, 1_000.0 + HOUR_MS, true));
        assert!(due(&k, 0.0, false), "the clock moved back");
        // Told once
        assert_eq!(to_tell(&k, own).as_deref(), Some("v1.1.0"));
        // Told once it is shown
        let told = told(&k, "v1.1.0");
        assert_eq!(
            (told.told.as_deref(), told.newest.as_deref()),
            (Some("v1.1.0"), Some("v1.1.0"))
        );
        assert_eq!(to_tell(&told, own), None);
        assert_eq!(
            offered(&told, own).as_deref(),
            Some("v1.1.0"),
            "still offered"
        );
        // The newest goes back to an older release than the one told: not told again (still offered)
        let newer = took(&told, Some(Some("v1.2.0".into())), 2_000.0);
        let newer = self::told(&newer, "v1.2.0");
        let back = took(&newer, Some(Some("v1.1.0".into())), 3_000.0);
        assert_eq!(to_tell(&back, own), None);
        assert_eq!(offered(&back, own).as_deref(), Some("v1.1.0"));
        assert_eq!(
            self::told(&back, "v1.1.0").told.as_deref(),
            Some("v1.2.0"),
            "never an older one over a newer"
        );
        assert_eq!(
            to_tell(&took(&back, Some(Some("v1.3.0".into())), 4_000.0), own).as_deref(),
            Some("v1.3.0")
        );
        // A failure keeps what was known (and waits a day)
        let failed = took(&told, None, 5_000.0);
        assert_eq!(
            (failed.newest.as_deref(), failed.checked_at),
            (Some("v1.1.0"), 5_000.0)
        );
        // A newer one is told again; nothing newer: nothing offered
        let next = took(&told, Some(Some("v1.2.0".into())), 6_000.0);
        assert_eq!(to_tell(&next, own).as_deref(), Some("v1.2.0"));
        let none = took(&told, Some(None), 7_000.0);
        assert_eq!((to_tell(&none, own), offered(&none, own)), (None, None));
        // The app updated meanwhile: not offered any more
        assert_eq!(offered(&k, (1, 1, 0)), None);
        assert_eq!(to_tell(&k, (1, 1, 0)), None);
    }
}
