// The Overview in Headroom's window: each provider with every limit and its facts, then this week's usage and the history, as the
// widget's details screen shows them (detailModel, chartModel, historyModel). Laid out once per change into a short list of shapes and texts, which drawing (and scrolling) only replays; laid
// out again when the values change, every 30 seconds while it is shown (the ages and times move on), and when the look changes.
// The sizes and colors are the Windows client's (clients/windows/src/details.rs).

import AppKit
import HeadroomKit

/** The window's colors, light and dark */
struct WindowColors {
    var bg: NSColor
    var side: NSColor
    var selected: NSColor
    var card: NSColor
    var tile: NSColor
    var ink: NSColor
    var sub: NSColor
    var track: NSColor
    var warn: NSColor

    static let dark = WindowColors(bg: color("#18181b"), side: color("#111113"), selected: color("#2c2c32"), card: color("#212125"),
                                   tile: color("#2a2a2f"), ink: color("#f2f2f5"), sub: color("#9d9da6"), track: color("#36363c"),
                                   warn: color("#ffb35c"))
    static let light = WindowColors(bg: color("#f4f4f6"), side: color("#e9e9ed"), selected: color("#d9d9e1"), card: color("#ffffff"),
                                    tile: color("#f1f1f5"), ink: color("#1d1d1f"), sub: color("#6b6b72"), track: color("#e1e1e6"),
                                    warn: color("#a45f00"))

    /** As the view's look is (the window's, which the theme sets) */
    static func of(_ appearance: NSAppearance) -> WindowColors {
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
    }

    /** A color that follows the look it is drawn in */
    static func dynamic(_ pick: @escaping (WindowColors) -> NSColor) -> NSColor {
        NSColor(name: nil) { pick(of($0)) }
    }
}

private let RECENT = "#6B7280"
private let PAD: CGFloat = 28
private let CARD_PAD: CGFloat = 16
private let GAP: CGFloat = 12
private let TILE_GAP: CGFloat = 6
private let ICON: CGFloat = 18
/** The weekly chart's plot height (its width is the card's), and the history's icons */
private let PLOT_H: CGFloat = 160
private let EVENT_ICON: CGFloat = 16
/** The chart's lines and the history's rules (the widget's line color) */
private let LINE = color("#8e8e93", 0.22)

/** The fonts, made once */
private enum Fonts {
    static let title = NSFont.systemFont(ofSize: 22, weight: .semibold)
    static let name = NSFont.systemFont(ofSize: 15, weight: .bold)
    static let body = NSFont.systemFont(ofSize: 13)
    static let strong = NSFont.systemFont(ofSize: 13, weight: .semibold)
    static let left = NSFont.monospacedDigitSystemFont(ofSize: 14, weight: .semibold)
    static let small = NSFont.systemFont(ofSize: 12)
    static let caption = NSFont.systemFont(ofSize: 11.5)
    static let value = NSFont.monospacedDigitSystemFont(ofSize: 13.5, weight: .semibold)
    static let day = NSFont.systemFont(ofSize: 11)
    static let today = NSFont.systemFont(ofSize: 11, weight: .semibold)
    static let scale = NSFont.systemFont(ofSize: 9)
    static let legend = NSFont.systemFont(ofSize: 12)
    static let dayHead = NSFont.systemFont(ofSize: 12, weight: .semibold)
    static let time = NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .regular)
    static let limit = NSFont.systemFont(ofSize: 11)
    static let event = NSFont.systemFont(ofSize: 14)
}

/** What is drawn: laid out once, replayed by each draw */
private enum Op {
    case fill(CGRect, CGFloat, NSColor)
    case oval(CGRect, NSColor)
    case text(NSAttributedString, CGRect)
    case image(NSImage, CGRect)
    case bar(CGRect, Pieces?, String, NSColor)
    /** A line or a ring, its width and dashes set on it */
    case stroke(NSBezierPath, NSColor)

