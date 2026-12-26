// The Overview's weekly chart and history, as the widget's details screen has them: the weekly series and the events as the server
// sends them, checked as the widget checks them (sanitizeHistory, sanitizeEvents), then what the chart draws and what the history
// lists (its detailChart, and the history in detailHtml). clients/windows/src/week.rs carries the same; clients/windows/tests/
// parity.json holds the widget's own answers.

import Foundation

/** The span the weekly series is read for (7 days and 2 hours), and the limit it is of */
public let TREND_HOURS = 170.0
public let TREND_WINDOW = "seven_day"
/** The chart's lines are kept this far in from its edges */
private let INSET = 3.0
private let HOUR_MS = 3_600_000.0
private let DAY_MS = 86_400_000.0
private let WEEK_MS = 7 * DAY_MS
/** The largest whole number a double holds exactly (Number.isSafeInteger) */
private let SAFE = 9_007_199_254_740_991.0

private let WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
private let MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]

/** Math.max, which gives NaN when either is */
private func jsMax(_ a: Double, _ b: Double) -> Double {
    a.isNaN || b.isNaN ? .nan : Swift.max(a, b)
}

/** x within lo...hi (NaN stays NaN) */
private func clamp(_ x: Double, _ lo: Double, _ hi: Double) -> Double {
    x.isNaN ? x : Swift.min(Swift.max(x, lo), hi)
}

/** A stable sort (equal ones keep their order) */
private func stableSorted<T>(_ list: [T], _ before: (T, T) -> Bool) -> [T] {
    list.enumerated().sorted { a, b in
        before(a.element, b.element) ? true : before(b.element, a.element) ? false : a.offset < b.offset
    }.map(\.element)
}

// MARK: - The weekly series

/** A point of a weekly series: when, how much was used, and whether the line breaks before it (only after a reset) */
public struct TrendPoint: Equatable {
    public var at: Double
    public var used: Double
    public var brk: Bool

    var json: [String: Any] {
        ["at": at, "used": used, "brk": brk]
    }
}

/** A provider's weekly series (GET /v2/history) for one limit: its points over the last `hours`, sorted and thinned to 240 (an empty
 * list when the server has none for that limit). nil when it is not what the server sends */
public func sanitizeHistory(_ body: JSON, provider: String, windowId: String = TREND_WINDOW, now: Double, hours: Double = TREND_HOURS) -> [TrendPoint]? {
    guard let o = body.object, o["provider"]?.string == provider, let windows = o["windows"] else { return nil }
    let list: JSON
    switch windows {
    case .object(let w):
        guard let l = w[windowId] else { return [] }
        list = l
    // A list is an object in JavaScript too, without that key
    case .array: return []
    default: return nil
    }
    guard let items = list.array, items.count <= 5000 else { return nil }
    let since = now - hours * HOUR_MS
    var out: [TrendPoint] = []
    for item in items {
        guard let p = item.object, let atText = p["at"]?.string, p.keys.contains("break") else { return nil }
        let at = parseTime(atText)
        guard let used = p["used_percent"]?.number, used >= 0, used <= 100, at.isFinite else { return nil }
        let brk: Bool
        switch p["break"] {
        case .null?, .string("gap")?: brk = false
        case .string("reset")?: brk = true
        default: return nil
        }
        if at < since || at > now + 60_000 { continue }
        out.append(TrendPoint(at: at, used: used, brk: brk))
    }
    return thinPoints(stableSorted(out) { $0.at < $1.at }, 240)
}

/** At most `max` points, picked evenly with the first and the last; a break on a dropped point goes to the next one picked */
func thinPoints(_ points: [TrendPoint], _ max: Int) -> [TrendPoint] {
    if points.count <= max { return points }
    let n = Double(points.count)
    var picked: [Int] = []
    for k in 0..<max {
        let i = Int(jsRound(Double(k) * (n - 1) / Double(max - 1)))
        if !picked.contains(i) { picked.append(i) }
    }
    var out: [TrendPoint] = []
    var prev = -1
    for i in picked {
        var p = points[i]
        if !out.isEmpty { p.brk = points[(prev + 1)...i].contains { $0.brk } }
        out.append(p)
        prev = i
    }
    return out
}

