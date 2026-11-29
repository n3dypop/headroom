//! The tray icon: its ring shows what is left (the mean over the providers, see ringicon.rs), its tooltip says it per provider;
//! a click opens Headroom's window, and its menu lists each provider, then Open Headroom, Refresh now, Settings… and Quit.

use crate::model::Tray;
use std::cell::RefCell;
use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_REFRESH: u32 = 100;
const ID_SETTINGS: u32 = 101;
const ID_QUIT: u32 = 102;
const ID_OPEN: u32 = 103;
/** The provider lines' ids (shown dimmed: they only read out) */
const ID_LINES: u32 = 200;

struct State {
    hwnd: HWND,
    icon: HICON,
    /** Made here (destroyed when replaced), not the system's shared one */
    icon_owned: bool,
    /** What the icon's ring shows, in whole percents (u32::MAX: not a drawn ring yet), and its size */
    pct: u32,
    size: i32,
    shown: Tray,
    /** Whether the shell has the icon (else it is added again with the next change) */
    added: bool,
    /** Whether the shell took the last change (else it is sent again with the next) */
    sent: bool,
    /** Sent when Explorer starts again: the icon must be added again */
    taskbar_created: u32,
}

thread_local! {
    static TRAY: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn wide_into(dst: &mut [u16], s: &str) {
    let mut n = 0;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16()) {
        *d = c;
        n += 1;
    }
    if n < dst.len() {
        dst[n] = 0;
    } else if let Some(last) = dst.last_mut() {
        *last = 0;
    }
}

fn data(s: &State) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: s.hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: crate::WM_APP_TRAY,
        hIcon: s.icon,
        ..Default::default()
    };
    wide_into(&mut d.szTip, &s.shown.tooltip);
    d
}

/** Adds the icon to the tray; whether the shell has it now. Adding fails when it is there already (Windows also says the
 * taskbar was made again after a DPI change, with the icon still in it): then it is changed in place */
fn add(d: &NOTIFYICONDATAW) -> bool {
    unsafe { Shell_NotifyIconW(NIM_ADD, d).as_bool() || Shell_NotifyIconW(NIM_MODIFY, d).as_bool() }
}

/** Shows new lines, a new tooltip and what is left on the icon (only when they changed). `left`: 0 to 1, None for the icon's
 * usual look */
pub fn set(next: Tray, left: Option<f64>) {
    let pct = crate::ringicon::percent(left);
    let update = TRAY.with(|t| {
        let mut t = t.try_borrow_mut().ok()?;
        let s = t.as_mut()?;
        let size = icon_size(s.hwnd);
        let redraw = s.pct != pct || s.size != size;
        if s.added && s.sent && s.shown == next && !redraw {
            return None;
        }
        if redraw {
            // Kept as it was when a new one can't be made (tried again with the next change)
            if let Ok(icon) = crate::ringicon::make(size, pct) {
                s.replace_icon(icon, true);
                s.pct = pct;
                s.size = size;
            }
        }
        s.shown = next;
        Some((data(s), s.added))
    });
    if let Some((d, added)) = update {
        // Not in the tray yet (adding it failed at start, or after Explorer started again): added now with the change
        let ok = if added {
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) }.as_bool()
        } else {
            add(&d)
        };
        TRAY.with(|t| {
            if let Some(s) = t.try_borrow_mut().ok().as_mut().and_then(|t| t.as_mut()) {
                s.added = s.added || ok;
                s.sent = ok;
            }
        });
    }
}

impl State {
    fn replace_icon(&mut self, icon: HICON, owned: bool) {
        if self.icon_owned {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
        self.icon = icon;
        self.icon_owned = owned;
    }
}

pub fn remove() {
    let Some(s) = TRAY.with(|t| t.try_borrow_mut().ok().and_then(|mut t| t.take())) else {
        return;
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(&s));
        if s.icon_owned {
            let _ = DestroyIcon(s.icon);
        }
    }
}

/** The icon's data as shown now (None while the state is in use or gone) */
fn current() -> Option<NOTIFYICONDATAW> {
    TRAY.with(|t| t.try_borrow().ok().and_then(|t| t.as_ref().map(data)))
}

