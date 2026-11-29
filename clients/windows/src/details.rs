//! The Overview in Headroom's window: each provider with every limit and its facts, as the widget's details screen shows them
//! (model::detail_model). A child window drawn with Direct2D (by the CPU), scrolled with the wheel, the keys and its scroll bar;
//! drawn again when the values change and, while shown, every 30 seconds (the ages and times move on). What it draws with is made
//! when it is first shown and goes with the window.

use crate::gfx::{color, pt, rect, Gfx};
use crate::model::{self, DetailLimit, DetailProvider, Pieces, Tile};
use crate::prefs::Theme;
use std::cell::RefCell;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{SetScrollInfo, SetWindowTheme};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/** The window's colours */
#[derive(Clone, Copy)]
pub struct Colors {
    pub bg: &'static str,
    pub side: &'static str,
    pub selected: &'static str,
    pub card: &'static str,
    pub tile: &'static str,
    pub ink: &'static str,
    pub sub: &'static str,
    pub track: &'static str,
    pub warn: &'static str,
    pub field: &'static str,
}

const DARK: Colors = Colors {
    bg: "#18181b",
    side: "#111113",
    selected: "#2c2c32",
    card: "#212125",
    tile: "#2a2a2f",
    ink: "#f2f2f5",
    sub: "#9d9da6",
    track: "#36363c",
    warn: "#ffb35c",
    field: "#2b2b30",
};

const LIGHT: Colors = Colors {
    bg: "#f4f4f6",
    side: "#e9e9ed",
    selected: "#d9d9e1",
    card: "#ffffff",
    tile: "#f1f1f5",
    ink: "#1d1d1f",
    sub: "#6b6b72",
    track: "#e1e1e6",
    warn: "#a45f00",
    field: "#ffffff",
};

const RECENT: &str = "#6B7280";

/** The window is dark: as the theme says, or as Windows' apps are (System, and Liquid Glass, which is the notch's only) */
pub fn dark() -> bool {
    match crate::prefs().theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System | Theme::Glass => !crate::theme::apps_light(),
    }
}

pub fn colors() -> Colors {
    if dark() {
        DARK
    } else {
        LIGHT
    }
}

/** "#rrggbb" as a GDI colour */
pub fn colorref(hex: &str) -> COLORREF {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    COLORREF(((v & 0xff) << 16) | (v & 0xff00) | ((v >> 16) & 0xff))
}

const PAD: f32 = 28.0;
const CARD_PAD: f32 = 16.0;
const GAP: f32 = 12.0;
const TILE_GAP: f32 = 6.0;
const ICON: f32 = 18.0;
/** One wheel notch scrolls this far */
const WHEEL_STEP: f32 = 64.0;
const T_AGES: usize = 1;

struct Formats {
    title: IDWriteTextFormat,
    name: IDWriteTextFormat,
    body: IDWriteTextFormat,
    strong: IDWriteTextFormat,
    left: IDWriteTextFormat,
    small: IDWriteTextFormat,
    caption: IDWriteTextFormat,
    value: IDWriteTextFormat,
}

struct Icon {
    bitmap: ID2D1Bitmap,
    w: f32,
    h: f32,
}