// MARK: - Events

private let EVENT_KINDS = ["threshold", "limit", "reset", "soon", "anomalous", "provider_error", "collection_stopped", "collection_resumed"]

/** An event the server judged (only the fields shown) */
public struct Event {
    public var seq: Double
    public var createdAt: String?
    public var kind: String
    public var provider: String?
    public var windowId: String?
    public var label: String?
    public var scope: String?
    public var cycle: String?
    public var threshold: Double?
    public var usedPercent: Double?
    public var etaMinutes: Double?
    public var resetsAt: String?
    public var blocked: Bool?
    public var errorCode: String?
    public var confirmed: Bool?
    public var lastReceivedAt: String?
    public var boundary: String?

    var json: [String: Any] {
        let v = { (x: Any?) -> Any in x ?? NSNull() }
        return [
            "seq": seq, "created_at": v(createdAt), "kind": kind, "provider": v(provider), "window_id": v(windowId), "label": v(label),
            "scope": v(scope), "cycle": v(cycle), "threshold": v(threshold), "used_percent": v(usedPercent), "eta_minutes": v(etaMinutes),
            "resets_at": v(resetsAt), "blocked": v(blocked), "error_code": v(errorCode), "confirmed": v(confirmed),
            "last_received_at": v(lastReceivedAt), "boundary": v(boundary),
        ]
    }
}

/** The events read (GET /v2/events) */
public struct Events {
    public var lastSeq: Double
    public var oldestSeq: Double?
    public var events: [Event]

    var json: [String: Any] {
        ["last_seq": lastSeq, "oldest_seq": oldestSeq ?? NSNull(), "events": events.map(\.json)]
    }
}

private func safeInteger(_ v: JSON?) -> Double? {
    guard let x = v?.number, x.rounded(.towardZero) == x, abs(x) <= SAFE else { return nil }
    return x
}

/** A boundary stamp: a time and a sequence number ("2026-11-16T13:05:00.000Z#12"), or empty */
public func isStamp(_ s: String) -> Bool {
    if s.isEmpty { return true }
    let b = Array(s.utf8)
    guard let hash = b.firstIndex(of: UInt8(ascii: "#")) else { return false }
    let time = b[..<hash], seq = b[(hash + 1)...]
    let digit = { (c: UInt8) in c >= 48 && c <= 57 }
    return time.count <= 40 && time.allSatisfy { digit($0) || "TZ:.-".utf8.contains($0) }
        && (1...15).contains(seq.count) && seq.allSatisfy(digit)
}

/** The events response, checked: a malformed event is left out, a malformed response is nil */
public func sanitizeEvents(_ body: JSON) -> Events? {
    guard let o = body.object, let lastSeq = safeInteger(o["last_seq"]), lastSeq >= 0, let list = o["events"]?.array, list.count <= 1000
    else { return nil }
    var events: [Event] = []
    for item in list {
        guard let e = item.object, let seq = safeInteger(e["seq"]), seq >= 1, let kind = oneOf(e["kind"], EVENT_KINDS) else { continue }
        events.append(Event(
            seq: seq,
            createdAt: text(e["created_at"], 40),
            kind: kind,
            provider: oneOf(e["provider"], PROVIDER_ORDER),
            windowId: e["window_id"]?.string.flatMap { isWindowId($0) ? $0 : nil },
            label: text(e["label"], 24),
            scope: text(e["scope"], 32),
            cycle: text(e["cycle"], 40),
            threshold: num(e["threshold"]),
            usedPercent: num(e["used_percent"]),
            etaMinutes: num(e["eta_minutes"]),
            resetsAt: text(e["resets_at"], 40),
            blocked: e["blocked"]?.bool,
            errorCode: oneOf(e["error_code"], ERROR_NAMES.map(\.0)),
            confirmed: e["confirmed"]?.bool,
            lastReceivedAt: text(e["last_received_at"], 40),
            boundary: e["boundary"]?.string.flatMap { isStamp($0) ? $0 : nil }
        ))
    }
    return Events(lastSeq: lastSeq, oldestSeq: safeInteger(o["oldest_seq"]), events: stableSorted(events) { $0.seq < $1.seq })
}

