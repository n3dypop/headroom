//! Headroom's window: a sidebar with the Overview (details.rs: every limit and its facts) and the settings, in five sections:
//! Notifications (limit alerts and time reminders), Connection (the server, the read token, which goes to the credential store
//! only, and the sample switch; saved with Save), Placement, Appearance and Behavior (each change but the connection's is shown and
//! saved at once). Light or dark as the theme says.

use crate::prefs::{FoldDelay, OpenOn, Prefs, Size, Theme, Tint};
use std::cell::{Cell, RefCell};
use windows::core::{w, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_NEXT, VK_PRIOR, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/** The trackbar's position, and centred or right-aligned static text (not in the bindings' features used here) */
const TBM_GETPOS: u32 = WM_USER;
const SS_CENTER: u32 = 1;
const SS_RIGHT: u32 = 2;
const SS_NOTIFY: u32 = 0x100;

// Connection
const ID_URL: i32 = 10;
const ID_TOKEN: i32 = 11;
const ID_DEMO: i32 = 12;
const ID_REMOVE: i32 = 13;
const ID_TOKEN_HINT: i32 = 15;
const ID_URL_HINT: i32 = 17;
const ID_LEAD: i32 = 18;
const ID_URL_LABEL: i32 = 19;
const ID_TOKEN_LABEL: i32 = 20;
const ID_SAMPLE_LABEL: i32 = 21;
const ID_SAMPLE: i32 = 22;
// Placement
const ID_SCREEN_LABEL: i32 = 30;
const ID_SCREEN: i32 = 31;
const ID_SCREEN_HINT: i32 = 32;
const ID_POS_LABEL: i32 = 33;
const ID_POS: i32 = 34;
const ID_POS_TOP: i32 = 35;
const ID_POS_MID: i32 = 36;
const ID_POS_BOTTOM: i32 = 37;
const ID_SIZE_LABEL: i32 = 38;
const ID_SIZE: i32 = 39;
// Appearance
const ID_THEME_LABEL: i32 = 50;
const ID_THEME: i32 = 51;
const ID_GLASS_LABEL: i32 = 52;
const ID_BACKDROP: i32 = 53;
const ID_BACKDROP_HINT: i32 = 54;
const ID_TINT_LABEL: i32 = 55;
const ID_TINT: i32 = 56;
const ID_MOTION: i32 = 57;
const ID_ICONS_LABEL: i32 = 58;
const ID_ICONS_HINT: i32 = 59;
/** The second-icon checkboxes: their providers and names, in the order they are shown */
const ID_ALT: [i32; 3] = [60, 61, 62];
const ALT_PROVIDERS: [&str; 3] = ["claude", "codex", "gemini"];
const ALT_NAMES: [&str; 3] = ["Claude", "Codex", "Gemini"];
// Behavior
const ID_OPEN_LABEL: i32 = 70;
const ID_OPEN: i32 = 71;
const ID_FOLD_LABEL: i32 = 72;
const ID_FOLD: i32 = 73;
const ID_FULL: i32 = 74;
const ID_STARTUP: i32 = 75;
const ID_UPDATES: i32 = 76;
const ID_UPDATES_HINT: i32 = 77;
// Notifications
const ID_NOTIFY_LABEL: i32 = 80;
const ID_ALERTS: i32 = 81;
const ID_ALERTS_HINT: i32 = 82;
const ID_REMINDERS: i32 = 83;
const ID_REMINDERS_HINT: i32 = 84;
const ID_NOTIFY_HINT: i32 = 85;
// The settings' sections
const ID_STATUS: i32 = 14;
/** Save is the default button (Enter, in Connection); Esc closes the window */
const ID_SAVE: i32 = IDOK.0;
const ID_CLOSE: i32 = IDCANCEL.0;
/** A checkbox's text is a label of its own (its colour follows the window's light or dark): its id is the box's plus this */
const LABEL: i32 = 1000;

const WIDTH: i32 = 860;
const HEIGHT: i32 = 600;
/** The least height of the client area at 96 DPI when it is fitted to a small screen: the lowest settings (the icon choices)
 * and the status line under them all show, apart */
const MIN_HEIGHT: i32 = 424;
/** The status line's place above the client area's bottom, and its height */
const STATUS_UP: i32 = 44;
const STATUS_H: i32 = 36;
/** The sidebar's width */
const SIDE: i32 = 200;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(
    WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0,
);

/** The pages: the Overview, then the settings' sections */
const OVERVIEW: usize = 0;
const CONNECTION: usize = 1;
const APPEARANCE: usize = 3;
const NOTIFICATIONS: usize = 5;
/** The sidebar's entries, in a list box the keyboard reaches: name and page (None: a heading, not chosen) */
const NAV: [(&str, Option<usize>); 7] = [
    ("Overview", Some(OVERVIEW)),
    ("Settings", None),
    ("Notifications", Some(NOTIFICATIONS)),
    ("Connection", Some(CONNECTION)),
    ("Placement", Some(2)),
    ("Appearance", Some(APPEARANCE)),
    ("Behavior", Some(4)),
];
/** An entry's height, and where the list starts, at 96 DPI */
const NAV_H: i32 = 34;
const NAV_TOP: i32 = 60;
const ID_NAV: i32 = 90;
const LBS_NOTIFY: u32 = 0x1;
const LBS_OWNERDRAWFIXED: u32 = 0x10;
const LBS_HASSTRINGS: u32 = 0x40;
const LBS_NOINTEGRALHEIGHT: u32 = 0x100;

const SIZES: [(&str, Size); 3] = [
    ("Small", Size::Small),
    ("Normal", Size::Normal),
    ("Large", Size::Large),
];
const THEMES: [(&str, Theme); 4] = [
    ("System (as Windows' apps are)", Theme::System),
    ("Dark", Theme::Dark),
    ("Light", Theme::Light),
    ("Liquid Glass", Theme::Glass),
];
const TINTS: [(&str, Tint); 3] = [
    ("Clear", Tint::Clear),
    ("Dark", Tint::Dark),
    ("Light", Tint::Light),
];
const OPENS: [(&str, OpenOn); 2] = [
    ("When the pointer touches it", OpenOn::Hover),
    ("When it is clicked", OpenOn::Click),
];
const DELAYS: [(&str, FoldDelay); 3] = [
    ("Quickly", FoldDelay::Short),
    ("After a moment", FoldDelay::Normal),
    ("Slowly", FoldDelay::Long),
];

thread_local! {
    static HWND_NOW: Cell<isize> = const { Cell::new(0) };
    static OVERVIEW_NOW: Cell<isize> = const { Cell::new(0) };
    static FONTS: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
    /** The window's background and the fields' (in the dark) */
    static BRUSHES: Cell<(isize, isize, isize)> = const { Cell::new((0, 0, 0)) };
    static PAGE: Cell<usize> = const { Cell::new(0) };
    /** Headroom's window is minimized (restoring it fits it to its screen again) */
    static MINIMIZED: Cell<bool> = const { Cell::new(false) };
    /** The screens' device names, in the order of the screen list ("" for automatic) */
    static SCREENS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /** Which of ALT_PROVIDERS has a second icon now (the others' choices are kept as they are, not shown) */
    static ALT_HAS: Cell<[bool; 3]> = const { Cell::new([false; 3]) };
    /** Filling the controls: their changes aren't taken as the user's */
    static LOADING: Cell<bool> = const { Cell::new(false) };
    /** The glass's choices apply (the Liquid Glass theme): else their labels are gray */
    static GLASS_ON: Cell<bool> = const { Cell::new(false) };
    /** The sample is chosen in the Connection page (its list applies): else its label is gray */
    static SAMPLE_ON: Cell<bool> = const { Cell::new(false) };
    /** The entry chosen in the sidebar's list before (which way the keyboard moved, past the heading) */
    static NAV_LAST: Cell<usize> = const { Cell::new(0) };
}

/** The window while it is open (the message loop hands it the keyboard: Tab, Enter, Esc) */
pub fn hwnd() -> Option<HWND> {
    let h = HWND_NOW.with(Cell::get);
    (h != 0).then_some(HWND(h as *mut _))
}

fn overview() -> Option<HWND> {
    let h = OVERVIEW_NOW.with(Cell::get);
    (h != 0).then_some(HWND(h as *mut _))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn item(dlg: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(dlg), id).unwrap_or_default() }
}

