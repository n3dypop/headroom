// The iPhone widget's home screen sizes, as the macOS widget draws them: which providers and limits each size shows, how many rows
// fit its height, the text sizes its columns share, the pieces of each bar, the header's words and the large size's chart. These
// are the widget's own rules (packages/scriptable/Headroom.js: layoutGroups, shortestShared, fitRows, visibleRows, rowPlan,
// fittedSizes, addHeader, barPieces, segmentShape, drawCombinedTrend), without a parameter, as a widget with none shows. The
// drawing itself is HeadroomWidgetUI's.

import Foundation

/** The home screen sizes the widget has */
public enum HomeSize: String, CaseIterable {
    case small, medium, large
}

/** Font, bar and spacing sizes (points): the widget's SCALES */
public struct HomeScale: Equatable {
    public var icon: Double
    public var name: Double
    public var headerSmall: Double
    public var label: Double
    public var pct: Double
    public var small: Double
    public var bar: Double
    public var gapBar: Double
    public var gapSub: Double
    public var gapRow: Double
    public var gapHeader: Double
    public var header: Double
    /** Whether a row has a time line under its bar (medium and large) */
    public var sub: Bool

    /** The limit name row (the remaining value's height) */
    public var lineHeight: Double { (pct * 1.2).rounded(.up) }
    /** The time line */
    public var subHeight: Double { (small * 1.2).rounded(.up) }
    /** One limit: name row, bar and time line */
    public var rowHeight: Double { lineHeight + gapBar + bar + (sub ? gapSub + subHeight : 0) }

    static func of(_ size: HomeSize) -> HomeScale {
        switch size {
        case .small:
            return HomeScale(icon: 13, name: 12, headerSmall: 9, label: 10, pct: 10, small: 9, bar: 5, gapBar: 2, gapSub: 2, gapRow: 3,
                             gapHeader: 3, header: 15, sub: false)
        case .medium, .large:
            return HomeScale(icon: 15, name: 13, headerSmall: 10, label: 12, pct: 13, small: 10, bar: 8, gapBar: 3, gapSub: 2, gapRow: 7,
                             gapHeader: 6, header: 16, sub: true)
        }
    }

    /** Small with three providers stacked: a smaller header and less space under it */
    static let smallThree = HomeScale(icon: 11, name: 11, headerSmall: 9, label: 10, pct: 10, small: 9, bar: 5, gapBar: 2, gapSub: 2, gapRow: 3,
                                      gapHeader: 1, header: 13, sub: false)
}

/** What each size shows (the widget's SIZE_CONTENT, as far as it draws anything) */
private struct Content {
    /** The time line (reset or run-out time) */
    var reset: Bool
    /** The marks after it ("est.") */
    var marks: Bool
    /** The run-out time in place of the reset time (without a time line, ⚠ goes before the value) */
    var forecastTime: Bool
    /** Every per-model limit, not only those at 100% */
    var scoped: Bool
    /** The weekly chart */
    var trend: Bool

    static func of(_ size: HomeSize) -> Content {
        switch size {
        case .small: return Content(reset: false, marks: false, forecastTime: false, scoped: false, trend: false)
        case .medium: return Content(reset: true, marks: true, forecastTime: true, scoped: false, trend: false)
        case .large: return Content(reset: true, marks: true, forecastTime: true, scoped: true, trend: true)
        }
    }
}

/** Padding, the same on all four sides */
private func padding(_ size: HomeSize) -> Double {
    switch size {
    case .small: return 13
    case .medium: return 14
    case .large: return 16
    }
}

/** Rows per provider side by side, and for a single provider (or stacked in small) */
private func maxWindows(_ size: HomeSize) -> Int {
    size == .large ? 3 : 2
}

private func maxWindowsSingle(_ size: HomeSize) -> Int {
    switch size {
    case .small: return 3
    case .medium: return 4
    case .large: return 6
    }
}

private let WARN_MARK = "⚠\u{FE0E}"
private let RESET_MARK = "↻"
private let RECENT_COLOR = "#6B7280"
public let TRACK_COLOR = "#8e8e93"
/** The large chart: the space over it, its least height, the gap above it the room was once counted with, the gap over the day
 * labels, the most the content is lifted */
private let TREND_GAP = 8.0
private let TREND_GAP_BEFORE = 20.0
private let TREND_MIN_HEIGHT = 56.0
public let TREND_LABEL_GAP = 3.0
private let LARGE_LIFT = 6.0
private let SMALL_SPREAD_MAX = 16.0