    var rect: CGRect {
        switch self {
        case .fill(let r, _, _), .oval(let r, _), .text(_, let r), .image(_, let r), .bar(let r, _, _, _): return r
        case .stroke(let p, _): return p.bounds.insetBy(dx: -p.lineWidth - 1, dy: -p.lineWidth - 1)
        }
    }
}

/** A line through the points (round joins and caps for a usage line; dashes from `dash`) */
private func path(_ points: [CGPoint], _ width: CGFloat, dash: [CGFloat] = [], round: Bool = false) -> NSBezierPath {
    let p = NSBezierPath()
    p.lineWidth = width
    if round {
        p.lineJoinStyle = .round
        p.lineCapStyle = .round
    }
    if !dash.isEmpty { p.setLineDash(dash, count: dash.count, phase: 0) }
    for (i, pt) in points.enumerated() {
        if i == 0 { p.move(to: pt) } else { p.line(to: pt) }
    }
    return p
}

/** A text placed by its baseline, from `x` or centered on it */
private func label(_ s: String, _ font: NSFont, _ color: NSColor, x: CGFloat, baseline: CGFloat, centered: Bool = false) -> Op {
    let (a, size) = measure(s, font, color, 400)
    return .text(a, CGRect(x: centered ? x - size.width / 2 : x, y: baseline - ceil(font.ascender), width: size.width, height: size.height))
}

/** A text of at most `width`, wrapped, and its size */
private func measure(_ s: String, _ font: NSFont, _ color: NSColor, _ width: CGFloat) -> (NSAttributedString, CGSize) {
    let a = NSAttributedString(string: s, attributes: [.font: font, .foregroundColor: color])
    let r = a.boundingRect(with: NSSize(width: max(1, width), height: 10_000), options: [.usesLineFragmentOrigin, .usesFontLeading])
    return (a, CGSize(width: ceil(r.width), height: ceil(r.height)))
}

final class OverviewView: NSView {
    private let app: AppState
    /** The icon drawn for a provider (nil: a dot in its color) */
    var icon: (String) -> NSImage? = { _ in nil }
    private var ops: [Op] = []
    private var height: CGFloat = 0

    init(app: AppState) {
        self.app = app
        super.init(frame: NSRect(x: 0, y: 0, width: 600, height: 400))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("not used")
    }

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { true }

    override var acceptsFirstResponder: Bool { true }

    /** Scrolled with the arrows, Page Up and Down, Home and End (and the space bar, as a page) */
    override func keyDown(with event: NSEvent) {
        guard let clip = enclosingScrollView?.contentView else { return super.keyDown(with: event) }
        let y = clip.bounds.minY
        let page = clip.bounds.height * 0.9
        let to: CGFloat
        switch event.specialKey {
        case .upArrow?: to = y - 40
        case .downArrow?: to = y + 40
        case .pageUp?: to = y - page
        case .pageDown?: to = y + page
        case .home?: to = 0
        case .end?: to = frame.height
        default:
            if event.charactersIgnoringModifiers == " " {
                to = event.modifierFlags.contains(.shift) ? y - page : y + page
            } else {
                // Esc and the rest as the key bindings say (Esc is cancelOperation, which closes the window)
                return interpretKeyEvents([event])
            }
        }
        let most = max(0, frame.height - clip.bounds.height)
        clip.scroll(to: NSPoint(x: 0, y: min(most, max(0, to)).rounded()))
        enclosingScrollView?.reflectScrolledClipView(clip)
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        reload()
    }