/** A control and, for a checkbox, its label */
fn with_label(dlg: HWND, id: i32, f: impl Fn(HWND)) {
    f(item(dlg, id));
    let label = item(dlg, id + LABEL);
    if !label.is_invalid() {
        f(label);
    }
}

fn send(dlg: HWND, id: i32, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(item(dlg, id), msg, Some(WPARAM(wp)), Some(LPARAM(lp))).0 }
}

fn set_text(dlg: HWND, id: i32, s: &str) {
    let text = wide(s);
    unsafe {
        let _ = SetWindowTextW(item(dlg, id), PCWSTR(text.as_ptr()));
    }
}

fn get_text(dlg: HWND, id: i32) -> String {
    let h = item(dlg, id);
    unsafe {
        let n = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

fn cue(dlg: HWND, id: i32, s: &str) {
    let text = wide(s);
    send(dlg, id, EM_SETCUEBANNER, 1, text.as_ptr() as isize);
}

fn checked(dlg: HWND, id: i32) -> bool {
    unsafe { IsDlgButtonChecked(dlg, id) == BST_CHECKED.0 }
}

fn check(dlg: HWND, id: i32, on: bool) {
    unsafe {
        let _ = CheckDlgButton(dlg, id, if on { BST_CHECKED } else { BST_UNCHECKED });
    }
}

/** Fills a drop-down list and selects an entry */
fn fill(dlg: HWND, id: i32, names: &[String], selected: usize) {
    send(dlg, id, CB_RESETCONTENT, 0, 0);
    for n in names {
        let t = wide(n);
        send(dlg, id, CB_ADDSTRING, 0, t.as_ptr() as isize);
    }
    send(dlg, id, CB_SETCURSEL, selected, 0);
}

/** A drop-down list of named values, with the current one selected */
fn fill_named<T: PartialEq + Copy>(dlg: HWND, id: i32, names: &[(&str, T)], now: T) {
    let list: Vec<String> = names.iter().map(|(n, _)| n.to_string()).collect();
    fill(
        dlg,
        id,
        &list,
        names.iter().position(|(_, t)| *t == now).unwrap_or(0),
    );
}

fn selected<T: Copy>(dlg: HWND, id: i32, names: &[(&str, T)], default: T) -> T {
    let i = send(dlg, id, CB_GETCURSEL, 0, 0);
    usize::try_from(i)
        .ok()
        .and_then(|i| names.get(i))
        .map_or(default, |(_, t)| *t)
}

/** Fills the connection fields from the settings (the token itself is never shown, only whether one is kept) */
fn load(dlg: HWND) {
    let (url, has_token, demo) = crate::settings_now();
    set_text(dlg, ID_URL, &url);
    set_text(dlg, ID_TOKEN, "");
    cue(
        dlg,
        ID_TOKEN,
        if has_token {
            "Saved (leave empty to keep it)"
        } else {
            ""
        },
    );
    check(dlg, ID_DEMO, demo);
    enable_sample(dlg, demo);
    set_text(
        dlg,
        ID_TOKEN_HINT,
        &format!(
            "A read token for this PC (not a PC's write token). Kept in Windows Credential Manager. Time zone: {}.",
            crate::server::local_time_zone()
        ),
    );
}

/** The screens, from left to right, for the screen list (automatic first) */
fn load_screens(dlg: HWND, display: &str) {
    let monitors = crate::screens::list();
    let many = monitors.len() > 1;
    let mut names = vec!["Automatic (the screen furthest right)".to_string()];
    let mut keys = vec![String::new()];
    for (n, m) in monitors.iter().enumerate() {
        let w = m.bounds.right - m.bounds.left;
        let h = m.bounds.bottom - m.bounds.top;
        let side = match (many, n) {
            (false, _) => "",
            (true, 0) => ", left",
            (true, n) if n + 1 == monitors.len() => ", right",
            _ => ", middle",
        };
        let main = if m.primary { ", main" } else { "" };
        names.push(format!("{} ({w}×{h}{side}{main})", m.name));
        keys.push(m.device.clone());
    }
    let mut at = keys.iter().position(|k| k == display).unwrap_or(0);
    if !display.is_empty() && at == 0 {
        // Chosen before, not connected now: kept, and the notch is on the automatic one meanwhile
        names.push("A screen not connected now (automatic meanwhile)".to_string());
        keys.push(display.to_string());
        at = keys.len() - 1;
    }
    fill(dlg, ID_SCREEN, &names, at);
    SCREENS.with(|s| *s.borrow_mut() = keys);
}

/** Fills the placement, appearance and behavior sections from the prefs */
fn load_prefs(dlg: HWND) {
    LOADING.with(|l| l.set(true));
    let p = crate::prefs();
    load_screens(dlg, &p.display);
    send(dlg, ID_POS, TBM_SETRANGE, 1, (100 << 16) as isize);
    send(dlg, ID_POS, TBM_SETTICFREQ, 25, 0);
    send(dlg, ID_POS, TBM_SETPAGESIZE, 0, 10);
    send(dlg, ID_POS, TBM_SETPOS, 1, p.position as isize);
    fill_named(dlg, ID_SIZE, &SIZES, p.size);
    fill_named(dlg, ID_THEME, &THEMES, p.theme);
    check(dlg, ID_BACKDROP, p.glass_backdrop);
    fill_named(dlg, ID_TINT, &TINTS, p.glass_tint);
    check(dlg, ID_MOTION, p.motion);
    fill_named(dlg, ID_OPEN, &OPENS, p.open_on);
    fill_named(dlg, ID_FOLD, &DELAYS, p.fold_delay);
    check(dlg, ID_FULL, p.hide_fullscreen);
    check(dlg, ID_ALERTS, p.notify_alerts);
    check(dlg, ID_REMINDERS, p.notify_reminders);
    check(dlg, ID_UPDATES, p.check_updates);
    fill_named(
        dlg,
        ID_SAMPLE,
        &crate::demo::SCENARIOS.map(|(n, t)| (t, n)),
        p.demo_scenario,
    );
    load_icons(dlg, &p);
    check(dlg, ID_STARTUP, crate::startup::enabled());
    enable_glass(dlg, p.theme == Theme::Glass);
    LOADING.with(|l| l.set(false));
}

/** The second-icon checkboxes: one per provider that has a second icon (read again from the icon folder each time) */
fn load_icons(dlg: HWND, p: &Prefs) {
    let has = ALT_PROVIDERS.map(crate::art::has_alt);
    ALT_HAS.with(|h| h.set(has));
    let any = has.contains(&true);
    for (n, provider) in ALT_PROVIDERS.into_iter().enumerate() {
        check(dlg, ID_ALT[n], has[n] && p.alt_icons.contains(&provider));
        // None to choose: the boxes aren't shown, only where to put the icons
        let shown = any && PAGE.with(Cell::get) == APPEARANCE;
        with_label(dlg, ID_ALT[n], |h| unsafe {
            let _ = EnableWindow(h, has[n]);
            let _ = ShowWindow(h, if shown { SW_SHOW } else { SW_HIDE });
        });
    }
    let folder =
        crate::art::folder().map_or_else(String::new, |d| d.join("alt").display().to_string());
    set_text(
        dlg,
        ID_ICONS_HINT,
        &if any {
            "Use the second icon for:".to_string()
        } else {
            format!("Put a second set of icons in {folder} to choose between them.")
        },
    );
}

/** The glass's choices only matter with the Liquid Glass theme */
fn enable_glass(dlg: HWND, on: bool) {
    // The box and the list are turned off; their labels only turn gray (Windows draws a turned-off label embossed, which reads
    // badly in the dark)
    GLASS_ON.with(|g| g.set(on));
    for id in [ID_BACKDROP, ID_TINT] {
        unsafe {
            let _ = EnableWindow(item(dlg, id), on);
        }
    }
    for id in [ID_BACKDROP + LABEL, ID_BACKDROP_HINT, ID_TINT_LABEL] {
        unsafe {
            let _ = InvalidateRect(Some(item(dlg, id)), None, true);
        }
    }
}

/** The sample's list only matters while the sample is chosen (its label only turns gray, as the glass's) */
fn enable_sample(dlg: HWND, on: bool) {
    SAMPLE_ON.with(|s| s.set(on));
    unsafe {
        let _ = EnableWindow(item(dlg, ID_SAMPLE), on);
        let _ = InvalidateRect(Some(item(dlg, ID_SAMPLE_LABEL)), None, true);
    }
}

/** The prefs as the controls show them */
fn prefs_shown(dlg: HWND) -> Prefs {
    let d = crate::prefs();
    let screen = send(dlg, ID_SCREEN, CB_GETCURSEL, 0, 0);
    let display = SCREENS.with(|s| {
        usize::try_from(screen)
            .ok()
            .and_then(|i| s.borrow().get(i).cloned())
            .unwrap_or_else(|| d.display.clone())
    });
    Prefs {
        display,
        position: send(dlg, ID_POS, TBM_GETPOS, 0, 0).clamp(0, 100) as u8,
        size: selected(dlg, ID_SIZE, &SIZES, d.size),
        theme: selected(dlg, ID_THEME, &THEMES, d.theme),
        glass_backdrop: checked(dlg, ID_BACKDROP),
        glass_tint: selected(dlg, ID_TINT, &TINTS, d.glass_tint),
        open_on: selected(dlg, ID_OPEN, &OPENS, d.open_on),
        fold_delay: selected(dlg, ID_FOLD, &DELAYS, d.fold_delay),
        motion: checked(dlg, ID_MOTION),
        hide_fullscreen: checked(dlg, ID_FULL),
        notify_alerts: checked(dlg, ID_ALERTS),
        notify_reminders: checked(dlg, ID_REMINDERS),
        check_updates: checked(dlg, ID_UPDATES),
        demo_scenario: selected(
            dlg,
            ID_SAMPLE,
            &crate::demo::SCENARIOS.map(|(n, t)| (t, n)),
            d.demo_scenario,
        ),
        // A provider whose second icon isn't there now keeps its choice (the icon may come back)
        alt_icons: {
            let has = ALT_HAS.with(Cell::get);
            crate::model::PROVIDER_ORDER
                .into_iter()
                .filter(|p| match ALT_PROVIDERS.iter().position(|a| a == p) {
                    Some(n) if has[n] => checked(dlg, ID_ALT[n]),
                    _ => d.alt_icons.contains(p),
                })
                .collect()
        },
    }
}

/** A change in placement, appearance or behavior: shown at once, and saved unless `write` is false (the slider while it is
 * being dragged) */
fn take_prefs(dlg: HWND, write: bool) {
    take_prefs_saying(dlg, write, "Saved.");
}

/** The same, saying `done` when they were saved */
fn take_prefs_saying(dlg: HWND, write: bool, done: &str) {
    if LOADING.with(Cell::get) {
        return;
    }
    let p = prefs_shown(dlg);
    enable_glass(dlg, p.theme == Theme::Glass);
    match crate::set_prefs(p, write) {
        Ok(()) => set_text(dlg, ID_STATUS, if write { done } else { "" }),
        Err(e) => set_text(
            dlg,
            ID_STATUS,
            &format!("{e}: shown until Headroom ends, but not saved."),
        ),
    }
    // The theme, or the icons, may have changed
    apply_theme(dlg);
    crate::details::restyled();
}

fn command(dlg: HWND, id: i32, code: u32) {
    match id {
        ID_NAV if code == LBN_SELCHANGE => {
            let at = send(dlg, ID_NAV, LB_GETCURSEL, 0, 0);
            let pick = usize::try_from(at).ok().and_then(|i| {
                // The heading: the entry after it, or before it when moving up
                let up = NAV_LAST.with(Cell::get) > i;
                NAV.get(i).and_then(|(_, p)| *p).or_else(|| {
                    let j = if up { i.checked_sub(1)? } else { i + 1 };
                    NAV.get(j).and_then(|(_, p)| *p)
                })
            });
            if let Some(page) = pick {
                show_page(dlg, page);
            }
        }
        // A checkbox's label: as a click on its box
        _ if id > LABEL && code == STN_CLICKED => {
            send(dlg, id - LABEL, BM_CLICK, 0, 0);
        }
        ID_SAVE if PAGE.with(Cell::get) == CONNECTION => {
            let url = get_text(dlg, ID_URL);
            // Out of the field at once: it never stays in the window, whether the save works or not
            let token = get_text(dlg, ID_TOKEN);
            set_text(dlg, ID_TOKEN, "");
            let typed = !token.trim().is_empty();
            let demo = checked(dlg, ID_DEMO);
            match crate::save_settings(&url, Some(token).filter(|t| !t.trim().is_empty()), demo) {
                Ok(()) => {
                    load(dlg);
                    set_text(dlg, ID_STATUS, "Saved.");
                }
                Err(e) => {
                    let again = if !typed {
                        String::new()
                    } else {
                        " Enter the token again.".to_string()
                    };
                    set_text(dlg, ID_STATUS, &format!("{e}.{again}").replace("..", "."));
                }
            }
        }
        ID_REMOVE if code == BN_CLICKED => match crate::remove_token() {
            Ok(done) => {
                load(dlg);
                set_text(
                    dlg,
                    ID_STATUS,
                    if done == crate::Removed::Nothing {
                        "There is no token to remove."
                    } else if done == crate::Removed::Kept {
                        "Token removed. Its entry couldn't be deleted (it is never read): remove the headroom-desktop one in Credential Manager."
                    } else {
                        "Token removed."
                    },
                );
            }
            Err(e) => set_text(dlg, ID_STATUS, &e),
        },
        ID_CLOSE => unsafe {
            let _ = DestroyWindow(dlg);
        },
        ID_DEMO if code == BN_CLICKED => enable_sample(dlg, checked(dlg, ID_DEMO)),
        ID_SCREEN | ID_SIZE | ID_THEME | ID_TINT | ID_OPEN | ID_FOLD if code == CBN_SELCHANGE => {
            take_prefs(dlg, true)
        }
        // Beside the server's fields, which still need Save: nothing here says they were saved
        ID_SAMPLE if code == CBN_SELCHANGE => take_prefs_saying(dlg, true, "Sample shown."),
        ID_BACKDROP | ID_MOTION | ID_FULL | ID_ALERTS | ID_REMINDERS | ID_UPDATES
            if code == BN_CLICKED =>
        {
            take_prefs(dlg, true)
        }
        _ if ID_ALT.contains(&id) && code == BN_CLICKED => take_prefs(dlg, true),
        ID_STARTUP if code == BN_CLICKED => {
            let on = checked(dlg, ID_STARTUP);
            match crate::startup::set(on) {
                Ok(()) => set_text(dlg, ID_STATUS, "Saved."),
                Err(e) => {
                    check(dlg, ID_STARTUP, !on);
                    set_text(dlg, ID_STATUS, &format!("{e}."));
                }
            }
        }
        _ => {}
    }
}

/** Shows one page: the Overview, or a section's controls (and hides the others') */
fn show_page(dlg: HWND, page: usize) {
    PAGE.with(|p| p.set(page));
    if let Some(i) = NAV.iter().position(|(_, p)| *p == Some(page)) {
        NAV_LAST.with(|n| n.set(i));
        send(dlg, ID_NAV, LB_SETCURSEL, i, 0);
        unsafe {
            let _ = InvalidateRect(Some(item(dlg, ID_NAV)), None, true);
        }
    }
    let any_alt = ALT_HAS.with(Cell::get).contains(&true);
    for c in controls() {
        // The second-icon boxes only when there is a second icon to choose
        let shown = c.page.is_some_and(|p| p == page) && (any_alt || !ID_ALT.contains(&c.id))
            || c.page.is_none() && page != OVERVIEW;
        with_label(dlg, c.id, |h| unsafe {
            let _ = ShowWindow(h, if shown { SW_SHOW } else { SW_HIDE });
        });
    }
    if let Some(o) = overview() {
        unsafe {
            let _ = ShowWindow(o, if page == OVERVIEW { SW_SHOW } else { SW_HIDE });
        }
        crate::details::shown(o, page == OVERVIEW);
    }
    set_text(
        dlg,
        ID_STATUS,
        if page == CONNECTION {
            ""
        } else {
            "Changes here are shown and saved at once."
        },
    );
    unsafe {
        // The sidebar's selection
        let _ = InvalidateRect(Some(dlg), None, true);
    }
}

/** The window's own light or dark: the title bar, the controls' look, the brushes they are drawn with */
fn apply_theme(dlg: HWND) {
    let dark = crate::details::dark();
    let c = crate::details::colors();
    unsafe {
        let on = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(
            dlg,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &on as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
        for ctl in controls() {
            let look = match (dark, ctl.class) {
                (false, _) => None,
                (true, "EDIT" | "COMBOBOX") => Some(w!("DarkMode_CFD")),
                (true, "BUTTON") => Some(w!("DarkMode_Explorer")),
                _ => None,
            };
            let h = item(dlg, ctl.id);
            let _ = match look {
                Some(l) => SetWindowTheme(h, l, PCWSTR::null()),
                None => SetWindowTheme(h, PCWSTR::null(), PCWSTR::null()),
            };
        }
        let (old_bg, old_field, old_side) = BRUSHES.with(|b| {
            b.replace((
                CreateSolidBrush(crate::details::colorref(c.bg)).0 as isize,
                CreateSolidBrush(crate::details::colorref(c.field)).0 as isize,
                CreateSolidBrush(crate::details::colorref(c.side)).0 as isize,
            ))
        });
        for b in [old_bg, old_field, old_side] {
            if b != 0 {
                let _ = DeleteObject(HGDIOBJ(b as *mut _));
            }
        }
        if let Some(o) = overview() {
            crate::details::set_theme(o);
        }
        let _ = RedrawWindow(
            Some(dlg),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME,
        );
    }
}

/** The sidebar: Headroom's icon, name and version, then the pages, the selected one marked */
fn paint_sidebar(dlg: HWND, dc: HDC) {
    let c = crate::details::colors();
    let dpi = unsafe { GetDpiForWindow(dlg) }.max(96) as i32;
    let s = |v: i32| v * dpi / 96;
    let (body, head) = FONTS.with(Cell::get);
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(dlg, &mut r);
        let side = CreateSolidBrush(crate::details::colorref(c.side));
        FillRect(
            dc,
            &RECT {
                right: s(SIDE),
                ..r
            },
            side,
        );
        let _ = DeleteObject(side.into());
        SetBkMode(dc, TRANSPARENT);
        if let Ok(icon) = crate::ringicon::make(s(22), crate::ringicon::percent(None)) {
            let _ = DrawIconEx(dc, s(20), s(20), icon, s(22), s(22), 0, None, DI_NORMAL);
            let _ = DestroyIcon(icon);
        }
        // Draws one line and gives the right end a left-aligned text has
        let text = |s_: &str, rect: RECT, font: isize, hex: &str, align: DRAW_TEXT_FORMAT| {
            let old = SelectObject(dc, HGDIOBJ(font as *mut _));
            SetTextColor(dc, crate::details::colorref(hex));
            let mut t: Vec<u16> = s_.encode_utf16().collect();
            let (mut r, mut own) = (rect, rect);
            DrawTextW(
                dc,
                &mut t,
                &mut own,
                DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
            );
            DrawTextW(
                dc,
                &mut t,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | align | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            own.right
        };
        let name = RECT {
            left: s(50),
            top: s(18),
            right: s(SIDE - 10),
            bottom: s(44),
        };
        let end = text("Headroom", name, head, c.ink, DT_LEFT);
        let version = concat!("v", env!("CARGO_PKG_VERSION"));
        // In what the name leaves (Windows' text size makes both larger)
        let rest = RECT {
            left: end + s(8),
            right: s(SIDE - 16),
            ..name
        };
        if rest.left < rest.right {
            text(version, rest, body, c.sub, DT_RIGHT | DT_END_ELLIPSIS);
        }
    }
}

/** One entry of the sidebar's list: the chosen page marked, the heading gray, a focus mark when the list has the keyboard */
fn draw_nav(dis: &DRAWITEMSTRUCT) {
    let Some((name, page)) = NAV.get(dis.itemID as usize).copied() else {
        return;
    };
    let c = crate::details::colors();
    let dpi = unsafe { GetDpiForWindow(dis.hwndItem) }.max(96) as i32;
    let s = |v: i32| v * dpi / 96;
    let (body, head) = FONTS.with(Cell::get);
    let now = PAGE.with(Cell::get);
    let dc = dis.hDC;
    let r = dis.rcItem;
    unsafe {
        let side = CreateSolidBrush(crate::details::colorref(c.side));
        FillRect(dc, &r, side);
        let _ = DeleteObject(side.into());
        let chosen = page == Some(now);
        if chosen {
            let sel = CreateSolidBrush(crate::details::colorref(c.selected));
            let pen = SelectObject(dc, GetStockObject(NULL_PEN));
            let old = SelectObject(dc, sel.into());
            let _ = RoundRect(
                dc,
                r.left,
                r.top + s(1),
                r.right,
                r.bottom - s(1),
                s(10),
                s(10),
            );
            SelectObject(dc, old);
            SelectObject(dc, pen);
            let _ = DeleteObject(sel.into());
        }
        SetBkMode(dc, TRANSPARENT);
        let font = if chosen { head } else { body };
        let old = SelectObject(dc, HGDIOBJ(font as *mut _));
        SetTextColor(
            dc,
            crate::details::colorref(if page.is_some() { c.ink } else { c.sub }),
        );
        let mut t: Vec<u16> = name.encode_utf16().collect();
        let mut tr = RECT {
            left: r.left + s(12),
            ..r
        };
        DrawTextW(
            dc,
            &mut t,
            &mut tr,
            DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        if (dis.itemState.0 & ODS_FOCUS.0) != 0 && GetFocus() == dis.hwndItem {
            let _ = DrawFocusRect(dc, &r);
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                let id = (wp.0 & 0xffff) as i32;
                let code = ((wp.0 >> 16) & 0xffff) as u32;
                command(hwnd, id, code);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let bg = BRUSHES.with(Cell::get).0;
                if bg == 0 {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                FillRect(HDC(wp.0 as *mut _), &r, HBRUSH(bg as *mut _));
                LRESULT(1)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                paint_sidebar(hwnd, dc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            // The sidebar's list: its entries drawn here, a choice opens that page (the heading passes to the entry after it)
            WM_MEASUREITEM if wp.0 as i32 == ID_NAV => {
                let m = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                m.itemHeight = (NAV_H * GetDpiForWindow(hwnd).max(96) as i32 / 96) as u32;
                LRESULT(1)
            }
            WM_DRAWITEM if wp.0 as i32 == ID_NAV => {
                draw_nav(&*(lp.0 as *const DRAWITEMSTRUCT));
                LRESULT(1)
            }
            // The position slider: shown as it moves, saved when it is let go
            WM_HSCROLL => {
                if HWND(lp.0 as *mut _) == item(hwnd, ID_POS) {
                    let code = (wp.0 & 0xffff) as u32;
                    take_prefs(hwnd, code == TB_ENDTRACK);
                }
                LRESULT(0)
            }
            // Screens connected or taken away: the list again, and the window fitted to its screen again
            WM_DISPLAYCHANGE => {
                LOADING.with(|l| l.set(true));
                load_screens(hwnd, &crate::prefs().display);
                LOADING.with(|l| l.set(false));
                refit(hwnd, false);
                LRESULT(0)
            }
            // Windows' apps turned light or dark: the window follows when its theme is System. The work area changed (the
            // taskbar moved or grew): fitted again
            WM_SETTINGCHANGE => {
                if wp.0 as u32 == SPI_SETWORKAREA.0 {
                    refit(hwnd, false);
                }
                apply_theme(hwnd);
                crate::details::restyled();
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            // Labels and checkboxes on the window's background, in its colours
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let c = crate::details::colors();
                let dc = HDC(wp.0 as *mut _);
                SetBkMode(dc, TRANSPARENT);
                let id = GetDlgCtrlID(HWND(lp.0 as *mut _));
                let hint = [
                    ID_URL_HINT,
                    ID_TOKEN_HINT,
                    ID_SCREEN_HINT,
                    ID_BACKDROP_HINT,
                    ID_ICONS_HINT,
                    ID_ALERTS_HINT,
                    ID_REMINDERS_HINT,
                    ID_NOTIFY_HINT,
                    ID_UPDATES_HINT,
                    ID_POS_TOP,
                    ID_POS_MID,
                    ID_POS_BOTTOM,
                ]
                .contains(&id);
                let off = (!GLASS_ON.with(Cell::get)
                    && [ID_BACKDROP + LABEL, ID_BACKDROP_HINT, ID_TINT_LABEL].contains(&id))
                    || (!SAMPLE_ON.with(Cell::get) && id == ID_SAMPLE_LABEL);
                SetTextColor(
                    dc,
                    crate::details::colorref(if hint || off { c.sub } else { c.ink }),
                );
                let bg = BRUSHES.with(Cell::get).0;
                if bg != 0 {
                    LRESULT(bg)
                } else {
                    LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
                }
            }
            // The fields and the lists in the dark
            // The sidebar's list, in the sidebar's colour
            WM_CTLCOLORLISTBOX if HWND(lp.0 as *mut _) == item(hwnd, ID_NAV) => {
                LRESULT(BRUSHES.with(Cell::get).2)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if crate::details::dark() => {
                let c = crate::details::colors();
                let dc = HDC(wp.0 as *mut _);
                SetTextColor(dc, crate::details::colorref(c.ink));
                SetBkColor(dc, crate::details::colorref(c.field));
                LRESULT(BRUSHES.with(Cell::get).1)
            }
            // Moved to a screen of another scale: its own size at the new DPI (not the suggested one, which keeps a size cut to a
            // smaller screen before), where Windows suggests it, cut to that screen's work area; then the controls and fonts
            WM_DPICHANGED => {
                let dpi = ((wp.0 >> 16) & 0xffff) as u32;
                let at = *(lp.0 as *const RECT);
                let (fw, fh) = outer(WIDTH, HEIGHT, dpi);
                // The screen is the one Windows suggests it for (the restored size could reach back into the one it left)
                let r = fitted(
                    RECT {
                        left: at.left,
                        top: at.top,
                        right: at.left + fw,
                        bottom: at.top + fh,
                    },
                    &at,
                    dpi,
                );
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                lay_out(hwnd, ((wp.0 >> 16) & 0xffff) as u32);
                LRESULT(0)
            }
            // Moved: fitted again to the screen it was left on
            WM_EXITSIZEMOVE => {
                refit(hwnd, true);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            // Minimized, the Overview isn't seen: its 30-second redraw stops, and starts again when restored
            WM_SIZE => {
                if let Some(o) = overview() {
                    let seen = wp.0 as u32 != SIZE_MINIMIZED && PAGE.with(Cell::get) == OVERVIEW;
                    crate::details::shown(o, seen);
                }
                // Restored: fitted to its screen again (the screens or the work area may have changed meanwhile)
                let was = MINIMIZED.with(|m| m.replace(wp.0 as u32 == SIZE_MINIMIZED));
                if was && wp.0 as u32 == SIZE_RESTORED {
                    refit(hwnd, false);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                HWND_NOW.with(|h| h.set(0));
                OVERVIEW_NOW.with(|h| h.set(0));
                let (a, b) = FONTS.with(Cell::take);
                let (c, d, e) = BRUSHES.with(Cell::take);
                for f in [a, b, c, d, e] {
                    if f != 0 {
                        let _ = DeleteObject(HGDIOBJ(f as *mut _));
                    }
                }
                LRESULT(0)
            }
            // Gone with its children (the Overview's drawing too): what it took is handed back
            WM_NCDESTROY => {
                trim();
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/** The window's size for a client area of `w`×`h` (at 96 DPI) at a DPI */
fn outer(w: i32, h: i32, dpi: u32) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: w * dpi as i32 / 96,
        bottom: h * dpi as i32 / 96,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, WS_EX_CONTROLPARENT, dpi);
    }
    (r.right - r.left, r.bottom - r.top)
}

/** A window rectangle fitted to a work area: no larger (but no shorter than `least`, nor narrower than the settings), and moved
 * inside it (from its top left, if it is still larger) */
fn fit_in(r: RECT, a: RECT, least: (i32, i32)) -> RECT {
    let w = (r.right - r.left).min(a.right - a.left).max(least.0);
    let h = (r.bottom - r.top).min(a.bottom - a.top).max(least.1);
    let left = r.left.min(a.right - w).max(a.left);
    let top = r.top.min(a.bottom - h).max(a.top);
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/** A window rectangle fitted to the work area of the screen `on` is on, at a DPI */
fn fitted(r: RECT, on: &RECT, dpi: u32) -> RECT {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromRect(on, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return r;
        }
        fit_in(r, info.rcWork, outer(WIDTH, MIN_HEIGHT, dpi))
    }
}

/** The Overview beside the sidebar, down to the client area's bottom or the work area's, whichever is higher: on a screen lower
 * than the window, it scrolls to its end within what can be seen */
fn place_overview(dlg: HWND, dpi: u32) {
    let Some(o) = overview() else { return };
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(dlg, &mut r);
        let mut top = POINT::default();
        let _ = ClientToScreen(dlg, &mut top);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut h = r.bottom;
        if GetMonitorInfoW(MonitorFromWindow(dlg, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            h = h.min(info.rcWork.bottom - top.y).max(0);
        }
        let side = SIDE * dpi as i32 / 96;
        let _ = SetWindowPos(
            o,
            None,
            side,
            0,
            r.right - side,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/** Fitted again to the screen it is on, at its own size. After the user moved it, only when that changes its size (it stays where it
 * was left otherwise); when the screens or the work area change, also moved back inside */
fn refit(hwnd: HWND, moved: bool) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut now = RECT::default();
        let _ = GetWindowRect(hwnd, &mut now);
        let (fw, fh) = outer(WIDTH, HEIGHT, dpi);
        let r = fitted(
            RECT {
                left: now.left,
                top: now.top,
                right: now.left + fw,
                bottom: now.top + fh,
            },
            &now,
            dpi,
        );
        let resized =
            r.right - r.left != now.right - now.left || r.bottom - r.top != now.bottom - now.top;
        if resized || (!moved && (r.left, r.top) != (now.left, now.top)) {
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            lay_out(hwnd, dpi);
        } else {
            place_overview(hwnd, dpi);
        }
    }
}

/** Hands back the memory the window took: the heap's free blocks, and the pages not in use now (they come back when needed) */
fn trim() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessHeap() -> isize;
        fn HeapCompact(heap: isize, flags: u32) -> usize;
        fn GetCurrentProcess() -> isize;
        fn SetProcessWorkingSetSize(process: isize, minimum: usize, maximum: usize) -> i32;
    }
    unsafe {
        HeapCompact(GetProcessHeap(), 0);
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/** The message font at this window's DPI, and a bold one for the labels that head a choice */
fn fonts(dpi: u32) -> (HFONT, HFONT) {
    unsafe {
        let mut m = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            m.cbSize,
            Some(&mut m as *mut _ as *mut _),
            0,
            dpi,
        );
        let body = CreateFontIndirectW(&m.lfMessageFont);
        let mut head = m.lfMessageFont;
        head.lfWeight = FW_SEMIBOLD.0 as i32;
        (body, CreateFontIndirectW(&head))
    }
}

/** Ctrl+Tab and Ctrl+Page Down go to the next page, with Shift or Page Up the one before, as between tabs: whether the key was
 * one of those, for Headroom's window */
pub fn key(msg: &MSG) -> bool {
    let Some(dlg) = hwnd() else { return false };
    if msg.message != WM_KEYDOWN || !unsafe { IsChild(dlg, msg.hwnd).as_bool() || msg.hwnd == dlg }
    {
        return false;
    }
    let down = |k: u16| unsafe { GetKeyState(k as i32) } < 0;
    let key = (msg.wParam.0 & 0xffff) as u16;
    if !down(VK_CONTROL.0) {
        return false;
    }
    let step: isize = match key {
        k if k == VK_TAB.0 && down(VK_SHIFT.0) => -1,
        k if k == VK_TAB.0 || k == VK_NEXT.0 => 1,
        k if k == VK_PRIOR.0 => -1,
        _ => return false,
    };
    let pages: Vec<usize> = NAV.iter().filter_map(|(_, p)| *p).collect();
    let now = PAGE.with(Cell::get);
    let at = pages.iter().position(|p| *p == now).unwrap_or(0) as isize;
    let next = pages[(at + step).rem_euclid(pages.len() as isize) as usize];
    show_page(dlg, next);
    true
}

/** Opens Headroom's window at a page (or brings it to the front there) */
fn open_at(page: usize) {
    if let Some(h) = hwnd() {
        // The icon folder read again, as when it opens
        LOADING.with(|l| l.set(true));
        load_icons(h, &crate::prefs());
        LOADING.with(|l| l.set(false));
        crate::notch::post_place();
        show_page(h, page);
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
        }
        return;
    }
    if let Err(e) = build(page) {
        eprintln!("settings: {e}");
    }
}

/** Opens the settings (Connection) */
pub fn open() {
    open_at(CONNECTION);
}

/** Opens the Overview */
pub fn open_overview() {
    open_at(OVERVIEW);
}

/** One control of the window: its class, text, style, id, place (at 96 DPI), section (None: every section) and whether it heads
 * a choice (bold). A checkbox's text goes in a label of its own beside the box */
struct Control {
    class: &'static str,
    text: &'static str,
    style: u32,
    id: i32,
    rect: (i32, i32, i32, i32),
    page: Option<usize>,
    head: bool,
    checkbox: bool,
}

/** A section's content: from here, this wide */
const X: i32 = SIDE + 32;
const CW: i32 = WIDTH - SIDE - 64;
const LEAD: &str = "Shows the usage limits your Headroom server has. It reads the server every 5 minutes at most, and never touches Claude, Codex or Gemini itself.";
const BACKDROP_HINT: &str = "While the notch is open it reads the part of the screen right behind it, in memory only: nothing is saved or sent. While this is on, screenshots and recordings leave the notch out. Off, it only looks like glass.";
const ALERTS_HINT: &str = "A limit reached and usable again, 80% of a weekly or monthly limit, the PCs no longer sending values, a sign-in needed. With time reminders off, also a limit about to run out.";
const REMINDERS_HINT: &str =
    "15 minutes before a limit is forecast to run out, and when a used-up limit resets.";
const NOTIFY_HINT: &str = "Told while Headroom runs and reads the server (not with the sample), as Windows notifications: Windows' notification settings decide how they show. A click on one opens the Overview.";

fn controls() -> Vec<Control> {
    let tab = WS_TABSTOP.0;
    let list = CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0 | tab;
    let c = |class, text, style, id, rect, page: usize| Control {
        class,
        text,
        style,
        id,
        rect,
        page: Some(page),
        head: false,
        checkbox: false,
    };
    let head = |text, id, rect, page| Control {
        head: true,
        ..c("STATIC", text, 0, id, rect, page)
    };
    let label = |text, id, rect, page| c("STATIC", text, 0, id, rect, page);
    let check = |text, id, rect, page| Control {
        checkbox: true,
        ..c("BUTTON", text, BS_AUTOCHECKBOX as u32 | tab, id, rect, page)
    };
    vec![
        // Connection
        label(LEAD, ID_LEAD, (X, 28, CW, 36), 1),
        head("Server", ID_URL_LABEL, (X, 78, CW, 18), 1),
        c("EDIT", "", ES_AUTOHSCROLL as u32 | tab, ID_URL, (X, 98, CW, 24), 1),
        label(
            "The https:// address of your Worker, with the host name only.",
            ID_URL_HINT,
            (X, 126, CW, 18),
            1,
        ),
        head("Read token", ID_TOKEN_LABEL, (X, 156, CW, 18), 1),
        c(
            "EDIT",
            "",
            (ES_AUTOHSCROLL | ES_PASSWORD) as u32 | tab,
            ID_TOKEN,
            (X, 176, CW, 24),
            1,
        ),
        label("", ID_TOKEN_HINT, (X, 204, CW, 34), 1),
        check("Show sample data instead of the server", ID_DEMO, (X, 246, CW, 22), 1),
        label("Sample", ID_SAMPLE_LABEL, (X + 24, 280, 60, 18), 1),
        c("COMBOBOX", "", list, ID_SAMPLE, (X + 88, 276, 320, 300), 1),
        c("BUTTON", "Save", BS_DEFPUSHBUTTON as u32 | tab, ID_SAVE, (X, 318, 96, 28), 1),
        c(
            "BUTTON",
            "Remove token",
            BS_PUSHBUTTON as u32 | tab,
            ID_REMOVE,
            (X + 104, 318, 120, 28),
            1,
        ),
        // Placement
        head("Screen", ID_SCREEN_LABEL, (X, 32, CW, 18), 2),
        c("COMBOBOX", "", list, ID_SCREEN, (X, 52, CW, 240), 2),
        label(
            "On the automatic one the pointer stops at the notch's edge, as no screen is right of it.",
            ID_SCREEN_HINT,
            (X, 82, CW, 34),
            2,
        ),
        head("Position on the edge", ID_POS_LABEL, (X, 126, CW, 18), 2),
        c(
            "msctls_trackbar32",
            "",
            (TBS_HORZ | TBS_AUTOTICKS) | tab,
            ID_POS,
            (X - 6, 146, CW + 12, 32),
            2,
        ),
        label("Top", ID_POS_TOP, (X, 180, 80, 18), 2),
        Control {
            style: SS_CENTER,
            ..label("Middle", ID_POS_MID, (X + CW / 2 - 40, 180, 80, 18), 2)
        },
        Control {
            style: SS_RIGHT,
            ..label("Bottom", ID_POS_BOTTOM, (X + CW - 80, 180, 80, 18), 2)
        },
        head("Size", ID_SIZE_LABEL, (X, 216, CW, 18), 2),
        c("COMBOBOX", "", list, ID_SIZE, (X, 236, 200, 200), 2),
        // Appearance
        head("Theme", ID_THEME_LABEL, (X, 32, CW, 18), 3),
        c("COMBOBOX", "", list, ID_THEME, (X, 52, 280, 200), 3),
        head("Liquid Glass", ID_GLASS_LABEL, (X, 98, CW, 18), 3),
        check("Blur and bend what is behind it", ID_BACKDROP, (X, 120, CW, 22), 3),
        label(BACKDROP_HINT, ID_BACKDROP_HINT, (X + 24, 144, CW - 24, 52), 3),
        label("Tint", ID_TINT_LABEL, (X, 206, 60, 18), 3),
        c("COMBOBOX", "", list, ID_TINT, (X + 64, 202, 160, 200), 3),
        check(
            "Animations (opening, folding and moving the card)",
            ID_MOTION,
            (X, 246, CW, 22),
            3,
        ),
        head("Icons", ID_ICONS_LABEL, (X, 288, CW, 18), 3),
        label("", ID_ICONS_HINT, (X, 310, CW, 34), 3),
        check(ALT_NAMES[0], ID_ALT[0], (X, 348, 120, 22), 3),
        check(ALT_NAMES[1], ID_ALT[1], (X + 130, 348, 120, 22), 3),
        check(ALT_NAMES[2], ID_ALT[2], (X + 260, 348, 120, 22), 3),
        // Behavior
        head("Open the notch", ID_OPEN_LABEL, (X, 32, CW, 18), 4),
        c("COMBOBOX", "", list, ID_OPEN, (X, 52, 300, 200), 4),
        head("Fold it after the pointer leaves", ID_FOLD_LABEL, (X, 94, CW, 18), 4),
        c("COMBOBOX", "", list, ID_FOLD, (X, 114, 300, 200), 4),
        check(
            "Hide it while a full-screen app (a game, a video) is in front",
            ID_FULL,
            (X, 160, CW, 22),
            4,
        ),
        check(
            "Start Headroom when you sign in to Windows",
            ID_STARTUP,
            (X, 190, CW, 22),
            4,
        ),
        check("Check for new versions", ID_UPDATES, (X, 220, CW, 22), 4),
        label(
            "Asks GitHub once a day which version is the newest; nothing else is sent.",
            ID_UPDATES_HINT,
            (X + 24, 244, CW - 24, 34),
            4,
        ),
        // Notifications
        head("Notifications", ID_NOTIFY_LABEL, (X, 32, CW, 18), NOTIFICATIONS),
        check("Limit alerts", ID_ALERTS, (X, 58, CW, 22), NOTIFICATIONS),
        label(
            ALERTS_HINT,
            ID_ALERTS_HINT,
            (X + 24, 82, CW - 24, 52),
            NOTIFICATIONS,
        ),
        check("Time reminders", ID_REMINDERS, (X, 142, CW, 22), NOTIFICATIONS),
        label(
            REMINDERS_HINT,
            ID_REMINDERS_HINT,
            (X + 24, 166, CW - 24, 34),
            NOTIFICATIONS,
        ),
        label(
            NOTIFY_HINT,
            ID_NOTIFY_HINT,
            (X, 214, CW, 52),
            NOTIFICATIONS,
        ),
        // In every section
        Control {
            page: None,
            ..label("", ID_STATUS, (X, HEIGHT - STATUS_UP, CW, STATUS_H), 1)
        },
    ]
}

/** Places and sizes the controls (a checkbox's box, then its label) and the Overview, and sets their fonts for a DPI (at the
 * start, and when the window moves to a screen of another scale) */
fn lay_out(dlg: HWND, dpi: u32) {
    let s = |v: i32| v * dpi as i32 / 96;
    let (body, head) = fonts(dpi);
    let (old_body, old_head) = FONTS.with(|f| f.replace((body.0 as isize, head.0 as isize)));
    unsafe {
        let place = |h: HWND, x: i32, y: i32, cw: i32, ch: i32, font: HFONT| {
            let _ = SetWindowPos(
                h,
                None,
                s(x),
                s(y),
                s(cw),
                s(ch),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            SendMessageW(
                h,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        };
        let mut client = RECT::default();
        let _ = GetClientRect(dlg, &mut client);
        let bottom = client.bottom * 96 / dpi as i32;
        for c in controls() {
            let (x, mut y, cw, ch) = c.rect;
            // The status line at the bottom, however tall the window could be
            if c.id == ID_STATUS {
                y = (bottom - STATUS_UP).max(0);
            }
            let font = if c.head { head } else { body };
            if c.checkbox {
                // The box only (its own text is cut off), then the label beside it
                place(item(dlg, c.id), x, y, 16, ch, font);
                place(
                    item(dlg, c.id + LABEL),
                    x + 22,
                    y + 2,
                    cw - 22,
                    ch - 2,
                    font,
                );
            } else {
                place(item(dlg, c.id), x, y, cw, ch, font);
            }
        }
        place_overview(dlg, dpi);
        // The sidebar's list, under Headroom's name
        let nav = item(dlg, ID_NAV);
        let _ = SetWindowPos(
            nav,
            None,
            s(10),
            s(NAV_TOP),
            s(SIDE - 20),
            s(NAV_H) * NAV.len() as i32 + s(4),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        SendMessageW(
            nav,
            WM_SETFONT,
            Some(WPARAM(body.0 as usize)),
            Some(LPARAM(1)),
        );
        SendMessageW(
            nav,
            LB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(s(NAV_H) as isize)),
        );
        for f in [old_body, old_head] {
            if f != 0 {
                let _ = DeleteObject(HGDIOBJ(f as *mut _));
            }
        }
        let _ = InvalidateRect(Some(dlg), None, true);
    }
}

fn build(page: usize) -> Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = w!("HeadroomSettings");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let dlg = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            w!("Headroom"),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIDTH,
            HEIGHT,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        // The client area at the window's DPI, centered on the primary work area; once more if the move took it to a screen of
        // another scale (the controls are laid out after, at the DPI it ends at)
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut area as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let place = |dpi: u32| {
            let (w, h) = outer(WIDTH, HEIGHT, dpi);
            // Centered, and no larger than the work area (a high scale on a small screen) but never so short that the settings
            // and the status line meet: the Overview scrolls
            let left = area.left + (area.right - area.left - w) / 2;
            let top = area.top + (area.bottom - area.top - h) / 2;
            let r = fit_in(
                RECT {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                },
                area,
                outer(WIDTH, MIN_HEIGHT, dpi),
            );
            let _ = SetWindowPos(
                dlg,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER,
            );
        };
        let mut dpi = GetDpiForWindow(dlg).max(96);
        place(dpi);
        let now = GetDpiForWindow(dlg).max(96);
        if now != dpi {
            dpi = now;
            place(dpi);
        }
        {
            let nav = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("LISTBOX"),
                w!("Pages"),
                WINDOW_STYLE(
                    LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
                ) | WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP,
                0,
                0,
                0,
                0,
                Some(dlg),
                Some(HMENU(ID_NAV as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            for (name, _) in NAV {
                let t = wide(name);
                SendMessageW(
                    nav,
                    LB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(t.as_ptr() as isize)),
                );
            }
        }
        for c in controls() {
            let create = |text: &str, class: &str, style: u32, id: i32| {
                let t = wide(text);
                let class_name = wide(class);
                let ex = if class == "EDIT" {
                    WS_EX_CLIENTEDGE
                } else {
                    WINDOW_EX_STYLE(0)
                };
                let _ = CreateWindowExW(
                    ex,
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(t.as_ptr()),
                    // Clipped to the ones above (the status line stays drawn over what it overlaps)
                    WINDOW_STYLE(style) | WS_CHILD | WS_CLIPSIBLINGS,
                    0,
                    0,
                    0,
                    0,
                    Some(dlg),
                    Some(HMENU(id as isize as *mut _)),
                    Some(hinst.into()),
                    None,
                );
            };
            if c.checkbox {
                create(c.text, c.class, c.style, c.id);
                create(c.text, "STATIC", SS_NOTIFY, c.id + LABEL);
            } else {
                create(c.text, c.class, c.style, c.id);
            }
        }
        HWND_NOW.with(|h| h.set(dlg.0 as isize));
        if let Ok(o) = crate::details::create(dlg) {
            OVERVIEW_NOW.with(|h| h.set(o.0 as isize));
        }
        apply_theme(dlg);
        lay_out(dlg, dpi);
        cue(dlg, ID_URL, "https://headroom.example.workers.dev");
        load(dlg);
        load_prefs(dlg);
        show_page(dlg, page);
        // The notch reads the icon folder again too (icons put there since are taken up)
        crate::notch::post_place();
        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetForegroundWindow(dlg);
        if page == CONNECTION {
            let _ = SetFocus(Some(item(dlg, ID_URL)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /** At the least height, every setting ends above the status line (a list counts as its closed height) */
    #[test]
    fn the_least_height_keeps_the_settings_clear_of_the_status_line() {
        let status = MIN_HEIGHT - STATUS_UP;
        for c in controls().iter().filter(|c| c.page.is_some()) {
            let (_, y, _, h) = c.rect;
            let h = if c.class == "COMBOBOX" { 24 } else { h };
            assert!(y + h + 8 <= status, "{} ends at {}", c.id, y + h);
        }
    }

    /** Every setting fits the width */
    #[test]
    fn the_settings_fit_the_width() {
        for c in controls() {
            let (x, _, w, _) = c.rect;
            assert!(x + w <= WIDTH - 20, "{} ends at {}", c.id, x + w);
        }
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn fitting_cuts_to_the_work_area_but_not_below_the_least() {
        let area = rect(0, 0, 1000, 500);
        // Cut to the area's height, moved inside it
        let r = fit_in(rect(100, 100, 900, 700), area, (800, 300));
        assert_eq!((r.left, r.top, r.right, r.bottom), (100, 0, 900, 500));
        // An area shorter than the least: the least, from the area's top
        let r = fit_in(rect(100, 100, 900, 700), rect(0, 0, 1000, 200), (800, 300));
        assert_eq!((r.left, r.top, r.right, r.bottom), (100, 0, 900, 300));
        // Narrower too: from its left
        let r = fit_in(rect(100, 100, 900, 700), rect(50, 0, 600, 200), (800, 300));
        assert_eq!((r.left, r.right), (50, 850));
    }
}