// MARK: - The rows

/** What leads a time line (an SF Symbol in the drawing) */
public enum HomeMark: String {
    case reset, warn, none, start, unknown
}

/** A row's time line: a countdown to `timer` (milliseconds), or a text */
public struct HomeTime: Equatable {
    public var mark: HomeMark
    public var timer: Double?
    public var text: String
}

/** What a limit's bar holds (fractions 0..1 of its width): what is left, the recent consumption after it, the part of what is left
 * likely used before the reset, and whether its values are old (faded) */
public struct BarSegments: Equatable {
    public var remaining: Double
    public var recent: Double
    public var projected: Double
    public var faded: Bool
}

/** One filled piece of a bar (points): its color and opacity, and its ends' radii (a later piece's left end is concave along the
 * piece before it) */
public struct BarPiece: Equatable {
    public var x: Double
    public var w: Double
    public var color: String
    public var alpha: Double
    public var leftCap: Double
    public var rightCap: Double
    public var concaveLeft: Bool
    var recent: Bool
}

/** A step of a piece's outline */
public enum ShapeStep: Equatable, Sendable {
    case move(Double, Double)
    case line(Double, Double)
    /** To the first point, the second the control point */
    case quad(Double, Double, Double, Double)
    case close
}

/** One row as drawn */
public struct HomeRow {
    /** A limit the provider hasn't ("Not available") */
    public var missing: Bool
    public var id: String?
    public var label: String
    /** The label is cut to this width (points) when it doesn't fit beside the value */
    public var labelRoom: Double?
    /** The remaining value ("78%", "⚠ 12%" in small, "—" for a missing limit) */
    public var pct: String
    /** The value in the secondary color (a missing limit, old values) */
    public var dim: Bool
    public var time: HomeTime?
    /** After the time: " · est." (the widget's rule asks for a reset estimated and not passed, which the values never are together) */
    public var partsText: String
    public var missingText: String
    /** nil: the empty track of a missing limit */
    public var bar: BarSegments?
    var fitLabel: String
    var rank: Int
    /** Times a redraw is wanted at: the run-out time drawn, a countdown's end, when the gray part goes */
    var outs: [Double]

    /** The bar's pieces for a bar this wide and high, in the provider's color */
    public func barPieces(width: Double, height: Double, color: String) -> [BarPiece] {
        guard let b = bar else { return [] }
        return HeadroomKit.barPieces(b, width: width, height: height, color: color)
    }
}

/** A provider as drawn */
public struct HomeGroup {
    public var provider: String
    public var name: String
    public var color: String
    /** Why there is nothing to draw (no values, an error) */
    public var message: String?
    public var rows: [HomeRow]
    /** The header dot (nil: none) */
    public var fresh: Fresh?
    /** The text beside the dot (⚠ when the values are the last ones read) */
    public var freshText: String
    /** The words after the name ("Demo"), as many as the header has room for */
    public var extras: [String]
}

public enum HomeArrangement: Equatable {
    /** Side by side, columns of colWidth */
    case columns
    /** One provider, the full width */
    case single
    /** Top to bottom, `between` apart */
    case stacked
}

/** Everything a home screen size draws */
public struct HomeLayout {
    public var size: HomeSize
    /** The time it is drawn for (milliseconds) */
    public var now: Double
    public var width: Double
    public var height: Double
    public var pad: Double
    /** The content's width */
    public var inner: Double
    public var scale: HomeScale
    /** The body is this text only ("No data yet") */
    public var message: String?
    public var arrangement: HomeArrangement
    public var groups: [HomeGroup]
    public var colWidth: Double
    public var gap: Double
    public var between: Double
    /** Space added under the content (it sits higher by half) */
    public var lift: Double
    /** The text sizes of the rows' labels and time lines, the same in every column */
    public var labelSize: Double
    public var smallSize: Double
    /** The width of an icon's slot, as a factor of the icon size */
    public var iconSlot: Double
    /** The large size's chart (nil: none) and its plot's height */
    public var chart: Chart?
    public var chartHeight: Double
    /** The line at the bottom (the values are the last ones read; a demo of three columns) */
    public var note: String?
    /** Times within the drawing's life when it changes on its own (a countdown ends, a run-out time comes, a gray part goes) */
    public var outs: [Double]
}