struct Overview {
    hwnd: HWND,
    gfx: Gfx,
    fmt: Formats,
    dpi: f32,
    icons: Vec<(&'static str, Icon)>,
    icons_stale: bool,
    /** Paints in a row that failed: retried at once only a few times (the 30-second redraw tries again after) */
    fails: u32,
    /** How far it is scrolled, and how tall the content was when last drawn (DIPs) */
    scroll: f32,
    height: f32,
}

thread_local! {
    static OVERVIEW: RefCell<Option<Overview>> = const { RefCell::new(None) };
}

fn formats(g: &Gfx) -> Result<Formats> {
    const UI: &str = "Segoe UI Variable Text";
    const DISPLAY: &str = "Segoe UI Variable Display";
    let wrap = |f: IDWriteTextFormat| -> Result<IDWriteTextFormat> {
        unsafe { f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)? };
        Ok(f)
    };
    Ok(Formats {
        title: g.format(DISPLAY, 22.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
        name: g.format(UI, 15.0, DWRITE_FONT_WEIGHT_BOLD)?,
        body: wrap(g.format(UI, 13.0, DWRITE_FONT_WEIGHT_NORMAL)?)?,
        strong: wrap(g.format(UI, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?)?,
        left: g.format(UI, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
        small: wrap(g.format(UI, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?)?,
        caption: g.format(UI, 11.5, DWRITE_FONT_WEIGHT_NORMAL)?,
        value: wrap(g.format(UI, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?)?,
    })
}

/** A laid-out text of at most this width */
fn layout(
    g: &Gfx,
    s: &str,
    f: &IDWriteTextFormat,
    width: f32,
) -> Result<(IDWriteTextLayout, f32, f32)> {
    let text: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let l = g.dw.CreateTextLayout(&text, f, width.max(1.0), 10_000.0)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        l.GetMetrics(&mut m)?;
        Ok((l, m.widthIncludingTrailingWhitespace, m.height))
    }
}

/** Draws a text from (x, y) within a width (when `draw`); its height */
#[allow(clippy::too_many_arguments)]
fn text(
    g: &Gfx,
    draw: bool,
    s: &str,
    f: &IDWriteTextFormat,
    x: f32,
    y: f32,
    width: f32,
    hex: &str,
    a: f32,
) -> Result<f32> {
    let (l, _, h) = layout(g, s, f, width)?;
    if draw {
        unsafe {
            g.rt.DrawTextLayout(pt(x, y), &l, &g.brush(hex, a)?, D2D1_DRAW_TEXT_OPTIONS_NONE)
        };
    }
    Ok(h)
}

/** A limit's bar: the track, then what is likely left after the reset, what is likely used before it, and the recent use */
fn bar(g: &Gfx, c: &Colors, x: f32, y: f32, w: f32, p: Option<&Pieces>, hex: &str) -> Result<()> {
    let track = rect(x, y, x + w, y + 6.0);
    let shape = g.rounded(track, 3.0)?;
    unsafe { g.rt.FillGeometry(&shape, &g.brush(c.track, 1.0)?, None) };
    let Some(p) = p else { return Ok(()) };
    g.push_mask(&shape.into());
    let fade = if p.faded { 0.45 } else { 1.0 };
    let mut bx = x;
    let filled = [
        (p.solid, hex, fade),
        (p.projected, hex, 0.35 * fade),
        (p.recent, RECENT, fade),
    ]
    .into_iter()
    .try_for_each(|(frac, col, a)| {
        let bw = frac as f32 * w;
        if frac > 0.0005 {
            unsafe {
                g.rt.FillRectangle(&rect(bx, y, bx + bw, y + 6.0), &g.brush(col, a)?)
            };
        }
        bx += bw;
        Ok(())
    });
    g.pop_layer();
    filled
}

impl Overview {
    fn new(hwnd: HWND) -> Result<Overview> {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
        let gfx = Gfx::software(dpi)?;
        let fmt = formats(&gfx)?;
        Ok(Overview {
            hwnd,
            gfx,
            fmt,
            dpi,
            icons: Vec::new(),
            icons_stale: true,
            fails: 0,
            scroll: 0.0,
            height: 0.0,
        })
    }

    /** The icons in use (as the notch's: each provider's second when chosen and there, else its first) */
    fn load_icons(&mut self) {
        self.icons.clear();
        let prefs = crate::prefs();
        for p in model::PROVIDER_ORDER {
            let tries = if prefs.alt_icons.contains(&p) {
                [true, false].as_slice()
            } else {
                [false].as_slice()
            };
            let icon = tries.iter().find_map(|&second| {
                let png = crate::art::png(p, second)?;
                let bitmap = self.gfx.png(&png).ok()?;
                let (w, h) = crate::notch::icon_box(crate::notch::png_aspect(&png), ICON);
                Some(Icon { bitmap, w, h })
            });
            if let Some(icon) = icon {
                self.icons.push((p, icon));
            }
        }
        self.icons_stale = false;
    }

    /** The client area's size in DIPs */
    fn size(&self) -> (f32, f32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let k = 96.0 / self.dpi;
        ((r.right - r.left) as f32 * k, (r.bottom - r.top) as f32 * k)
    }

    fn paint(&mut self) {
        let mut ps = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(self.hwnd, &mut ps) };
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32;
        if dpi != self.dpi {
            self.dpi = dpi;
            self.icons_stale = true;
        }
        if self.icons_stale {
            self.load_icons();
        }
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let drawn = self
            .gfx
            .bind(dc, r.right - r.left, r.bottom - r.top, self.dpi)
            .and_then(|_| {
                unsafe { self.gfx.rt.BeginDraw() };
                let painted = self.draw();
                let ended = unsafe { self.gfx.rt.EndDraw(None, None) };
                painted.and(ended)
            });
        if drawn.is_err() {
            // The render target was lost: a new one, and the icons made again on it; drawn again at once at most 3 times in a
            // row so a failure that stays doesn't keep the processor busy
            self.fails += 1;
            if self.gfx.renew(self.dpi).is_ok() {
                self.icons_stale = true;
                if self.fails <= 3 {
                    unsafe {
                        let _ = InvalidateRect(Some(self.hwnd), None, false);
                    }
                }
            }
        } else {
            self.fails = 0;
        }
        unsafe {
            let _ = EndPaint(self.hwnd, &ps);
        }
        self.set_scroll_bar();
    }

    /** The scroll bar for the content's height and the view's */
    fn set_scroll_bar(&mut self) {
        let (_, view_h) = self.size();
        let most = (self.height - view_h).max(0.0);
        if self.scroll > most {
            self.scroll = most;
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
        let info = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: self.height.ceil() as i32,
            nPage: view_h.max(0.0) as u32,
            nPos: self.scroll as i32,
            nTrackPos: 0,
        };
        unsafe {
            SetScrollInfo(self.hwnd, SB_VERT, &info, true);
        }
    }

    fn scroll_to(&mut self, to: f32) {
        let (_, view_h) = self.size();
        let to = to.clamp(0.0, (self.height - view_h).max(0.0)).round();
        if to != self.scroll {
            self.scroll = to;
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
            self.set_scroll_bar();
        }
    }

    fn draw(&mut self) -> Result<()> {
        let c = colors();
        let g = &self.gfx;
        unsafe { g.rt.Clear(Some(&color(c.bg, 1.0))) };
        let (w, _) = self.size();
        let now = crate::now_ms();
        let snap = crate::snapshot();
        let (footer, warn) = crate::footer(&snap, now);
        let view = match snap.mode {
            crate::Mode::Demo => {
                model::sanitize_view(&crate::demo::body(now as f64)).map(std::sync::Arc::new)
            }
            crate::Mode::Live => snap.view.clone(),
            crate::Mode::Setup => None,
        };
        let tz = jiff::tz::TimeZone::system();
        let details = view
            .as_ref()
            .map(|v| model::detail_model(v, now as f64, &tz))
            .unwrap_or_default();
        let mut y = 22.0 - self.scroll;
        // The heading, and where the values come from on its right
        let (fl, fw, _) = layout(g, &footer, &self.fmt.caption, w - 2.0 * PAD)?;
        unsafe {
            g.rt.DrawTextLayout(
                pt(w - PAD - fw, y + 9.0),
                &fl,
                &g.brush(if warn { c.warn } else { c.sub }, 1.0)?,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        text(
            g,
            true,
            "Overview",
            &self.fmt.title,
            PAD,
            y,
            w - 2.0 * PAD - fw - 12.0,
            c.ink,
            1.0,
        )?;
        y += 46.0;
        if details.is_empty() {
            let note = match snap.mode {
                crate::Mode::Setup => "Set your server and read token under Connection.",
                _ => "Nothing to show yet.",
            };
            y += text(
                g,
                true,
                note,
                &self.fmt.body,
                PAD,
                y,
                w - 2.0 * PAD,
                c.sub,
                1.0,
            )?;
        }
        for d in &details {
            let cw = w - 2.0 * PAD;
            let h = self.section(d, PAD, y, cw, false)?;
            let card = g.rounded(rect(PAD, y, PAD + cw, y + h), 12.0)?;
            unsafe { g.rt.FillGeometry(&card, &g.brush(c.card, 1.0)?, None) };
            self.section(d, PAD, y, cw, true)?;
            y += h + GAP;
        }
        self.height = y + self.scroll + 16.0;
        Ok(())
    }

    /** A provider's card: its header, then why it shows nothing or what went wrong, then each limit. Its height */
    fn section(&self, d: &DetailProvider, x: f32, top: f32, w: f32, draw: bool) -> Result<f32> {
        let c = colors();
        let g = &self.gfx;
        let f = &self.fmt;
        let (ix, iw) = (x + CARD_PAD, w - 2.0 * CARD_PAD);
        let mut y = top + CARD_PAD;
        // Header: the icon, the name in the provider's colour, the plan; on the right which PC fetched, how long ago, and the dot
        if draw {
            let cy = y + 10.0;
            match self.icons.iter().find(|(p, _)| *p == d.provider) {
                Some((_, icon)) => unsafe {
                    let lx = ix + (ICON - icon.w) / 2.0;
                    g.rt.DrawBitmap(
                        &icon.bitmap,
                        Some(&rect(lx, cy - icon.h / 2.0, lx + icon.w, cy + icon.h / 2.0)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                },
                None => unsafe {
                    g.rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt(ix + ICON / 2.0, cy),
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        &g.brush(d.color, 1.0)?,
                    );
                },
            }
            let (nl, nw, _) = layout(g, d.name, &f.name, iw)?;
            unsafe {
                g.rt.DrawTextLayout(
                    pt(ix + ICON + 8.0, y),
                    &nl,
                    &g.brush(d.color, 1.0)?,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                )
            };
            if let Some(plan) = d.plan {
                text(
                    g,
                    true,
                    plan,
                    &f.small,
                    ix + ICON + 14.0 + nw,
                    y + 3.0,
                    iw / 2.0,
                    c.sub,
                    1.0,
                )?;
            }
            let from = [d.collector.clone().unwrap_or_default(), d.age.clone()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let dot_x = ix + iw - 4.0;
            unsafe {
                g.rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(dot_x, cy),
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    &g.brush(d.fresh.color, 1.0)?,
                );
            }
            if !from.is_empty() {
                let (l, fw, _) = layout(g, &from, &f.caption, iw / 2.0)?;
                unsafe {
                    g.rt.DrawTextLayout(
                        pt(dot_x - 12.0 - fw, y + 3.0),
                        &l,
                        &g.brush(c.sub, 1.0)?,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    )
                };
            }
        }
        y += 30.0;
        if let Some(m) = &d.message {
            y += text(g, draw, &m.text, &f.strong, ix, y, iw, c.ink, 1.0)?;
            if !m.hint.is_empty() {
                y += 2.0 + text(g, draw, &m.hint, &f.small, ix, y + 2.0, iw, c.sub, 1.0)?;
            }
            y += 10.0;
        }
        if d.missing_five_hour {
            if draw {
                text(g, true, "5h limit", &f.body, ix, y, iw, c.ink, 1.0)?;
                let (l, lw, _) = layout(g, "—", &f.left, iw)?;
                unsafe {
                    g.rt.DrawTextLayout(
                        pt(ix + iw - lw, y - 1.0),
                        &l,
                        &g.brush(c.sub, 1.0)?,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    )
                };
                bar(g, &c, ix, y + 22.0, iw, None, d.color)?;
                text(
                    g,
                    true,
                    "Not available",
                    &f.small,
                    ix,
                    y + 32.0,
                    iw,
                    c.sub,
                    1.0,
                )?;
            }
            y += 56.0;
        }
        for (n, l) in d.limits.iter().enumerate() {
            if n > 0 || d.missing_five_hour {
                y += 8.0;
            }
            y += self.limit(l, d.color, ix, y, iw, draw)?;
        }
        Ok(y - top + CARD_PAD - 4.0)
    }

    /** One limit: its name and what is left, the bar, then its facts as tiles (Reset, Forecast, Confidence; Pace, Recent) */
    fn limit(
        &self,
        l: &DetailLimit,
        hex: &str,
        x: f32,
        top: f32,
        w: f32,
        draw: bool,
    ) -> Result<f32> {
        let c = colors();
        let g = &self.gfx;
        let f = &self.fmt;
        let a = if l.old { 0.6 } else { 1.0 };
        let mut y = top;
        if draw {
            let (lt, lw, _) = layout(g, &l.left, &f.left, w)?;
            unsafe {
                g.rt.DrawTextLayout(
                    pt(x + w - lw, y - 1.0),
                    &lt,
                    &g.brush(c.ink, a)?,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                )
            };
            text(g, true, &l.label, &f.body, x, y, w - lw - 12.0, c.ink, a)?;
            bar(g, &c, x, y + 22.0, w, Some(&l.pieces), hex)?;
        }
        y += 36.0;
        // Three columns: the first three tiles on a row, then Pace two columns wide and Recent
        let col = (w - 2.0 * TILE_GAP) / 3.0;
        let mut rows: Vec<Vec<(&Tile, f32)>> = vec![Vec::new()];
        let mut used = 0;
        for t in &l.tiles {
            let span = if t.wide { 2 } else { 1 };
            if used + span > 3 {
                rows.push(Vec::new());
                used = 0;
            }
            let tw = col * span as f32 + TILE_GAP * (span - 1) as f32;
            rows.last_mut().expect("a row").push((t, tw));
            used += span;
        }
        for row in rows {
            let h = row
                .iter()
                .map(|(t, tw)| self.tile(t, 0.0, 0.0, *tw, false, a))
                .try_fold(0f32, |m, h| h.map(|h| m.max(h)))?;
            if draw {
                let mut tx = x;
                for (t, tw) in &row {
                    let shape = g.rounded(rect(tx, y, tx + tw, y + h), 8.0)?;
                    unsafe { g.rt.FillGeometry(&shape, &g.brush(c.tile, 1.0)?, None) };
                    self.tile(t, tx, y, *tw, true, a)?;
                    tx += tw + TILE_GAP;
                }
            }
            y += h + TILE_GAP;
        }
        Ok(y - top - TILE_GAP)
    }

    /** A tile: its caption, value and gray line. Its height */
    fn tile(&self, t: &Tile, x: f32, top: f32, w: f32, draw: bool, a: f32) -> Result<f32> {
        let c = colors();
        let g = &self.gfx;
        let f = &self.fmt;
        let inner = w - 20.0;
        let mut y = top + 8.0;
        y += text(
            g,
            draw,
            &t.caption,
            &f.caption,
            x + 10.0,
            y,
            inner,
            c.sub,
            a,
        )?;
        y += 1.0;
        let value = if t.warn { c.warn } else { c.ink };
        y += text(g, draw, &t.main, &f.value, x + 10.0, y, inner, value, a)?;
        if !t.sub.is_empty() {
            y += text(g, draw, &t.sub, &f.caption, x + 10.0, y, inner, c.sub, a)?;
        }
        Ok(y - top + 8.0)
    }
}

fn with<R>(f: impl FnOnce(&mut Overview) -> R) -> Option<R> {
    OVERVIEW.with(|o| o.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                // Made when first drawn (the window may be opened at a settings page and never show the Overview)
                OVERVIEW.with(|o| {
                    if let Ok(mut o) = o.try_borrow_mut() {
                        if o.is_none() {
                            *o = Overview::new(hwnd).ok();
                        }
                    }
                });
                if with(Overview::paint).is_none() {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                with(|o| o.set_scroll_bar());
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
                with(|o| o.scroll_to(o.scroll - delta * WHEEL_STEP));
                LRESULT(0)
            }
            WM_VSCROLL => {
                with(|o| {
                    let (_, view_h) = o.size();
                    let to = match SCROLLBAR_COMMAND((wp.0 & 0xffff) as i32) {
                        SB_LINEUP => o.scroll - 40.0,
                        SB_LINEDOWN => o.scroll + 40.0,
                        SB_PAGEUP => o.scroll - view_h * 0.9,
                        SB_PAGEDOWN => o.scroll + view_h * 0.9,
                        SB_TOP => 0.0,
                        SB_BOTTOM => o.height,
                        SB_THUMBTRACK | SB_THUMBPOSITION => {
                            let mut info = SCROLLINFO {
                                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                                fMask: SIF_TRACKPOS,
                                ..Default::default()
                            };
                            let _ = GetScrollInfo(hwnd, SB_VERT, &mut info);
                            info.nTrackPos as f32
                        }
                        _ => o.scroll,
                    };
                    o.scroll_to(to);
                });
                LRESULT(0)
            }
            // The arrows, Page Up and Down, Home and End scroll it (the dialog keys pass the rest on)
            WM_GETDLGCODE => LRESULT(DLGC_WANTARROWS as isize),
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(hwnd));
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let key = (wp.0 & 0xffff) as u16;
                with(|o| {
                    let (_, view_h) = o.size();
                    let to = match key {
                        k if k == VK_UP.0 => o.scroll - 40.0,
                        k if k == VK_DOWN.0 => o.scroll + 40.0,
                        k if k == VK_PRIOR.0 => o.scroll - view_h * 0.9,
                        k if k == VK_NEXT.0 => o.scroll + view_h * 0.9,
                        k if k == VK_HOME.0 => 0.0,
                        k if k == VK_END.0 => o.height,
                        _ => o.scroll,
                    };
                    o.scroll_to(to);
                });
                LRESULT(0)
            }
            WM_TIMER if wp.0 == T_AGES => {
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), T_AGES);
                OVERVIEW.with(|o| {
                    if let Ok(mut o) = o.try_borrow_mut() {
                        *o = None;
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/** The Overview, as a child of Headroom's window (hidden until its page is shown) */
pub fn create(parent: HWND) -> Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = w!("HeadroomOverview");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Overview"),
            WS_CHILD | WS_VSCROLL | WS_CLIPSIBLINGS | WS_TABSTOP,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(hinst.into()),
            None,
        )?;
        set_theme(hwnd);
        Ok(hwnd)
    }
}

/** The scroll bar in the window's light or dark */
pub fn set_theme(hwnd: HWND) {
    unsafe {
        let _ = if dark() {
            SetWindowTheme(hwnd, w!("DarkMode_Explorer"), PCWSTR::null())
        } else {
            SetWindowTheme(hwnd, PCWSTR::null(), PCWSTR::null())
        };
    }
}

/** Shown or hidden: the 30-second redraw runs only while it is shown */
pub fn shown(hwnd: HWND, on: bool) {
    unsafe {
        if on {
            SetTimer(Some(hwnd), T_AGES, 30_000, None);
        } else {
            let _ = KillTimer(Some(hwnd), T_AGES);
        }
    }
}

/** The values changed: drawn again, when it is open */
pub fn changed() {
    with(|o| unsafe {
        let _ = InvalidateRect(Some(o.hwnd), None, false);
    });
}

/** The icons (the choice, the files) or the theme may have changed: the icons read again, and drawn again */
pub fn restyled() {
    with(|o| {
        o.icons_stale = true;
        unsafe {
            let _ = InvalidateRect(Some(o.hwnd), None, false);
        }
    });
}
