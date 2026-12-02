// What the app leaves for its widget: ~/Library/Application Support/Headroom/widget.json, written whenever what the widget would draw
// changes. Live, the view (only what the widget reads of the server's: none of its fields that change with every read), when it was
// read and the weekly series read for it; for the sample, only which one (the widget builds it); before a server is set,
// only that. Never the token, the keychain item that holds it, or the server's address: the widget reads no server.

import Foundation

/** The file's name in the app's folder */
public let WIDGET_FILE = "widget.json"
/** A snapshot is a few tens of kilobytes: a view is 2 MB at most (as the app reads one), with room for the series */
public let MAX_WIDGET_BYTES = 3 * 1024 * 1024
/** A live snapshot whose read is older than this, though no read failed, is the last values all the same: the app isn't running (it
 * keeps the time fresher than REFRESH_READ_MS while it reads) */
public let LOST_READ_MS = 20 * 60_000.0
let REFRESH_READ_MS = 10 * 60_000.0

/** What the widget reads of a view: what sanitizeView checks and the widget draws (no PC names, no times relative to the read) */
private let VIEW_KEYS = ["view_version", "data_version", "boundaries"]
private let PROVIDER_KEYS = ["status", "plan", "error_code", "blocked", "main_window_ids", "window_ids"]
private let WINDOW_KEYS = ["id", "label", "scope", "used_percent", "recent_consumed_percent", "recent_minutes", "recent_quality", "confidence",
                           "fetched_at", "resets_at", "rate_15m", "rate_60m", "rate_24h", "rate_pace", "detail_only"]

/** A view as the snapshot keeps it: the server's with only the fields the widget reads (each as it was, a missing one still missing) */
public func widgetView(_ body: JSON) -> JSON {
    guard let o = body.object else { return body }
    var out: [String: JSON] = [:]
    for k in VIEW_KEYS { if let v = o[k] { out[k] = v } }
    for p in PROVIDER_ORDER {
        guard let v = o[p] else { continue }
        guard let po = v.object else {
            out[p] = v
            continue
        }
        var q: [String: JSON] = [:]
        for k in PROVIDER_KEYS { if let x = po[k] { q[k] = x } }
        if let ws = po["windows"] {
            q["windows"] = ws.object.map { wo in
                .object(wo.mapValues { w in w.object.map { .object($0.filter { WINDOW_KEYS.contains($0.key) }) } ?? w })
            } ?? ws
        }
        out[p] = .object(q)
    }
    return .object(out)
}

public struct WidgetSnapshot: Equatable {
    public enum Mode: String {
        case live, sample, setup
    }

    public var mode: Mode
    /** The view as the server sent it (live) */
    public var view: JSON?
    /** When it was read (milliseconds) */
    public var readAt: Double?
    /** The last read failed, or the app isn't running: the values are the last ones read */
    public var stale: Bool
    /** Why there is no view yet (live) */
    public var error: String?
    /** The weekly series read for the view, each as the server sends one (provider, boundary, windows.seven_day) */
    public var series: [JSON]
    /** The providers drawn with their second icon */
    public var altIcons: [String]
    /** The sample chosen (one of DEMO_SCENARIOS' names; the default outside the sample) */
    public var sample: String

    public init(mode: Mode, view: JSON? = nil, readAt: Double? = nil, stale: Bool = false, error: String? = nil, series: [JSON] = [],
                altIcons: [String] = [], sample: String = DEFAULT_DEMO) {
        self.mode = mode
        self.view = view
        self.readAt = readAt
        self.stale = stale
        self.error = error
        self.series = series
        self.altIcons = altIcons
        self.sample = mode == .sample && DEMO_SCENARIOS.contains { $0.name == sample } ? sample : DEFAULT_DEMO
    }