/** A row's source: a limit, or one the provider hasn't */
private enum Source {
    case window(Shown)
    case missing(label: String?, fitLabel: String?, text: String)

    var shown: Shown? {
        if case .window(let s) = self { return s }
        return nil
    }
}

private struct Pick {
    var provider: String
    var name: String
    var message: String?
    var rows: [Source]
}

/** A row's priority when rows are dropped for room (lower stays longer): the overall limits, the no-5h row, the provider's own
 * per-model ones, then other makers' models it offers (their weekly limit before the rest) */
private func rowRank(_ r: Source) -> Int {
    guard let w = r.shown?.w else { return 1 }
    if w.scope == nil { return 0 }
    if !w.detailOnly { return 2 }
    return w.id.contains("seven_day") ? 3 : 4
}

/** One limit per provider, of one length for all: the shortest overall limit every provider with limits has (5h, else weekly, ...),
 * else the shortest any has (one without it says so). A provider without values keeps its message */
private func shortestShared(_ groups: [Pick]) -> [Pick] {
    func length(_ w: Window) -> Int {
        w.id.contains("five_hour") ? 0 : w.id.contains("seven_day") ? 1 : w.id.contains("monthly") ? 2 : 3
    }
    func overall(_ r: Source) -> Window? {
        guard let w = r.shown?.w, w.scope == nil else { return nil }
        return w
    }
    let each = groups.map { Set($0.rows.compactMap(overall).map(length)) }.filter { !$0.isEmpty }
    if each.isEmpty { return groups }
    let all = Set(each.flatMap { $0 }).sorted()
    let pick = all.first { n in each.allSatisfy { $0.contains(n) } } ?? all[0]
    let label = ["5h limit", "Wk limit", "Mo limit", "Limit"][pick]
    let fitLabel = ["5h limit", "Weekly limit", "Monthly limit", "Limit"][pick]
    return groups.map { g -> Pick in
        if g.rows.isEmpty { return g }
        var out = g
        let row = g.rows.first { r in overall(r).map { length($0) == pick } ?? false }
        out.rows = [row ?? .missing(label: label, fitLabel: fitLabel, text: NOT_AVAILABLE)]
        return out
    }
}

/** The providers and their rows a size shows, before they are fitted to its height */
private func picks(_ view: View, _ size: HomeSize, _ now: Double) -> [Pick] {
    let chosen = groupsOf(view, now, allScoped: Content.of(size).scoped).map { g in
        Pick(provider: g.provider, name: g.name, message: g.message, rows: g.rows.map { r -> Source in
            switch r {
            case .window(let s): return .window(s)
            case .missing(let label, let text): return .missing(label: label, fitLabel: nil, text: text)
            }
        })
    }
    return size == .small && chosen.count >= 2 ? shortestShared(chosen) : chosen
}

/** Rows to show, up to `limit`: kept by priority (rowRank), shown in their order */
private func visibleRows<T>(_ rows: [T], _ ranks: [Int], _ limit: Int) -> [T] {
    if rows.count <= limit { return rows }
    let keep = Set(ranks.enumerated().sorted { ($0.element, $0.offset) < ($1.element, $1.offset) }.prefix(Swift.max(0, limit)).map(\.offset))
    return rows.enumerated().filter { keep.contains($0.offset) }.map(\.element)
}

/** The estimated height of one group: header, rows and their spacing */
private func groupHeight(_ s: HomeScale, _ rows: Int, _ minBody: Double) -> Double {
    s.header + s.gapHeader + Swift.max(minBody, Double(rows) * s.rowHeight + Double(Swift.max(0, rows - 1)) * s.gapRow)
}

/** The rows that fit the height: one row at a time off the group whose next row to drop has the lowest priority (on a tie, the one with
 * more rows, then the later one), until the total fits */
private func fitRows(_ counts: [Int], _ s: HomeScale, _ available: Double, _ between: Double, _ mins: [Double], _ ranks: [[Int]]?) -> [Int] {
    var rows = counts
    let sorted = (ranks ?? rows.map { _ in [] }).map { $0.sorted() }
    func nextDrop(_ i: Int) -> Int {
        let k = rows[i] - 1
        return k >= 0 && k < sorted[i].count ? sorted[i][k] : 0
    }
    func total() -> Double {
        rows.indices.reduce(0.0) { $0 + groupHeight(s, rows[$1], $1 < mins.count ? mins[$1] : 0) } + between * Double(Swift.max(0, rows.count - 1))
    }
    while total() > available {
        var pick = -1
        for i in rows.indices where rows[i] > 1 {
            if pick < 0 || nextDrop(i) > nextDrop(pick) || (nextDrop(i) == nextDrop(pick) && rows[i] >= rows[pick]) { pick = i }
        }
        if pick < 0 { break }
        rows[pick] -= 1
    }
    return rows
}

