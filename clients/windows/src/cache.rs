//! The last view read, kept in view-cache.json beside the settings so the next start shows it at once (with the widget's note
//! that it can't update), until the first read. Only the server's origin, when it was saved and the view as the server sent it:
//! never the token or its slot. Written only when the view's data version changed or the file is 10 minutes old.

use crate::model::{format_duration, js_round, parse_time, sanitize_view, utf16_prefix, View};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/** How old a saved view may get before the same one is written again */
const REFRESH_MS: f64 = 600_000.0;
/** The widget's warning mark (drawn as text, not as an emoji) */
const WARN_MARK: &str = "\u{26a0}\u{fe0e}";

/** What was written last: the origin, the view's data version, and when (ms) */
pub type Saved = (String, u64, f64);

/** %APPDATA%\Headroom\view-cache.json */
pub fn path() -> Option<PathBuf> {
    Some(crate::server::settings_path()?.with_file_name("view-cache.json"))
}

/** A time as toISOString writes it */
pub fn iso(ms: f64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64)
        .map(|t| format!("{t:.3}"))
        .unwrap_or_default()
}

/** The file's text for a view read from a server */
pub fn text(origin: &str, body: &Value, now: f64) -> String {
    json!({ "saved_at": iso(now), "origin": origin, "view": body }).to_string()
}

/** The saved view, only if it is for this server and the widget would show it (its readCache): the view and when it was saved
 * ("" when that isn't known) */
pub fn read(text: &str, origin: &str) -> Option<(View, String)> {
    let cached: Value = serde_json::from_str(text).ok()?;
    if cached.get("origin").and_then(Value::as_str) != Some(origin) {
        return None;
    }
    let view = sanitize_view(cached.get("view")?)?;
    let saved = cached
        .get("saved_at")
        .and_then(Value::as_str)
        .map_or("", |s| utf16_prefix(s, 40));
    Some((view, saved.to_string()))
}

/** The widget's note over values it saved before (its cachedNote) */
pub fn note(saved_at: &str, now: f64) -> String {
    let t = parse_time(Some(saved_at));
    if t.is_nan() {
        return format!("{WARN_MARK} Can't update · showing last data");
    }
    let minutes = js_round((now - t) / 60_000.0).max(0.0);
    format!(
        "{WARN_MARK} Can't update · data from {} ago",
        format_duration(minutes)
    )
}

/** Whether a view just read is written: another server or data version than the last written, or that one 10 minutes old (or
 * of an unknown time) */
pub fn due(last: Option<&Saved>, origin: &str, data_version: u64, now: f64) -> bool {
    last.is_none_or(|(o, v, at)| {
        let fresh = (now - at) < REFRESH_MS;
        o != origin || *v != data_version || !fresh
    })
}

/** Writes the text beside the file, to be put in place by `commit` (a write cut short never leaves half a file) */
pub fn stage(text: &str) -> Option<PathBuf> {
    let file = path()?;
    let dir = file.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).ok()?;
    Some(tmp)
}

/** Puts a staged file in place (or drops it when `keep` is false) */
pub fn commit(tmp: &Path, keep: bool) -> bool {
    let done = keep && path().is_some_and(|file| std::fs::rename(tmp, file).is_ok());
    if !done {
        let _ = std::fs::remove_file(tmp);
    }
    done
}

/** The saved view at the start, if the file is there */
pub fn load(origin: &str) -> Option<(View, String)> {
    read(&std::fs::read_to_string(path()?).ok()?, origin)
}

/** The file goes (other settings never show it) */
pub fn forget() {
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/parity.json")).unwrap()
    }

    #[test]
    fn the_note_is_the_widgets() {
        let f = fixture();
        let notes = f["cached_notes"].as_array().unwrap();
        assert!(notes.len() >= 6);
        for n in notes {
            let saved = n["saved_at"].as_str().unwrap();
            let now = parse_time(n["now"].as_str());
            assert_eq!(note(saved, now), n["note"].as_str().unwrap(), "{saved}");
        }
    }

    #[test]
    fn only_the_same_servers_view_is_read_back() {
        let body = crate::demo::body("three", 1_794_834_300_000.0);
        let t = text("https://a.example", &body, 1_794_834_300_000.0);
        let (view, saved) = read(&t, "https://a.example").unwrap();
        assert_eq!(view.data_version, 1);
        assert_eq!(saved, "2026-11-16T13:05:00.000Z");
        assert!(read(&t, "https://b.example").is_none(), "another server's");
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(
            v.as_object().unwrap().keys().collect::<Vec<_>>().len(),
            3,
            "the origin, the time and the view only"
        );
        // A view the widget refuses, or a file that isn't one
        let bad = json!({ "saved_at": "x", "origin": "https://a.example", "view": { "view_version": 2 } });
        assert!(read(&bad.to_string(), "https://a.example").is_none());
        assert!(read("not json", "https://a.example").is_none());
        // No time saved: shown, with the note that doesn't say how old
        let no_time = json!({ "origin": "https://a.example", "view": body });
        assert_eq!(
            read(&no_time.to_string(), "https://a.example").unwrap().1,
            ""
        );
    }

    #[test]
    fn a_view_is_written_when_it_changed_or_got_old() {
        let last: Saved = ("https://a.example".into(), 7, 1_000_000.0);
        assert!(due(None, "https://a.example", 7, 0.0));
        assert!(!due(
            Some(&last),
            "https://a.example",
            7,
            1_000_000.0 + 599_999.0
        ));
        assert!(due(
            Some(&last),
            "https://a.example",
            7,
            1_000_000.0 + 600_000.0
        ));
        assert!(due(Some(&last), "https://a.example", 8, 1_000_001.0));
        assert!(due(Some(&last), "https://b.example", 7, 1_000_001.0));
        assert!(due(
            Some(&("https://a.example".into(), 7, f64::NAN)),
            "https://a.example",
            7,
            0.0
        ));
    }
}