    /** Takes the values again and lays them out (only while it is in a window) */
    func reload() {
        guard window != nil, let clip = enclosingScrollView?.contentView else { return }
        let w = clip.bounds.width
        let c = WindowColors.of(effectiveAppearance)
        let now = Double(nowMs())
        let (mode, sharedView, (footer, warn), sample) = app.with { s in
            (s.mode, s.view, s.footer(now: nowMs()), s.settings.prefs.demoScenario)
        }
        let view: View?
        switch mode {
        case .demo: view = sanitizeView(demoBody(now, sample))
        case .live: view = sharedView
        case .setup: view = nil
        }
        let details = view.map { detailModel($0, now, TimeZone.current) } ?? []
        var out: [Op] = []
        var y: CGFloat = 22
        // The heading, and where the values come from on its right
        let (fl, fs) = measure(footer, Fonts.caption, warn ? c.warn : c.sub, w - 2 * PAD)
        out.append(.text(fl, CGRect(x: w - PAD - fs.width, y: y + 9, width: fs.width, height: fs.height)))
        let (tl, ts) = measure("Overview", Fonts.title, c.ink, max(1, w - 2 * PAD - fs.width - 12))
        out.append(.text(tl, CGRect(origin: CGPoint(x: PAD, y: y), size: ts)))
        y += 46
        if details.isEmpty {
            let note = mode == .setup ? "Set your server and read token under Connection." : "Nothing to show yet."
            let (nl, ns) = measure(note, Fonts.body, c.sub, w - 2 * PAD)
            out.append(.text(nl, CGRect(origin: CGPoint(x: PAD, y: y), size: ns)))
            y += ns.height
        }
        for d in details {
            let cw = w - 2 * PAD
            var inner: [Op] = []
            let h = section(d, PAD, y, cw, c, &inner)
            out.append(.fill(CGRect(x: PAD, y: y, width: cw, height: h), 12, c.card))
            out += inner
            y += h + GAP
        }
        // This week's usage, then the history (the sample has no events)
        if let view {
            let read: ([(String, [TrendPoint])], Events?) = mode == .demo ? (demoSeries(view, now, sample), nil) : Weekly.shown(app, view)
            let (series, events) = read
            let cw = w - 2 * PAD
            let tz = TimeZone.current
            if let chart = chartModel(view, series, now, tz, width: Double(cw - 2 * CARD_PAD), height: Double(PLOT_H)) {
                var inner: [Op] = []
                let h = weekCard(chart, PAD, y, cw, c, &inner)
                out.append(.fill(CGRect(x: PAD, y: y, width: cw, height: h), 12, c.card))
                out += inner
                y += h + GAP
            }
            if let events {
                var inner: [Op] = []
                let h = historyCard(historyModel(events.events, provider: nil, now, tz), PAD, y, cw, c, &inner)
                out.append(.fill(CGRect(x: PAD, y: y, width: cw, height: h), 12, c.card))
                out += inner
                y += h + GAP
            }
        }
        ops = out
        height = y + 16
        let fullHeight = max(height, clip.bounds.height)
        if frame.width != w || frame.height != fullHeight {
            setFrameSize(NSSize(width: w, height: fullHeight))
            // A scroller that takes room (not an overlay one) came or went with the height: laid out again for the new width
            enclosingScrollView?.tile()
            if clip.bounds.width != w && !again {
                again = true
                defer { again = false }
                reload()
                return
            }
        }
        needsDisplay = true
    }

    /** Laying out a second time, for the width a scroller left */
    private var again = false