/** The height the large chart needs besides its plot: the space over it, its heading row, the day labels under it */
private func trendChrome(_ s: HomeScale) -> Double {
    TREND_GAP + Swift.max(s.name, s.small) * 1.25 + 4 + TREND_LABEL_GAP + s.small * 1.25
}

/** A limit's bar at draw time (the widget's barSegmentsAt) */
private func segments(_ s: Shown, _ now: Double) -> BarSegments {
    let clamp = { (x: Double) in Swift.min(1, Swift.max(0, x)) }
    let used = clamp((s.w.usedPercent.isNaN ? 0 : s.w.usedPercent) / 100)
    var recent = 0.0
    if let r = s.w.recentConsumedPercent, s.w.recentQuality != "unknown" { recent = jsMin(used, clamp(r / 100)) }
    let remaining = 1 - used
    let projected = projectionOf(s, now).map { jsMin(remaining, $0.consume / 100) } ?? 0
    return BarSegments(remaining: remaining, recent: recent, projected: projected, faded: s.valueStatus == "old")
}

/** What a row draws (the widget's rowPlan) */
private func plan(_ r: Source, _ c: Content, _ now: Double) -> HomeRow {
    switch r {
    case .missing(let label, let fitLabel, let text):
        return HomeRow(missing: true, id: nil, label: label ?? "5h limit", labelRoom: nil, pct: "—", dim: true, time: nil, partsText: "",
                       missingText: text,
                       bar: nil, fitLabel: fitLabel ?? label ?? "5h limit", rank: rowRank(r), outs: [])
    case .window(let s):
        let w = s.w
        let projection = projectionOf(s, now)
        let runsOut = projection?.runsOut == true && projection?.at != nil
        let value = remainingText(s)
        let reset = c.reset ? timeShort(s, now) : nil
        // Without a time line, its mark goes before the value: ⚠ when it will run out (or its run-out time passed), ↻ when reset
        let lead = c.forecastTime ? "" : runsOut || runOutPassed(s, now) ? WARN_MARK : s.resetPassed && !c.reset ? RESET_MARK : ""
        let time = reset.map { t -> HomeTime in
            let mark: HomeMark = t.symbol == "start" ? .start : t.symbol == "unknown" ? .unknown : t.warn ? .warn : .reset
            switch t.when {
            case .timer(let at): return HomeTime(mark: mark, timer: at, text: "")
            case .text(let text): return HomeTime(mark: mark, timer: nil, text: text)
            }
        }
        // The marks: "est." for a value whose reset was estimated, as the widget's rowPlan has them
        let mark = s.valueStatus == "reset_estimated" ? "est." : ""
        let parts = c.marks && !mark.isEmpty && !s.resetPassed ? [mark] : []
        let partsText = parts.isEmpty ? "" : "\(reset != nil ? " · " : "")\(parts.joined(separator: " · "))"
        var outs: [Double] = []
        if runsOut, let at = projection?.at { outs.append(at) }
        if let at = time?.timer { outs.append(at) }
        if let at = recentSettledAt(w), at > now { outs.append(at) }
        let fitLabel: String
        if let scope = w.scope, !scope.isEmpty {
            fitLabel = "\(scopeName(scope)) \(windowName(w).lowercased())"
        } else {
            fitLabel = "\(windowName(w)) limit"
        }
        return HomeRow(missing: false, id: w.id, label: rowLabel(w), labelRoom: nil, pct: lead.isEmpty ? value : "\(lead) \(value)",
                       dim: s.valueStatus == "old", time: time, partsText: partsText, missingText: "", bar: segments(s, now), fitLabel: fitLabel,
                       rank: rowRank(r),
                       outs: outs)
    }
}