fn show_menu(hwnd: HWND) {
    // Copied out: the menu runs its own message loop, during which the lines may change
    let lines = TRAY.with(|t| {
        t.try_borrow()
            .ok()
            .and_then(|t| t.as_ref().map(|s| s.shown.lines.clone()))
            .unwrap_or_default()
    });
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (n, line) in lines.iter().enumerate() {
            let text: Vec<u16> = line.encode_utf16().chain([0]).collect();
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                (ID_LINES + n as u32) as usize,
                windows::core::PCWSTR(text.as_ptr()),
            );
        }
        if !lines.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        }
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN as usize, w!("Open Headroom"));
        let _ = AppendMenuW(menu, MF_STRING, ID_REFRESH as usize, w!("Refresh now"));
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS as usize, w!("Settings…"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT as usize, w!("Quit Headroom"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // The menu closes when clicking elsewhere only if its window is in front
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            at.x,
            at.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 as u32 {
            ID_REFRESH => crate::refresh_from_menu(),
            ID_OPEN => crate::settings::open_overview(),
            ID_SETTINGS => crate::settings::open(),
            ID_QUIT => crate::quit(),
            _ => {}
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == crate::WM_APP_TRAY {
        let event = (lp.0 & 0xffff) as u32;
        // A click opens Headroom's window, the other button the menu
        if event == WM_LBUTTONUP {
            crate::settings::open_overview();
        } else if event == WM_RBUTTONUP {
            show_menu(hwnd);
        }
        return LRESULT(0);
    }
    let created = TRAY.with(|t| {
        t.try_borrow()
            .ok()
            .and_then(|t| t.as_ref().map(|s| s.taskbar_created))
    });
    if created == Some(msg) && msg != 0 {
        if let Some(d) = current() {
            let ok = add(&d);
            TRAY.with(|t| {
                if let Some(s) = t.try_borrow_mut().ok().as_mut().and_then(|t| t.as_mut()) {
                    s.added = ok;
                    s.sent = ok;
                }
            });
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/** The tray's icon size, at the DPI the tray window has now */
fn icon_size(hwnd: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let at_dpi = if dpi > 0 {
            GetSystemMetricsForDpi(SM_CXSMICON, dpi)
        } else {
            0
        };
        if at_dpi > 0 {
            at_dpi
        } else {
            GetSystemMetrics(SM_CXSMICON)
        }
    }
}

/** The first icon: the ring in its usual look; else the app's own PNG (which Windows takes as an icon image); else the system's.
 * With whether it was made here, and the ring it shows (u32::MAX when not a drawn one: drawn at the next change) */
fn first_icon(size: i32) -> (HICON, bool, u32) {
    let usual = crate::ringicon::percent(None);
    if let Ok(icon) = crate::ringicon::make(size, usual) {
        return (icon, true, usual);
    }
    // Copied into memory aligned to 4 bytes, as Windows wants it
    let png = include_bytes!("../icons/tray.png");
    let mut words = vec![0u32; png.len().div_ceil(4)];
    let bytes = unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, png.len()) };
    bytes.copy_from_slice(png);
    if let Ok(icon) =
        unsafe { CreateIconFromResourceEx(bytes, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR) }
    {
        return (icon, true, u32::MAX);
    }
    let shared = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    (shared, false, u32::MAX)
}

pub fn create() -> Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = w!("HeadroomTray");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        });
        // A window of its own, never shown, that the menu can bring to the front (the notch never takes the focus)
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Headroom"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let size = icon_size(hwnd);
        let (icon, icon_owned, pct) = first_icon(size);
        let state = State {
            hwnd,
            icon,
            icon_owned,
            pct,
            size,
            added: false,
            sent: false,
            shown: Tray {
                lines: Vec::new(),
                tooltip: "Headroom".to_string(),
            },
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        };
        let mut state = state;
        state.added = add(&data(&state));
        state.sent = state.added;
        TRAY.with(|t| *t.borrow_mut() = Some(state));
    }
    Ok(())
}