    /** A provider's card: its header, then why it shows nothing or what went wrong, then each limit. Its height */
    private func section(_ d: DetailProvider, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let (ix, iw) = (x + CARD_PAD, w - 2 * CARD_PAD)
        var y = top + CARD_PAD
        // Header: the icon, the name in the provider's color, the plan; on the right which PC fetched, how long ago, and the dot
        let cy = y + 10
        if let image = icon(d.provider) {
            let size = iconBox(image.size.height > 0 ? image.size.width / image.size.height : 1, ICON)
            out.append(.image(image, CGRect(x: ix + (ICON - size.width) / 2, y: cy - size.height / 2, width: size.width, height: size.height)))
        } else {
            out.append(.oval(CGRect(x: ix + ICON / 2 - 6, y: cy - 6, width: 12, height: 12), color(d.color)))
        }
        let (nl, ns) = measure(d.name, Fonts.name, color(d.color), iw)
        out.append(.text(nl, CGRect(origin: CGPoint(x: ix + ICON + 8, y: y), size: ns)))
        if let plan = d.plan {
            let (pl, ps) = measure(plan, Fonts.small, c.sub, iw / 2)
            out.append(.text(pl, CGRect(origin: CGPoint(x: ix + ICON + 14 + ns.width, y: y + 3), size: ps)))
        }
        let from = [d.collector ?? "", d.age].filter { !$0.isEmpty }.joined(separator: " · ")
        let dotX = ix + iw - 4
        out.append(.oval(CGRect(x: dotX - 4, y: cy - 4, width: 8, height: 8), color(d.fresh.color)))
        if !from.isEmpty {
            let (fl, fs) = measure(from, Fonts.caption, c.sub, iw / 2)
            out.append(.text(fl, CGRect(origin: CGPoint(x: dotX - 12 - fs.width, y: y + 3), size: fs)))
        }
        y += 30
        if let m = d.message {
            let (ml, ms) = measure(m.text, Fonts.strong, c.ink, iw)
            out.append(.text(ml, CGRect(origin: CGPoint(x: ix, y: y), size: ms)))
            y += ms.height
            if !m.hint.isEmpty {
                let (hl, hs) = measure(m.hint, Fonts.small, c.sub, iw)
                out.append(.text(hl, CGRect(origin: CGPoint(x: ix, y: y + 2), size: hs)))
                y += 2 + hs.height
            }
            y += 10
        }
        if d.missingFiveHour {
            let (ll, ls) = measure("5h limit", Fonts.body, c.ink, iw)
            out.append(.text(ll, CGRect(origin: CGPoint(x: ix, y: y), size: ls)))
            let (dl, ds) = measure("—", Fonts.left, c.sub, iw)
            out.append(.text(dl, CGRect(origin: CGPoint(x: ix + iw - ds.width, y: y - 1), size: ds)))
            out.append(.bar(CGRect(x: ix, y: y + 22, width: iw, height: 6), nil, d.color, c.track))
            let (al, avs) = measure("Not available", Fonts.small, c.sub, iw)
            out.append(.text(al, CGRect(origin: CGPoint(x: ix, y: y + 32), size: avs)))
            y += 56
        }
        for (n, l) in d.limits.enumerated() {
            if n > 0 || d.missingFiveHour { y += 8 }
            y += limit(l, d.color, ix, y, iw, c, &out)
        }
        return y - top + CARD_PAD - 4
    }

    /** One limit: its name and what is left, the bar, then its facts as tiles (Reset, Forecast, Confidence; Pace, Recent) */
    private func limit(_ l: DetailLimit, _ hex: String, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let a: CGFloat = l.old ? 0.6 : 1
        var y = top
        let (lt, ls) = measure(l.left, Fonts.left, c.ink.withAlphaComponent(a), w)
        out.append(.text(lt, CGRect(origin: CGPoint(x: x + w - ls.width, y: y - 1), size: ls)))
        let (nt, ns) = measure(l.label, Fonts.body, c.ink.withAlphaComponent(a), max(1, w - ls.width - 12))
        out.append(.text(nt, CGRect(origin: CGPoint(x: x, y: y), size: ns)))
        out.append(.bar(CGRect(x: x, y: y + 22, width: w, height: 6), l.pieces, hex, c.track))
        y += 36
        // Three columns: the first three tiles on a row, then Pace two columns wide and Recent
        let col = (w - 2 * TILE_GAP) / 3
        var rows: [[(Tile, CGFloat)]] = [[]]
        var used = 0
        for t in l.tiles {
            let span = t.wide ? 2 : 1
            if used + span > 3 {
                rows.append([])
                used = 0
            }
            rows[rows.count - 1].append((t, col * CGFloat(span) + TILE_GAP * CGFloat(span - 1)))
            used += span
        }
        for row in rows {
            var drawn: [(CGFloat, [Op])] = []
            var h: CGFloat = 0
            var tx = x
            for (t, tw) in row {
                var inner: [Op] = []
                h = max(h, tile(t, tx, y, tw, a, c, &inner))
                drawn.append((tw, inner))
                tx += tw + TILE_GAP
            }
            tx = x
            for (tw, inner) in drawn {
                out.append(.fill(CGRect(x: tx, y: y, width: tw, height: h), 8, c.tile))
                out += inner
                tx += tw + TILE_GAP
            }
            y += h + TILE_GAP
        }
        return y - top - TILE_GAP
    }