/** Estimated text width (SF Pro character widths as a share of the font size; a little generous), as the widget estimates it */
func textWidth(_ text: String, _ size: Double, bold: Bool = false) -> Double {
    var em = 0.0
    for ch in text.unicodeScalars {
        let v = ch.value
        if v == 0xFE0E { continue }
        if ch == " " { em += 0.28 }
        else if ".,:;·'|()".unicodeScalars.contains(ch) { em += 0.32 }
        else if ch == "%" { em += 0.86 }
        else if v == 0x26A0 { em += 1.05 }
        else if (0x41...0x5A).contains(v) { em += 0.68 }
        else if (0x30...0x39).contains(v) { em += 0.6 }
        else if (0x61...0x7A).contains(v) { em += 0.56 }
        else if v >= 0x2E80 { em += 1 }
        else { em += 0.62 }
    }
    return em * size * (bold ? 1.06 : 1)
}

/** Estimated width of a countdown (H:MM:SS) */
public func timerWidth(_ date: Double, _ now: Double, _ size: Double) -> Double {
    let hours = Int((Swift.max(0, date - now) / 3_600_000).rounded(.down))
    return (size * 0.62 * Double(String(hours).count + 6) + 4).rounded(.up)
}

/** The rows' label and time line sizes, the same in every column: the size at which the longest fits the width, down to 0.7× */
private func fittedSizes(_ rows: [HomeRow], _ s: HomeScale, _ width: Double, _ now: Double) -> (Double, Double) {
    var label = 1.0
    var small = 1.0
    for r in rows {
        let pctW = 8 + textWidth(r.pct, s.pct, bold: !r.missing)
        let labelW = (textWidth(r.label, s.label) + textWidth(r.fitLabel, s.label)) / 2
        if labelW > 0 { label = Swift.min(label, (width - pctW) / labelW) }
        if !s.sub { continue }
        let resetW = r.time.map { t in s.small + 1 + (t.timer.map { timerWidth($0, now, s.small) } ?? textWidth(t.text, s.small)) } ?? 0
        let need = r.missing ? textWidth(r.missingText, s.small) : resetW + textWidth(r.partsText, s.small)
        if need > 0 { small = Swift.min(small, width / need) }
    }
    let k = { (v: Double) in Swift.max(0.7, Swift.min(1, v)) }
    return ((s.label * k(label) * 2).rounded(.down) / 2, (s.small * k(small) * 2).rounded(.down) / 2)
}

/** The header's words after the name, and the text beside the dot, as the width leaves room for (the plan first, then Demo, then
 * the text beside the dot) */
private func headerFit(_ g: HomeGroup, _ s: HomeScale, _ slot: Double, _ width: Double) -> ([String], String) {
    var extras = g.extras
    var freshText = g.freshText
    func over() -> Bool {
        let fixed = slot + 5 + textWidth(g.name, s.name, bold: true) + 2
            + (g.fresh != nil ? 6 + (freshText.isEmpty ? 0 : textWidth(freshText, s.headerSmall) + 3) : 0) + 4
        return fixed + extras.reduce(0) { $0 + 5 + textWidth($1, s.headerSmall) } > width
    }
    while !extras.isEmpty && over() {
        if extras == ["Demo"] && !freshText.isEmpty { freshText = "" } else { extras.removeFirst() }
    }
    while !freshText.isEmpty && over() {
        let parts = freshText.split(separator: " ", omittingEmptySubsequences: false)
        freshText = parts.count > 1 ? parts.dropLast().joined(separator: " ") : ""
    }
    return (extras, freshText)
}

/** The note under the content while the values shown are the last ones read */
func cachedNote(_ savedAt: Double?, _ now: Double) -> String {
    guard let t = savedAt, t.isFinite else { return "\(WARN_MARK) Can't update · showing last data" }
    let minutes = Swift.max(0, jsRound((now - t) / 60_000))
    return "\(WARN_MARK) Can't update · data from \(formatDuration(minutes)) ago"
}

/** The width of the slot every icon takes, as a factor of the icon size: the widest icon in use (each one's width / height; nil
 * for a provider drawn without one) */
public func iconSlot(_ aspects: [Double?]) -> Double {
    aspects.reduce(1.0) { m, a in a.map { Swift.max(m, iconFit($0, 1).w) } ?? m }
}

/** The size an icon of that shape is drawn at in place of a square of side `box`: a wide one gets the square's area (at most 1.5× as
 * wide), a tall one its height */