    /** What the app shows now, as its widget is to show it; nil when the widget is to keep what it has (right after the app starts,
     * before its first read: the last values stay until it has read). `series` is what the Overview read for this view (each
     * provider's series, read under the view's boundary); `previous` the snapshot last written */
    public static func of(_ s: State, series: [(String, [TrendPoint])], previous: WidgetSnapshot?) -> WidgetSnapshot? {
        let icons = s.settings.prefs.altIcons
        switch s.mode {
        case .demo: return WidgetSnapshot(mode: .sample, altIcons: icons, sample: s.settings.prefs.demoScenario)
        case .setup: return WidgetSnapshot(mode: .setup, altIcons: icons)
        case .live: break
        }
        if let view = s.view, let body = s.body {
            var bodies = series.compactMap { item -> JSON? in
                view.boundary(item.0).map { seriesBody(item.0, $0, item.1) }
            }
            // A provider's series not read since (the app started again): the one before, while it was read under the view's account
            for old in previous?.series ?? [] {
                guard let p = old["provider"]?.string, !bodies.contains(where: { $0["provider"]?.string == p }),
                      let b = old["boundary"]?.string, b == view.boundary(p) else { continue }
                bodies.append(old)
            }
            let rank = { (b: JSON) in PROVIDER_ORDER.firstIndex(of: b["provider"]?.string ?? "") ?? PROVIDER_ORDER.count }
            bodies.sort { rank($0) < rank($1) }
            // The values saved before the app started are the last ones read, of the time they were saved (or of the later time the
            // widget's file has for the same values)
            if let saved = s.cachedAt {
                let shown = widgetView(body)
                let times = [saved, previous?.view == shown ? previous?.readAt : nil].compactMap { $0 }.filter(\.isFinite)
                return WidgetSnapshot(mode: .live, view: shown, readAt: times.max(), stale: true, series: bodies, altIcons: icons)
            }
            return WidgetSnapshot(mode: .live, view: widgetView(body), readAt: s.fetchedAt.map { Double($0) }, stale: s.error != nil,
                                  series: bodies, altIcons: icons)
        }
        // Nothing read since the app started, with the same settings: what the widget shows from before stays, said to be the last
        // values once a read fails
        if s.generation == 0, var kept = previous, kept.mode == .live, kept.view != nil {
            if s.error == nil { return nil }
            kept.stale = true
            kept.altIcons = icons
            return kept
        }
        return WidgetSnapshot(mode: .live, error: s.error, altIcons: icons)
    }

    /** Whether the widget, drawing at `now`, shows the values as the last ones read: a read failed, or none for LOST_READ_MS */
    public func cached(at now: Double) -> Bool {
        guard mode == .live, view != nil else { return false }
        return stale || (readAt.map { now - $0 > LOST_READ_MS } ?? false)
    }

    /** Whether to write this over `last` (what the file holds) at `now`, and whether the widget is to draw it at once rather than
     * with the next new values: a change of what it draws (at once when more than the values changed), or the same values read
     * again once the time in the file is REFRESH_READ_MS old (at once when the widget may already say they are the last ones) */
    public func change(from last: WidgetSnapshot?, now: Double) -> (write: Bool, urgent: Bool) {
        guard let last else { return (true, true) }
        if !sameShown(as: last) {
            let urgent = last.mode != mode || last.stale != stale || (last.view == nil) != (view == nil) || last.error != error
                || last.altIcons != altIcons || last.sample != sample || Self.states(last.view) != Self.states(view)
            return (true, urgent)
        }
        guard mode == .live, view != nil, !stale, let read = readAt, let before = last.readAt, read - before >= REFRESH_READ_MS
        else { return (false, false) }
        return (true, now - before > LOST_READ_MS)
    }

    /** Each provider's status and error in a view: a change (a stop, an access denial) is drawn at once, as a failed read is */
    private static func states(_ view: JSON?) -> [JSON?] {
        PROVIDER_ORDER.flatMap { p in ["status", "error_code"].map { view?[p]?[$0] } }
    }

    /** The same snapshot, its values said to be the last ones read (the app is quitting) */
    public var quitting: WidgetSnapshot {
        var s = self
        if s.mode == .live && s.view != nil { s.stale = true }
        return s
    }

    /** Whether the widget would draw the same: the time of the read counts only while it is shown (the values are the last ones);
     * the server's number for its data never does (it moves with every save, also when nothing else changed) */
    public func sameShown(as other: WidgetSnapshot) -> Bool {
        var a = self
        var b = other
        if !a.stale { a.readAt = nil }
        if !b.stale { b.readAt = nil }
        a.view = a.view.map(Self.unnumbered)
        b.view = b.view.map(Self.unnumbered)
        return a == b
    }

    /** A view without the server's number for its data */
    private static func unnumbered(_ view: JSON) -> JSON {
        guard case .object(var o) = view else { return view }
        o["data_version"] = nil
        return .object(o)
    }