    /** A tile: its caption, value and gray line. Its height */
    private func tile(_ t: Tile, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ a: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let inner = max(1, w - 20)
        var y = top + 8
        let (cl, cs) = measure(t.caption, Fonts.caption, c.sub.withAlphaComponent(a), inner)
        out.append(.text(cl, CGRect(origin: CGPoint(x: x + 10, y: y), size: cs)))
        y += cs.height + 1
        let (vl, vs) = measure(t.main, Fonts.value, (t.warn ? c.warn : c.ink).withAlphaComponent(a), inner)
        out.append(.text(vl, CGRect(origin: CGPoint(x: x + 10, y: y), size: vs)))
        y += vs.height
        if !t.sub.isEmpty {
            let (sl, ss) = measure(t.sub, Fonts.caption, c.sub.withAlphaComponent(a), inner)
            out.append(.text(sl, CGRect(origin: CGPoint(x: x + 10, y: y), size: ss)))
            y += ss.height
        }
        return y - top + 8
    }

    /** The weekly chart's card: the heading with the providers on its right ("No weekly data yet" without a series), the chart, and
     * what its lines are. Its height */
    private func weekCard(_ chart: Chart, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let (ix, iw) = (x + CARD_PAD, w - 2 * CARD_PAD)
        var y = top + CARD_PAD
        let (hl, hs) = measure("Weekly usage", Fonts.name, c.ink, iw)
        out.append(.text(hl, CGRect(origin: CGPoint(x: ix, y: y), size: hs)))
        let mid = y + hs.height / 2
        var rx = ix + iw
        let items: [(String, NSColor?)] = chart.legend.map { list in list.map { ($0.name, color($0.color)) } } ?? [("No weekly data yet", nil)]
        for (name, dot) in items.reversed() {
            let (nl, ns) = measure(name, Fonts.small, c.sub, iw / 2)
            rx -= ns.width
            out.append(.text(nl, CGRect(x: rx, y: mid - ns.height / 2, width: ns.width, height: ns.height)))
            if let dot {
                rx -= 12
                out.append(.oval(CGRect(x: rx, y: mid - 3.5, width: 7, height: 7), dot))
            }
            rx -= 12
        }
        y += hs.height + 8
        // The plot, then its lines in the widget's order: days, the 0/50/100% lines, resets, even pace, usage, forecasts
        let py = y
        let at = { (p: XY) in CGPoint(x: ix + CGFloat(p.x), y: py + CGFloat(p.y)) }
        out.append(.fill(CGRect(x: ix, y: py, width: iw, height: PLOT_H), 8, c.track.withAlphaComponent(0.5)))
        for dx in chart.days {
            out.append(.stroke(path([CGPoint(x: ix + CGFloat(dx), y: py), CGPoint(x: ix + CGFloat(dx), y: py + PLOT_H)], 0.5), LINE))
        }
        for gy in chart.grid {
            out.append(.stroke(path([CGPoint(x: ix, y: py + CGFloat(gy)), CGPoint(x: ix + iw, y: py + CGFloat(gy))], 0.5), LINE))
        }
        for r in chart.resets {
            let rxp = ix + CGFloat(r.x)
            out.append(.stroke(path([CGPoint(x: rxp, y: py), CGPoint(x: rxp, y: py + PLOT_H)], 1, dash: [3, 3]), color(r.color, 0.8)))
        }
        for g in chart.guides {
            out.append(.stroke(path([at(g.from), at(g.to)], 1), color(g.color, 0.45)))
        }
        for l in chart.lines {
            for pts in l.lines {
                if pts.count == 1 {
                    let p = at(pts[0])
                    out.append(.oval(CGRect(x: p.x - 2.5, y: p.y - 2.5, width: 5, height: 5), color(l.color)))
                } else {
                    out.append(.stroke(path(pts.map(at), 2.5, round: true), color(l.color)))
                }
            }
        }
        for f in chart.forecasts {
            out.append(.stroke(path([at(f.from), at(f.to)], 1.5, dash: [2, 2.5]), color(f.color, 0.9)))
            if f.runsOut {
                let p = at(f.to)
                let ring = NSBezierPath(ovalIn: CGRect(x: p.x - 3, y: p.y - 3, width: 6, height: 6))
                ring.lineWidth = 1.5
                out.append(.stroke(ring, color(f.color)))
            }
        }
        for s in chart.scale {
            out.append(label(s.text, Fonts.scale, c.sub, x: ix + 4, baseline: py + CGFloat(s.y)))
        }
        for l in chart.labels {
            out.append(label(l.text, l.today ? Fonts.today : Fonts.day, l.today ? c.ink : c.sub, x: ix + CGFloat(l.x), baseline: py + PLOT_H + 13,
                             centered: true))
        }
        y += PLOT_H + 16 + 6
        // What the lines are, centered under the chart
        let samples: [(String, CGFloat, [CGFloat], CGFloat)] = [
            ("Used", 2.5, [], 1), ("Forecast", 1.5, [2, 2.5], 1), ("Even pace", 1, [], 0.6), ("Reset", 1, [3, 3], 1),
        ]
        let texts = samples.map { measure($0.0, Fonts.legend, c.sub, iw) }
        let rowH = texts.map { $0.1.height }.max() ?? 14
        let total = texts.map { 18 + 4 + $0.1.width }.reduce(0, +) + 12 * CGFloat(samples.count - 1)
        var lx = ix + max(0, (iw - total) / 2)
        for (sample, text) in zip(samples, texts) {
            let ly = y + rowH / 2
            out.append(.stroke(path([CGPoint(x: lx, y: ly), CGPoint(x: lx + 18, y: ly)], sample.1, dash: sample.2), c.sub.withAlphaComponent(sample.3)))
            lx += 18 + 4
            out.append(.text(text.0, CGRect(x: lx, y: y + (rowH - text.1.height) / 2, width: text.1.width, height: text.1.height)))
            lx += text.1.width + 12
        }
        y += rowH
        return y - top + CARD_PAD
    }