public func iconFit(_ aspect: Double, _ box: Double) -> (w: Double, h: Double) {
    let ar = aspect.isFinite && aspect > 0 ? aspect : 1
    if ar < 1 { return (box * ar, box) }
    let w = Swift.min(box * ar.squareRoot(), box * 1.5)
    return (w, w / ar)
}

/** What a home screen size draws of the view at `now`: `width` × `height` points; `series` the weekly series drawn in the large
 * chart; `cached` when the values are the last ones read (read at `cachedAt`); `demo` for the sample; `iconSlot` the icons' slot */
public func homeLayout(_ view: View, size: HomeSize, width: Double, height: Double, now: Double, tz: TimeZone,
                       series: [(String, [TrendPoint])] = [], cached: Bool = false, cachedAt: Double? = nil, demo: Bool = false,
                       iconSlot slot: Double = 1) -> HomeLayout {
    displayZone = tz
    let content = Content.of(size)
    var scale = HomeScale.of(size)
    let pad = padding(size)
    let inner = width - 2 * pad
    let large = size == .large
    // In small, two stacked groups pull the visual center down: a little space below lifts them
    let lift = size == .small ? 2.0 : 0
    let groups = picks(view, size, now)
    let two = groups.count >= 2
    let smallThree = size == .small && groups.count >= 3
    if smallThree { scale = HomeScale.smallThree }
    // Three columns leave a header no room for Demo: it is said once at the bottom instead
    let demoNote = demo && groups.count >= 3 && size != .small
    let showNote = (cached || demoNote) && size != .small
    // The height for the rows: inside the padding, less the lift, the note row and 2pt for the estimate's error
    let room = height - 2 * pad - lift - (showNote ? 4 + scale.small * 1.25 : 0) - 2
    let message = scale.label * 1.25
    let mins = groups.map { $0.rows.isEmpty ? message : 0 }
    let ranks = groups.map { $0.rows.map(rowRank) }
    let counts = { (max: Int) in groups.map { Swift.min(max, $0.rows.count) } }
    var between = 0.0
    // The large chart's share first (spacing, heading, least height); none when no provider shown has a weekly limit
    let withChart = large && content.trend && groups.contains { view.provider($0.provider)?.window(TREND_WINDOW) != nil }
    let chart = withChart ? trendChrome(scale) + TREND_MIN_HEIGHT : 0
    let limits: [Int]
    if large && !two {
        limits = fitRows(counts(maxWindowsSingle(.large)), scale, room - chart, 0, mins, ranks)
    } else if large {
        limits = groups.indices.map { i in
            fitRows([Swift.min(maxWindows(.large), groups[i].rows.count)], scale, room - chart, 0, [mins[i]], [ranks[i]])[0]
        }
    } else if two && size != .small {
        limits = groups.indices.map { i in fitRows([Swift.min(maxWindows(size), groups[i].rows.count)], scale, room, 0, [mins[i]], nil)[0] }
    } else {
        between = smallThree ? 6 : size == .small ? 10 : 12
        limits = fitRows(counts(size == .small && two ? maxWindows(.small) : maxWindowsSingle(size)), scale, room, between, mins, ranks)
    }
    var laid: [HomeGroup] = []
    for (i, g) in groups.enumerated() {
        let sources = visibleRows(g.rows, ranks[i], limits[i])
        let shown = sources.compactMap { $0.shown?.w.id }
        var fresh: Fresh?
        var freshText = ""
        if view.provider(g.provider) != nil && !shown.isEmpty {
            var level = freshnessOf(view, g.provider, now, ids: shown)
            // The values are the last ones read: never green, and ⚠ beside the dot
            if cached {
                if level == "fresh" { level = "stale" }
                freshText = WARN_MARK
            }
            fresh = Fresh(level: level, color: freshColor(level))
        }
        laid.append(HomeGroup(provider: g.provider, name: g.name, color: brandColor(g.provider), message: g.message,
                              rows: sources.map { plan($0, content, now) }, fresh: fresh, freshText: freshText,
                              extras: demo && !demoNote ? ["Demo"] : []))
    }
    // The rows' height as drawn: side by side, the tallest column; stacked, all of them with the space between
    let heightOf = { (g: HomeGroup) in groupHeight(scale, g.rows.count, g.rows.isEmpty ? message : 0) }
    let columns = laid.map(heightOf).max() ?? 0
    let sideBySide = large || (two && size != .small)
    let columnsHeight = Swift.max(0, columns)
    let stackedHeight = laid.map(heightOf).reduce(0, +) + between * Double(Swift.max(0, laid.count - 1))
    let rowsHeight = sideBySide ? columnsHeight : stackedHeight
    // The chart's floor: never lower than it once was, nor under its least
    let before = (room - columnsHeight * 1.1 - trendChrome(scale) - (TREND_GAP_BEFORE - TREND_GAP)).rounded(.down)
    let chartFloor = withChart ? Swift.max(TREND_MIN_HEIGHT, before) : 0
    // What the rows and the chart's floor leave goes to large's lift (up to LARGE_LIFT); the chart takes the rest
    let spare = room - rowsHeight - (withChart ? trendChrome(scale) + chartFloor : 0)
    let raised = large ? Swift.max(0, Swift.min(LARGE_LIFT, spare.rounded(.down))) : 0
    let available = room - raised
    let trendHeight = withChart ? Swift.max(TREND_MIN_HEIGHT, (available - columnsHeight - trendChrome(scale)).rounded(.down)) : 0
    // Small with providers stacked: half the room left under them goes between them
    if size == .small && laid.count >= 2 {
        between += Swift.max(0, Swift.min(SMALL_SPREAD_MAX, ((available - rowsHeight) / 2 / Double(laid.count - 1)).rounded(.down)))
    }
    let gap = groups.count >= 3 ? 10.0 : 14
    let colWidth = two ? ((inner - gap * Double(groups.count - 1)) / Double(groups.count)).rounded(.down) : inner
    let arrangement: HomeArrangement = sideBySide ? (two ? .columns : .single) : .stacked
    let rowWidth = arrangement == .columns ? colWidth : inner
    // The same text sizes in every column (one provider in large: its own)
    let fitted = arrangement == .single ? Array(laid.prefix(1)) : laid
    let (labelSize, smallSize) = fittedSizes(fitted.flatMap(\.rows), scale, rowWidth, now)
    for i in laid.indices {
        (laid[i].extras, laid[i].freshText) = headerFit(laid[i], scale, scale.icon * slot, rowWidth)
        for j in laid[i].rows.indices {
            let r = laid[i].rows[j]
            // A label too long even at the smallest size is cut, leaving the value its room
            let fits = (rowWidth - (8 + textWidth(r.pct, scale.pct, bold: !r.missing))).rounded(.down)
            if textWidth(r.label, labelSize) > fits { laid[i].rows[j].labelRoom = Swift.max(0, fits) }
        }
    }
    let nothing = laid.isEmpty || laid.allSatisfy { $0.rows.isEmpty && $0.message == "No data" }
    let note = showNote ? [demoNote ? "Demo" : "", cached ? cachedNote(cachedAt, now) : ""].filter { !$0.isEmpty }.joined(separator: " · ") : ""
    let drawnChart = !nothing && trendHeight > 0 ? chartModel(view, series, now, tz, width: inner, height: trendHeight) : nil
    return HomeLayout(
        size: size, now: now, width: width, height: height, pad: pad, inner: inner, scale: scale, message: nothing ? "No data yet" : nil,
        arrangement: arrangement, groups: nothing ? [] : laid, colWidth: colWidth, gap: gap, between: between, lift: lift + raised,
        labelSize: labelSize, smallSize: smallSize, iconSlot: slot, chart: drawnChart, chartHeight: drawnChart == nil ? 0 : trendHeight,
        note: note.isEmpty ? nil : note, outs: nothing ? [] : laid.flatMap { $0.rows.flatMap(\.outs) }
    )
}