/** An event in a few words, led by its symbol ("◑ 20% left", "⊘ Limit reached", "↻ Reset (estimated)") */
public func eventPhrase(_ e: Event) -> String {
    switch e.kind {
    case "threshold": return "◑ \(jsNumber(Swift.max(0, 100 - (e.threshold ?? 0))))% left"
    case "limit": return e.windowId != nil ? "⊘ Limit reached" : "⊘ At its limit"
    case "reset": return "↻ Reset" + (e.confirmed == true ? "" : " (estimated)")
    case "soon": return "⚠\u{FE0E} ~\(e.threshold.map(jsNumber) ?? "?") min left"
    case "anomalous": return "⇡ Sudden use"
    case "provider_error": return "⚠\u{FE0E} \(e.errorCode.flatMap { lookup(ERROR_NAMES, $0) } ?? "Error")"
    case "collection_stopped": return "⏸\u{FE0E} No new values from the PCs"
    case "collection_resumed": return "▶\u{FE0E} Values updating again"
    default: return ""
    }
}

/** The short name of an event's limit ("5h", "Weekly", "Argon weekly"), nil for one without a limit */
public func eventLimit(_ e: Event) -> String? {
    guard let id = e.windowId else { return nil }
    let name = windowNameOf(id, e.label ?? "")
    if let scope = e.scope, !scope.isEmpty { return "\(scopeName(scope)) \(name.lowercased())" }
    return name
}

/** The limit in a row of the history, where only an icon or a dot tells the provider: Gemini's Claude models say whose they are */
func historyLimit(_ e: Event) -> String? {
    guard let limit = eventLimit(e), e.scope == "Claude and GPT", limit.hasPrefix("Claude ") else { return eventLimit(e) }
    return "Claude (Gemini) " + limit.dropFirst("Claude ".count)
}

// MARK: - Days and times in the local time zone

/** A time as the local clock reads it (milliseconds, as if UTC) */
private func localMs(_ ms: Double, _ tz: TimeZone) -> Double {
    ms + Double(tz.secondsFromGMT(for: Date(timeIntervalSince1970: ms / 1000))) * 1000
}

/** The local day of a time: days since 1970-01-01 */
private func localDay(_ ms: Double, _ tz: TimeZone) -> Int {
    Int((localMs(ms, tz) / DAY_MS).rounded(.down))
}

/** The start of a local day (a midnight skipped by a clock change moves forward, as JavaScript's new Date(y, m, d) does) */
private func midnight(_ day: Int, _ tz: TimeZone) -> Double {
    localToUTC(Double(day) * DAY_MS, tz)
}

/** A day's weekday, Sunday 0 (1970-01-01 was a Thursday) */
private func weekday(_ day: Int) -> Int {
    ((day % 7) + 7 + 4) % 7
}

/** A day's year, month (1 to 12) and day of the month (proleptic Gregorian) */
func civilFromDays(_ day: Int) -> (Int, Int, Int) {
    let z = day + 719_468
    let era = (z >= 0 ? z : z - 146_096) / 146_097
    let doe = z - era * 146_097
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100)
    let mp = (5 * doy + 2) / 153
    let month = mp < 10 ? mp + 3 : mp - 9
    return (yoe + era * 400 + (month <= 2 ? 1 : 0), month, doy - (153 * mp + 2) / 5 + 1)
}

/** This week's days in local time: Sunday 00:00 to the next Sunday 00:00 (8 times; a day may be 23 or 25 hours) */
public func weekDays(_ now: Double, _ tz: TimeZone) -> [Double] {
    guard now.isFinite else { return Array(repeating: .nan, count: 8) }
    let today = localDay(now, tz)
    let sunday = today - weekday(today)
    return (0..<8).map { midnight(sunday + $0, tz) }
}