    /** The history's card: newest first, by day; each row the time, the provider's icon, the limit and what happened. Its height */
    private func historyCard(_ days: [HistoryDay], _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let (ix, iw) = (x + CARD_PAD, w - 2 * CARD_PAD)
        var y = top + CARD_PAD
        let (hl, hs) = measure("History", Fonts.name, c.ink, iw)
        out.append(.text(hl, CGRect(origin: CGPoint(x: ix, y: y), size: hs)))
        y += hs.height + 10
        if days.isEmpty {
            let (ml, ms) = measure("Nothing in the last 8 days", Fonts.body, c.sub, iw)
            out.append(.text(ml, CGRect(origin: CGPoint(x: ix, y: y), size: ms)))
            y += ms.height
        }
        for (n, d) in days.enumerated() {
            if n > 0 { y += 12 }
            // A day of times that couldn't be read has an empty heading (its room is kept)
            let (dl, ds) = measure(d.day.isEmpty ? " " : d.day.uppercased(), Fonts.dayHead, c.sub, iw)
            out.append(.text(dl, CGRect(origin: CGPoint(x: ix, y: y), size: ds)))
            y += ds.height + 4
            for (i, r) in d.rows.enumerated() {
                if i > 0 { out.append(.fill(CGRect(x: ix, y: y, width: iw, height: 1), 0, LINE)) }
                let rowTop = y + 6
                let (tl, ts) = measure(r.time, Fonts.time, c.sub, iw)
                let iconX = ix + max(70, ts.width) + 8
                var rx = iconX + EVENT_ICON + 8
                var limit: (NSAttributedString, CGSize)?
                if let l = r.limit {
                    let m = measure(l, Fonts.limit, c.sub, iw / 3)
                    limit = m
                    rx += m.1.width + 8
                }
                let (wl, ws) = measure(r.what, Fonts.event, c.ink, max(1, ix + iw - rx))
                let rowH = max(EVENT_ICON, ts.height, limit?.1.height ?? 0, ws.height)
                let mid = rowTop + rowH / 2
                out.append(.text(tl, CGRect(x: ix, y: mid - ts.height / 2, width: ts.width, height: ts.height)))
                if let p = r.provider {
                    if let image = icon(p) {
                        let size = iconBox(image.size.height > 0 ? image.size.width / image.size.height : 1, EVENT_ICON)
                        out.append(.image(image, CGRect(x: iconX + (EVENT_ICON - size.width) / 2, y: mid - size.height / 2, width: size.width,
                                                        height: size.height)))
                    } else {
                        out.append(.oval(CGRect(x: iconX + EVENT_ICON / 2 - 5, y: mid - 5, width: 10, height: 10), color(brandColor(p))))
                    }
                }
                if let m = limit {
                    out.append(.text(m.0, CGRect(x: iconX + EVENT_ICON + 8, y: mid - m.1.height / 2, width: m.1.width, height: m.1.height)))
                }
                out.append(.text(wl, CGRect(x: rx, y: mid - ws.height / 2, width: ws.width, height: ws.height)))
                y = rowTop + rowH + 6
            }
        }
        return y - top + CARD_PAD - 4
    }