// MARK: - Bars

/** Where color meets gray: gray thinner than the end's radius would vanish in the rounding, so it gets a least width (radius + 1pt)
 * and the color gives way (to the right first; to the left only where the bar ends) */
private func drawnJunction(_ remainingEnd: Double, _ recentEnd: Double, _ height: Double, _ width: Double) -> (Double, Double) {
    if recentEnd <= remainingEnd { return (remainingEnd, recentEnd) }
    let minGray = height / 2 + 1
    if recentEnd - remainingEnd >= minGray { return (remainingEnd, recentEnd) }
    let end = Swift.min(width, remainingEnd + minGray)
    return (end - minGray >= remainingEnd - 1e-9 ? remainingEnd : Swift.max(0, end - minGray), end)
}

/** A bar's pieces from the left: what is likely left after the reset (solid), what is likely used before it (lighter), the recent
 * consumption (gray). The first is at least as wide as the bar is high (its rounding never leaves the track); the later ones give way */
func barPieces(_ b: BarSegments, width: Double, height: Double, color: String) -> [BarPiece] {
    let remainingEnd0 = b.remaining * width
    let recentEnd0 = Swift.min(width, remainingEnd0 + b.recent * width)
    let (remainingEnd, recentEnd) = drawnJunction(remainingEnd0, Swift.min(width, recentEnd0), height, width)
    let projected = Swift.min(remainingEnd, b.projected * width)
    let solidEnd = remainingEnd - projected
    let alpha = b.faded ? 0.35 : 1
    var pieces = [
        BarPiece(x: 0, w: solidEnd, color: color, alpha: alpha, leftCap: 0, rightCap: 0, concaveLeft: false, recent: false),
        BarPiece(x: solidEnd, w: projected, color: color, alpha: alpha * 0.35, leftCap: 0, rightCap: 0, concaveLeft: false, recent: false),
        BarPiece(x: remainingEnd, w: recentEnd - remainingEnd, color: RECENT_COLOR, alpha: alpha, leftCap: 0, rightCap: 0, concaveLeft: false,
                 recent: true),
    ].filter { $0.w > 0.01 }
    let minFirst = Swift.min(height, width)
    if let first = pieces.first, first.w < minFirst {
        pieces[0].w = minFirst
        // The overflow comes off the later pieces: the lighter part first, gray only down to its least width
        var over = pieces.reduce(0) { $0 + $1.w } - width
        for i in pieces.indices.dropFirst() {
            if over <= 0 { break }
            let floor = pieces[i].recent ? Swift.min(pieces[i].w, height / 2 + 1) : 0
            let cut = Swift.min(over, pieces[i].w - floor)
            pieces[i].w -= cut
            over -= cut
        }
        var x = 0.0
        for i in pieces.indices {
            pieces[i].x = x
            x += pieces[i].w
        }
        for i in pieces.indices.dropFirst().reversed() where pieces[i].w <= 0.01 { pieces.remove(at: i) }
    }
    // Every right end rounded; the first's left end too, the later ones' concave along the piece before
    for i in pieces.indices {
        pieces[i].rightCap = i == 0 ? Swift.min(height / 2, pieces[i].w / 2) : Swift.min(height / 2, pieces[i].w)
        pieces[i].leftCap = i == 0 ? pieces[i].rightCap : pieces[i - 1].rightCap
        pieces[i].concaveLeft = i > 0
    }
    return pieces
}