/** "14:10": the time of day on the 24-hour clock with a two-digit hour */
public func timeOfDay(_ ms: Double, _ tz: TimeZone) -> String {
    guard ms.isFinite else { return "" }
    let local = localMs(ms, tz)
    let minutes = Int(((local - (local / DAY_MS).rounded(.down) * DAY_MS) / 60_000).rounded(.down))
    return String(format: "%02d:%02d", minutes / 60, minutes % 60)
}

/** A history day's heading: Today, Yesterday, or "Wed, Nov 18" (local days) */
public func dayLabel(_ ms: Double, _ now: Double, _ tz: TimeZone) -> String {
    guard ms.isFinite, now.isFinite else { return "" }
    let (day, today) = (localDay(ms, tz), localDay(now, tz))
    let diff = jsRound((midnight(today, tz) - midnight(day, tz)) / DAY_MS)
    if diff == 0 { return "Today" }
    if diff == 1 { return "Yesterday" }
    let (_, month, date) = civilFromDays(day)
    return "\(WEEKDAYS[weekday(day)]), \(MONTHS[month - 1]) \(date)"
}

// MARK: - The history

public struct HistoryRow {
    public var time: String
    public var provider: String?
    public var limit: String?
    public var what: String

    var json: [String: Any] {
        ["time": time, "provider": provider ?? NSNull(), "limit": limit ?? NSNull(), "what": what]
    }
}

public struct HistoryDay {
    public var day: String
    public var rows: [HistoryRow]

    var json: [String: Any] {
        ["day": day, "rows": rows.map(\.json)]
    }
}

/** The last 30 events (one provider's and those of none, when one is given), newest first, by local day */
public func historyModel(_ events: [Event], provider: String?, _ now: Double, _ tz: TimeZone) -> [HistoryDay] {
    displayZone = tz
    let shown = events.filter { provider == nil || $0.provider == provider || $0.provider == nil }
    var days: [HistoryDay] = []
    for e in shown.suffix(30).reversed() {
        let at = parseTime(e.createdAt)
        let day = at.isFinite ? dayLabel(at, now, tz) : ""
        if days.last?.day != day { days.append(HistoryDay(day: day, rows: [])) }
        days[days.count - 1].rows.append(HistoryRow(time: at.isFinite ? timeOfDay(at, tz) : "", provider: e.provider, limit: historyLimit(e),
                                                    what: eventPhrase(e)))
    }
    return days
}

// MARK: - The chart

/** A point of the chart, in pixels of its plot */
public struct XY: Equatable {
    public var x: Double
    public var y: Double

    var json: [Any] {
        [x, y]
    }
}

public struct ChartMark {
    public var x: Double
    public var color: String
}

public struct ChartSegment {
    public var from: XY
    public var to: XY
    public var color: String
}

public struct ChartForecast {
    public var from: XY
    public var to: XY
    public var color: String
    public var runsOut: Bool
}

public struct ChartLines {
    public var provider: String
    public var color: String
    /** Split at each reset; a line of one point is drawn as a dot */
    public var lines: [[XY]]
}

public struct ChartLabel {
    public var x: Double
    public var text: String
    public var today: Bool
}

public struct ChartScale {
    public var y: Double
    public var text: String
}

public struct ChartLegend {
    public var provider: String
    public var name: String
    public var color: String
}

/** What the weekly chart draws, in pixels of its plot */
public struct Chart {
    /** The lines between days */
    public var days: [Double]
    /** The 0, 50 and 100% lines */
    public var grid: [Double]
    public var resets: [ChartMark]
    /** Each provider's even pace through its current cycle */
    public var guides: [ChartSegment]
    /** The usage lines, lower ones last (in front) */
    public var lines: [ChartLines]
    public var forecasts: [ChartForecast]
    public var labels: [ChartLabel]
    public var scale: [ChartScale]
    /** The providers drawn; nil: no provider has a series this week yet */
    public var legend: [ChartLegend]?