    override func draw(_ dirtyRect: NSRect) {
        WindowColors.of(effectiveAppearance).bg.setFill()
        dirtyRect.fill()
        for op in ops where op.rect.intersects(dirtyRect) {
            switch op {
            case let .fill(r, radius, c):
                c.setFill()
                NSBezierPath(roundedRect: r, xRadius: radius, yRadius: radius).fill()
            case let .oval(r, c):
                c.setFill()
                NSBezierPath(ovalIn: r).fill()
            case let .text(s, r):
                s.draw(with: r, options: [.usesLineFragmentOrigin, .usesFontLeading])
            case let .image(i, r):
                i.draw(in: r, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
            case let .bar(r, p, hex, track):
                bar(r, p, hex, track)
            case let .stroke(p, c):
                c.setStroke()
                p.stroke()
            }
        }
    }

    /** A limit's bar: the track, then what is likely left after the reset, what is likely used before it, and the recent use */
    private func bar(_ r: CGRect, _ p: Pieces?, _ hex: String, _ track: NSColor) {
        let shape = NSBezierPath(roundedRect: r, xRadius: r.height / 2, yRadius: r.height / 2)
        track.setFill()
        shape.fill()
        guard let p else { return }
        NSGraphicsContext.saveGraphicsState()
        shape.addClip()
        let fade: CGFloat = p.faded ? 0.45 : 1
        var bx = r.minX
        for (frac, c, a) in [(p.solid, hex, fade), (p.projected, hex, 0.35 * fade), (p.recent, RECENT, fade)] {
            let bw = CGFloat(frac) * r.width
            if frac > 0.0005 {
                color(c, a).setFill()
                NSBezierPath(rect: CGRect(x: bx, y: r.minY, width: bw, height: r.height)).fill()
            }
            bx += bw
        }
        NSGraphicsContext.restoreGraphicsState()
    }
}