    public var json: JSON {
        var o: [String: JSON] = [
            "version": .number(1), "mode": .string(mode.rawValue), "stale": .bool(stale), "series": .array(series),
            "alt_icons": .array(altIcons.map(JSON.string)),
        ]
        if let view { o["view"] = view }
        if let readAt { o["read_at"] = .number(readAt) }
        if let error { o["error"] = .string(error) }
        if mode == .sample { o["sample"] = .string(sample) }
        return .object(o)
    }

    public var encoded: Data {
        Data(json.text.utf8)
    }

    /** A snapshot from the file's bytes; nil when they aren't one */
    public static func decode(_ data: Data) -> WidgetSnapshot? {
        guard data.count <= MAX_WIDGET_BYTES, let o = JSON.parse(data)?.object, o["version"] == .number(1),
              let mode = o["mode"]?.string.flatMap(Mode.init(rawValue:)) else { return nil }
        let view = o["view"].flatMap { $0.object != nil ? $0 : nil }
        let readAt = o["read_at"]?.number
        let series = (o["series"]?.array ?? []).filter { $0.object != nil }
        let icons = Set((o["alt_icons"]?.array ?? []).compactMap(\.string))
        return WidgetSnapshot(mode: mode, view: mode == .live ? view : nil, readAt: readAt, stale: o["stale"]?.bool ?? false,
                              error: o["error"]?.string.map { utf16Prefix($0, 120) }, series: mode == .live ? series : [],
                              altIcons: PROVIDER_ORDER.filter(icons.contains), sample: o["sample"]?.string ?? DEFAULT_DEMO)
    }

    /** Writes it to the file at once (a reader never sees half of it), making the folder when needed */
    public func write(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try encoded.write(to: url, options: .atomic)
    }

    /** What a file holds */
    public enum Loaded: Equatable {
        case none
        /** There, but it can't be read or isn't a snapshot */
        case unreadable
        case snapshot(WidgetSnapshot)
    }

    public static func load(from url: URL) -> Loaded {
        do {
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            guard let bytes = attributes[.size] as? NSNumber, bytes.intValue <= MAX_WIDGET_BYTES else { return .unreadable }
            return decode(try Data(contentsOf: url)).map(Loaded.snapshot) ?? .unreadable
        } catch let e as CocoaError where e.code == .fileReadNoSuchFile || e.code == .fileNoSuchFile {
            return .none
        } catch {
            return .unreadable
        }
    }

    /** The snapshot in a file; nil when there is none, or it can't be read */
    public static func read(from url: URL) -> WidgetSnapshot? {
        if case .snapshot(let s) = load(from: url) { return s }
        return nil
    }

    /** The weekly series it carries that were read under the view's account, checked as the widget checks them, at `now` */
    public func weekly(_ view: View, now: Double) -> [(String, [TrendPoint])] {
        series.compactMap { body -> (String, [TrendPoint])? in
            guard let p = body["provider"]?.string, PROVIDER_ORDER.contains(p), sameAccount(view, p, body),
                  let points = sanitizeHistory(body, provider: p, now: now) else { return nil }
            return (p, points)
        }
    }
}

/** A weekly series in the shape the server sends it */
private func seriesBody(_ provider: String, _ boundary: String, _ points: [TrendPoint]) -> JSON {
    .object([
        "provider": .string(provider), "boundary": .string(boundary),
        "windows": .object([TREND_WINDOW: .array(points.map { p in
            .object(["at": .string(isoTime(p.at)), "used_percent": .number(p.used), "break": p.brk ? .string("reset") : .null])
        })]),
    ])
}

/** A time (milliseconds) as the server writes one: "2026-11-16T13:05:00.000Z" */
public func isoTime(_ ms: Double) -> String {
    let whole = ms.rounded(.down)
    let seconds = Int((whole / 1000).rounded(.down))
    let millis = Int(whole - Double(seconds) * 1000)
    let day = Int((Double(seconds) / 86_400).rounded(.down))
    let rest = seconds - day * 86_400
    let (y, m, d) = civilFromDays(day)
    return String(format: "%04d-%02d-%02dT%02d:%02d:%02d.%03dZ", y, m, d, rest / 3600, rest % 3600 / 60, rest % 60, millis)
}