    /** In the shape the widget's answers are written in (tests/parity.json) */
    var json: [String: Any] {
        [
            "days": days, "grid": grid,
            "resets": resets.map { ["x": $0.x, "color": $0.color] as [String: Any] },
            "guides": guides.map { ["from": $0.from.json, "to": $0.to.json, "color": $0.color] as [String: Any] },
            "lines": lines.map { ["provider": $0.provider, "color": $0.color, "lines": $0.lines.map { $0.map(\.json) }] as [String: Any] },
            "forecasts": forecasts.map { ["from": $0.from.json, "to": $0.to.json, "color": $0.color, "runs_out": $0.runsOut] as [String: Any] },
            "labels": labels.map { ["x": $0.x, "text": $0.text, "today": $0.today] as [String: Any] },
            "scale": scale.map { ["y": $0.y, "text": $0.text] as [String: Any] },
            "legend": legend.map { l in l.map { ["provider": $0.provider, "name": $0.name, "color": $0.color] as [String: Any] } } ?? NSNull(),
        ]
    }
}

private struct WeekRange {
    var start: Double
    var end: Double
    var days: [Double]
}

private func round1(_ x: Double) -> Double {
    jsRound(x * 10) / 10
}

private func trendY(_ used: Double, _ height: Double) -> Double {
    let pad = Swift.max(INSET, 1.5)
    return round1(pad + (1 - used / 100) * (height - 2 * pad))
}

/** Where a share of the limit (0 to 100) sits on a chart plot this high: the same as its lines (for the 25% and 75% lines) */
public func chartY(_ used: Double, height: Double) -> Double {
    trendY(used, height)
}

private func trendX(_ at: Double, _ r: WeekRange, _ width: Double) -> Double {
    round1(INSET + clamp((at - r.start) / (r.end - r.start), 0, 1) * (width - 2 * INSET))
}

/** The end of the weekly cycle containing now (a reset that has passed moved on by whole weeks) */
private func cycleEnd(_ w: Window, _ now: Double) -> Double? {
    var reset = parseTime(w.resetsAt)
    if !reset.isFinite { return nil }
    if reset <= now { reset += ((now - reset + 1) / WEEK_MS).rounded(.up) * WEEK_MS }
    return reset
}

/** The part of a-b (time, used) inside the range, interpolated at the edges */
private func clip(_ a: (Double, Double), _ b: (Double, Double), _ r: WeekRange) -> ((Double, Double), (Double, Double))? {
    let t0 = jsMax(a.0, r.start)
    let t1 = jsMin(b.0, r.end)
    if !(t1 > t0) { return nil }
    let at = { (t: Double) in a.1 + ((b.1 - a.1) * (t - a.0)) / (b.0 - a.0) }
    return ((t0, at(t0)), (t1, at(t1)))
}

/** The forecast's continuation: from the latest value to the run-out (ending at 100%) or the reset; and whether it runs out there */
private func forecastSegment(_ w: Window, _ r: WeekRange, _ now: Double) -> (((Double, Double), (Double, Double)), Bool)? {
    guard let projection = projectionRaw(w, now), let pace = paceOf(w) else { return nil }
    let runsOut = projection.runsOut
    let fetched = parseTime(w.fetchedAt)
    let from = fetched.isFinite ? fetched : now
    let end = runsOut ? (projection.at ?? .nan) : parseTime(w.resetsAt)
    let used: Double
    if runsOut {
        used = 100
    } else {
        let u = w.usedPercent + (pace * (end - from)) / HOUR_MS
        used = u.isNaN ? .nan : Swift.min(u, 100)
    }
    guard let seg = clip((from, w.usedPercent), (end, used), r) else { return nil }
    return (seg, runsOut && seg.1.0 == end)
}

