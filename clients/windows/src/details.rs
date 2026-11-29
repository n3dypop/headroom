//! The Overview in Headroom's window: each provider with every limit and its facts, as the widget's details screen shows them
//! (model::detail_model). A child window drawn with Direct2D (by the CPU), scrolled with the wheel, the keys and its scroll bar;
//! drawn again when the values change and, while shown, every 30 seconds (the ages and times move on). What it draws with is made
//! when it is first shown and goes with the window. Under the providers, the week's chart and the history, as the widget's details
//! screen has them (week::chart_model, week::history_model), from what weekly.rs reads while the Overview is shown.

use crate::gfx::{color, pt, rect, Gfx};
use crate::model::{self, DetailLimit, DetailProvider, Pieces, Tile, View};
use crate::prefs::Theme;
use crate::week::{self, Chart, Event, HistoryDay, Point};
use std::cell::RefCell;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN};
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
/** The chart's plot height, a history row's icon, and the plot's faint lines */
const CHART_H: f32 = 160.0;
const HISTORY_ICON: f32 = 14.0;
const GRID: &str = "#8e8e93";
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
    /** The chart's weekday labels (today's bold) and its scale */
    label: IDWriteTextFormat,
    label_today: IDWriteTextFormat,
    tiny: IDWriteTextFormat,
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
        label: g.format(UI, 11.0, DWRITE_FONT_WEIGHT_NORMAL)?,
        label_today: g.format(UI, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
        tiny: g.format(UI, 9.0, DWRITE_FONT_WEIGHT_NORMAL)?,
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
            crate::Mode::Demo => model::sanitize_view(&crate::demo::body(snap.demo, now as f64))
                .map(std::sync::Arc::new),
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
        // The week's chart and the history: the sample's series in the sample (no history); in live mode what was read while shown
        if let Some(view) = view.as_ref() {
            let cw = w - 2.0 * PAD;
            match snap.mode {
                crate::Mode::Demo => {
                    let series = crate::demo::series(snap.demo, view, now as f64);
                    y = self.week(view, &series, None, y, cw, now as f64, &tz)?;
                }
                crate::Mode::Live => {
                    crate::weekly::want(self.hwnd, view);
                    y = crate::weekly::with(view, |series, events| {
                        self.week(view, series, events, y, cw, now as f64, &tz)
                    })?;
                }
                crate::Mode::Setup => {}
            }
        }
        self.height = y + self.scroll + 16.0;
        Ok(())
    }

    /** The week's chart card and the history card under the providers (each only when it has something to show). Where they end */
    #[allow(clippy::too_many_arguments)]
    fn week(
        &self,
        view: &View,
        series: &[(&'static str, Vec<Point>)],
        events: Option<&[Event]>,
        mut y: f32,
        w: f32,
        now: f64,
        tz: &jiff::tz::TimeZone,
    ) -> Result<f32> {
        let g = &self.gfx;
        let c = colors();
        let iw = w - 2.0 * CARD_PAD;
        if let Some(chart) = week::chart_model(view, series, now, tz, iw as f64, CHART_H as f64) {
            let h = self.chart(&chart, PAD, y, w, false)?;
            let card = g.rounded(rect(PAD, y, PAD + w, y + h), 12.0)?;
            unsafe { g.rt.FillGeometry(&card, &g.brush(c.card, 1.0)?, None) };
            self.chart(&chart, PAD, y, w, true)?;
            y += h + GAP;
        }
        if let Some(events) = events {
            let days = week::history_model(events, None, now, tz);
            let h = self.history(&days, PAD, y, w, false)?;
            let card = g.rounded(rect(PAD, y, PAD + w, y + h), 12.0)?;
            unsafe { g.rt.FillGeometry(&card, &g.brush(c.card, 1.0)?, None) };
            self.history(&days, PAD, y, w, true)?;
            y += h + GAP;
        }
        Ok(y)
    }

    /** A line style: plain, dashed (lengths in DIPs) or with round joins and ends */
    fn stroke(&self, dash: &[f32], width: f32, round: bool) -> Result<ID2D1StrokeStyle> {
        let cap = if round {
            D2D1_CAP_STYLE_ROUND
        } else {
            D2D1_CAP_STYLE_FLAT
        };
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: cap,
            endCap: cap,
            dashCap: D2D1_CAP_STYLE_FLAT,
            lineJoin: if round {
                D2D1_LINE_JOIN_ROUND
            } else {
                D2D1_LINE_JOIN_MITER
            },
            miterLimit: 10.0,
            dashStyle: if dash.is_empty() {
                D2D1_DASH_STYLE_SOLID
            } else {
                D2D1_DASH_STYLE_CUSTOM
            },
            dashOffset: 0.0,
        };
        // Direct2D counts dashes in line widths
        let dashes: Vec<f32> = dash.iter().map(|d| d / width).collect();
        unsafe {
            self.gfx
                .d2d
                .CreateStrokeStyle(&props, (!dashes.is_empty()).then_some(dashes.as_slice()))
        }
    }

    /** A polyline, its points from (ox, oy) */
    fn polyline(&self, points: &[[f64; 2]], ox: f32, oy: f32) -> Result<ID2D1PathGeometry> {
        unsafe {
            let path = self.gfx.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            let p = |q: &[f64; 2]| pt(ox + q[0] as f32, oy + q[1] as f32);
            sink.BeginFigure(p(&points[0]), D2D1_FIGURE_BEGIN_HOLLOW);
            let rest: Vec<_> = points[1..].iter().map(p).collect();
            sink.AddLines(&rest);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            Ok(path)
        }
    }

    /** The week's chart: the heading with the providers on its right, the plot, the weekday labels and what the lines are. Its height */
    fn chart(&self, ch: &Chart, x: f32, top: f32, w: f32, draw: bool) -> Result<f32> {
        let c = colors();
        let g = &self.gfx;
        let f = &self.fmt;
        let (ix, iw) = (x + CARD_PAD, w - 2.0 * CARD_PAD);
        let mut y = top + CARD_PAD;
        if draw {
            text(
                g,
                true,
                "Weekly usage",
                &f.name,
                ix,
                y,
                iw / 2.0,
                c.ink,
                1.0,
            )?;
            // The providers on the right: a dot in each one's colour and its name, or that there is no series yet
            let mut rx = ix + iw;
            match &ch.legend {
                Some(list) => {
                    for l in list.iter().rev() {
                        let (nl, nw, _) = layout(g, l.name, &f.small, iw / 2.0)?;
                        rx -= nw;
                        unsafe {
                            g.rt.DrawTextLayout(
                                pt(rx, y + 2.0),
                                &nl,
                                &g.brush(c.sub, 1.0)?,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                            g.rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: pt(rx - 8.0, y + 10.0),
                                    radiusX: 4.0,
                                    radiusY: 4.0,
                                },
                                &g.brush(l.color, 1.0)?,
                            );
                        }
                        rx -= 22.0;
                    }
                }
                None => {
                    let (nl, nw, _) = layout(g, "No weekly data yet", &f.small, iw / 2.0)?;
                    unsafe {
                        g.rt.DrawTextLayout(
                            pt(ix + iw - nw, y + 2.0),
                            &nl,
                            &g.brush(c.sub, 1.0)?,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        )
                    };
                }
            }
        }
        y += 30.0;
        if draw {
            self.plot(ch, ix, y, iw)?;
        }
        y += CHART_H + 20.0;
        // What the lines are
        if draw {
            let samples: [(&str, &[f32], f32, f32); 4] = [
                ("Used", &[], 2.5, 1.0),
                ("Forecast", &[2.0, 2.5], 1.5, 0.9),
                ("Even pace", &[], 1.0, 0.45),
                ("Reset", &[3.0, 3.0], 1.0, 0.8),
            ];
            let mut lx = ix;
            for (name, dash, width, alpha) in samples {
                let style = self.stroke(dash, width, dash.is_empty() && width > 2.0)?;
                unsafe {
                    g.rt.DrawLine(
                        pt(lx, y + 8.0),
                        pt(lx + 18.0, y + 8.0),
                        &g.brush(c.sub, alpha)?,
                        width,
                        &style,
                    );
                }
                let (nl, nw, _) = layout(g, name, &f.small, iw)?;
                unsafe {
                    g.rt.DrawTextLayout(
                        pt(lx + 24.0, y),
                        &nl,
                        &g.brush(c.sub, 1.0)?,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    )
                };
                lx += 24.0 + nw + 16.0;
            }
        }
        y += 18.0;
        Ok(y - top + CARD_PAD - 4.0)
    }

    /** The plot of the chart at (ox, oy), `w` wide and CHART_H high, with the weekday labels under it */
    fn plot(&self, ch: &Chart, ox: f32, oy: f32, w: f32) -> Result<()> {
        let c = colors();
        let g = &self.gfx;
        let f = &self.fmt;
        let at = |p: [f64; 2]| pt(ox + p[0] as f32, oy + p[1] as f32);
        unsafe {
            let plot = g.rounded(rect(ox, oy, ox + w, oy + CHART_H), 8.0)?;
            g.rt.FillGeometry(&plot, &g.brush(c.track, 0.5)?, None);
            let line = g.brush(GRID, 0.22)?;
            for x in &ch.days {
                g.rt.DrawLine(at([*x, 0.0]), at([*x, CHART_H as f64]), &line, 0.5, None);
            }
            for y in &ch.grid {
                g.rt.DrawLine(at([0.0, *y]), at([w as f64, *y]), &line, 0.5, None);
            }
            let reset = self.stroke(&[3.0, 3.0], 1.0, false)?;
            for r in &ch.resets {
                g.rt.DrawLine(
                    at([r.x, 0.0]),
                    at([r.x, CHART_H as f64]),
                    &g.brush(r.color, 0.8)?,
                    1.0,
                    &reset,
                );
            }
            for s in &ch.guides {
                g.rt.DrawLine(at(s.from), at(s.to), &g.brush(s.color, 0.45)?, 1.0, None);
            }
            let round = self.stroke(&[], 2.5, true)?;
            for l in &ch.lines {
                let brush = g.brush(l.color, 1.0)?;
                for pts in &l.lines {
                    if pts.len() == 1 {
                        g.rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: at(pts[0]),
                                radiusX: 2.5,
                                radiusY: 2.5,
                            },
                            &brush,
                        );
                    } else {
                        g.rt.DrawGeometry(&self.polyline(pts, ox, oy)?, &brush, 2.5, &round);
                    }
                }
            }
            let dotted = self.stroke(&[2.0, 2.5], 1.5, false)?;
            for fc in &ch.forecasts {
                let brush = g.brush(fc.color, 0.9)?;
                g.rt.DrawLine(at(fc.from), at(fc.to), &brush, 1.5, &dotted);
                if fc.runs_out {
                    g.rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: at(fc.to),
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        &g.brush(fc.color, 1.0)?,
                        1.5,
                        None,
                    );
                }
            }
        }
        // The scale on the left, and the weekday labels under the plot (today's bold)
        for s in &ch.scale {
            text(
                g,
                true,
                s.text,
                &f.tiny,
                ox + 4.0,
                oy + s.y as f32 - 9.0,
                40.0,
                c.sub,
                1.0,
            )?;
        }
        for l in &ch.labels {
            let fmt = if l.today { &f.label_today } else { &f.label };
            let (tl, tw, _) = layout(g, l.text, fmt, 60.0)?;
            unsafe {
                g.rt.DrawTextLayout(
                    pt(ox + l.x as f32 - tw / 2.0, oy + CHART_H + 3.0),
                    &tl,
                    &g.brush(if l.today { c.ink } else { c.sub }, 1.0)?,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                )
            };
        }
        Ok(())
    }

    /** The history: by day, each row its time, the provider's icon, the limit and what happened. Its height */
    fn history(&self, days: &[HistoryDay], x: f32, top: f32, w: f32, draw: bool) -> Result<f32> {
        let c = colors();
        let g = &self.gfx;
        let f = &self.fmt;
        let (ix, iw) = (x + CARD_PAD, w - 2.0 * CARD_PAD);
        let mut y = top + CARD_PAD;
        if draw {
            text(g, true, "History", &f.name, ix, y, iw, c.ink, 1.0)?;
        }
        y += 28.0;
        if days.is_empty() {
            y += text(
                g,
                draw,
                "Nothing in the last 8 days",
                &f.body,
                ix,
                y,
                iw,
                c.sub,
                1.0,
            )?;
        }
        for (n, d) in days.iter().enumerate() {
            if n > 0 {
                y += 8.0;
            }
            y += text(
                g,
                draw,
                &d.day.to_uppercase(),
                &f.caption,
                ix,
                y,
                iw,
                c.sub,
                1.0,
            )? + 4.0;
            for r in &d.rows {
                let cy = y + 9.0;
                if draw {
                    text(g, true, &r.time, &f.small, ix, y + 1.0, 44.0, c.sub, 1.0)?;
                    let icon_x = ix + 46.0;
                    match r
                        .provider
                        .and_then(|p| self.icons.iter().find(|(q, _)| *q == p))
                    {
                        Some((_, icon)) => unsafe {
                            let (bw, bh) =
                                (icon.w * HISTORY_ICON / ICON, icon.h * HISTORY_ICON / ICON);
                            let lx = icon_x + (HISTORY_ICON - bw) / 2.0;
                            g.rt.DrawBitmap(
                                &icon.bitmap,
                                Some(&rect(lx, cy - bh / 2.0, lx + bw, cy + bh / 2.0)),
                                1.0,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        },
                        None => unsafe {
                            let hex = r.provider.map(model::brand_color).unwrap_or(c.sub);
                            g.rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: pt(icon_x + HISTORY_ICON / 2.0, cy),
                                    radiusX: 4.0,
                                    radiusY: 4.0,
                                },
                                &g.brush(hex, 1.0)?,
                            );
                        },
                    }
                    let mut tx = icon_x + HISTORY_ICON + 8.0;
                    if let Some(limit) = &r.limit {
                        let (ll, lw, _) = layout(g, limit, &f.caption, iw / 3.0)?;
                        unsafe {
                            g.rt.DrawTextLayout(
                                pt(tx, y + 2.0),
                                &ll,
                                &g.brush(c.sub, 1.0)?,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            )
                        };
                        tx += lw + 6.0;
                    }
                    text(
                        g,
                        true,
                        &r.what,
                        &f.body,
                        tx,
                        y,
                        (ix + iw - tx).max(1.0),
                        c.ink,
                        1.0,
                    )?;
                }
                y += 22.0;
            }
        }
        Ok(y - top + CARD_PAD - 6.0)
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
            // The week's series and events were read: drawn
            crate::weekly::WM_APP_WEEK => {
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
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
                crate::weekly::close();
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
    crate::weekly::shown(on);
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