/** A band's outline (from x, w wide): its right end rounded with rightCap, its left end rounded with leftCap, or concave along the
 * piece before it. Neither end is a straight line, and pieces meet with no gap */
public func barShape(_ x: Double, _ w: Double, _ height: Double, leftCap: Double, rightCap: Double, concaveLeft: Bool) -> [ShapeStep] {
    let h = height
    let start = concaveLeft ? x - leftCap : x + leftCap
    var steps: [ShapeStep] = [.move(start, 0), .line(x + w - rightCap, 0)]
    if rightCap > 0 {
        steps += [.quad(x + w, h / 2, x + w, 0), .quad(x + w - rightCap, h, x + w, h)]
    } else {
        steps.append(.line(x + w, h))
    }
    steps.append(.line(start, h))
    if leftCap > 0 {
        steps += [.quad(x, h / 2, x, h), .quad(start, 0, x, 0)]
    } else {
        steps.append(.line(x, 0))
    }
    steps.append(.close)
    return steps
}

/** A whole band with both ends rounded (the track) */
public func trackShape(_ width: Double, _ height: Double) -> [ShapeStep] {
    let cap = Swift.min(height / 2, width / 2)
    return barShape(0, width, height, leftCap: cap, rightCap: cap, concaveLeft: false)
}

// MARK: - For the tests

/** Each group's rows a size shows before they are fitted to its height: provider, then the rows' ids (nil for a missing one), labels
 * and values */
func homeRows(_ view: View, _ size: HomeSize, _ now: Double, _ tz: TimeZone) -> [(provider: String, message: String?, rows: [HomeRow])] {
    displayZone = tz
    let content = Content.of(size)
    return picks(view, size, now).map { g in (g.provider, g.message, g.rows.map { plan($0, content, now) }) }
}