/** The usage line of a series in the week, split at each reset */
private func sparkLines(_ points: [TrendPoint], _ r: WeekRange, _ width: Double, _ height: Double) -> [[XY]] {
    let span = r.end - r.start
    var lines: [[XY]] = []
    var current: [XY] = []
    for p in points {
        if p.at < r.start || p.at >= r.end { continue }
        if p.brk && !current.isEmpty {
            lines.append(current)
            current = []
        }
        let x = INSET + clamp(((p.at - r.start) / span) * (width - 2 * INSET), 0, width - 2 * INSET)
        current.append(XY(x: round1(x), y: trendY(p.used, height)))
    }
    if !current.isEmpty { lines.append(current) }
    return lines
}

/** The providers the weekly chart shows (the details' own: the widget's default ones) that have a weekly limit */
public func weeklyProviders(_ view: View) -> [String] {
    defaultProviders(view).filter { view.provider($0)?.window(TREND_WINDOW) != nil }
}

/** The weekly chart of the shown providers (the details' own: the widget's default ones), from their weekly series; nil when none
 * of them has a weekly limit */
public func chartModel(_ view: View, _ series: [(String, [TrendPoint])], _ now: Double, _ tz: TimeZone, width: Double, height: Double) -> Chart? {
    displayZone = tz
    let days = weekDays(now, tz)
    let r = WeekRange(start: days[0], end: days[7], days: days)
    let shown = defaultProviders(view).compactMap { p -> (String, Window, [TrendPoint]?)? in
        guard let w = view.provider(p)?.window(TREND_WINDOW) else { return nil }
        let points = series.first { $0.0 == p }.map { $0.1.filter { $0.at >= r.start && $0.at < r.end } }
        return (p, w, points)
    }
    if shown.isEmpty { return nil }
    let point = { (t: (Double, Double)) in XY(x: trendX(t.0, r, width), y: trendY(t.1, height)) }
    var chart = Chart(
        days: r.days[1..<7].map { trendX($0, r, width) },
        grid: [0.0, 50, 100].map { trendY($0, height) },
        resets: [], guides: [], lines: [], forecasts: [], labels: [],
        scale: [ChartScale(y: trendY(100, height) + 10, text: "100%"), ChartScale(y: trendY(0, height) - 3, text: "0%")],
        legend: nil
    )
    for (p, w, _) in shown {
        let color = brandColor(p)
        if let reset = cycleEnd(w, now) {
            for k in [-1.0, 0, 1] {
                let t = reset + k * WEEK_MS
                if t >= r.start && t < r.end { chart.resets.append(ChartMark(x: trendX(t, r, width), color: color)) }
            }
            if let guide = clip((reset - WEEK_MS, 0), (reset, 100), r) {
                chart.guides.append(ChartSegment(from: point(guide.0), to: point(guide.1), color: color))
            }
        }
        if let f = forecastSegment(w, r, now) {
            chart.forecasts.append(ChartForecast(from: point(f.0.0), to: point(f.0.1), color: color, runsOut: f.1))
        }
    }
    // Lower lines in front: drawn in falling order of their mean
    var drawn: [(String, [TrendPoint])] = []
    for (p, _, points) in shown {
        if let points, !points.isEmpty { drawn.append((p, points)) }
    }
    let mean = { (l: [TrendPoint]) in l.map(\.used).reduce(0, +) / Double(l.count) }
    chart.lines = stableSorted(drawn) { mean($0.1) > mean($1.1) }.map { p, l in
        ChartLines(provider: p, color: brandColor(p), lines: sparkLines(l, r, width, height))
    }
    let today = now.isFinite ? weekday(localDay(now, tz)) : 7
    chart.labels = WEEKDAYS.enumerated().map { i, text in
        ChartLabel(x: (trendX(r.days[i], r, width) + trendX(r.days[i + 1], r, width)) / 2, text: text, today: i == today)
    }
    if !drawn.isEmpty {
        chart.legend = shown.map { p, _, _ in ChartLegend(provider: p, name: providerName(p), color: brandColor(p)) }
    }
    return chart
}

/** Whether a weekly series read belongs with the view: read under the same account (the same boundary stamp) */
public func sameAccount(_ view: View, _ provider: String, _ body: JSON) -> Bool {
    guard let a = view.boundary(provider), let b = body["boundary"]?.string else { return false }
    return a == b
}
