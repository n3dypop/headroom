// What the app leaves for its widget: ~/Library/Application Support/Headroom/widget.json, written whenever what the app shows
// changes. Live, the view as the server sent it, when it was read and the weekly series the Overview read for it; for the sample,
// only that it is the sample (the widget builds it); before a server is set, only that. Never the token, the keychain item that
// holds it, or the server's address: the widget reads no server.

import Foundation

/** The file's name in the app's folder */
public let WIDGET_FILE = "widget.json"
/** A snapshot is a few tens of kilobytes; a file far larger is not one */
public let MAX_WIDGET_BYTES = 1024 * 1024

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

    public init(mode: Mode, view: JSON? = nil, readAt: Double? = nil, stale: Bool = false, error: String? = nil, series: [JSON] = [],
                altIcons: [String] = []) {
        self.mode = mode
        self.view = view
        self.readAt = readAt
        self.stale = stale
        self.error = error
        self.series = series
        self.altIcons = altIcons
    }

    /** What the app shows now, as its widget is to show it; nil when the widget is to keep what it has (right after the app starts,
     * before its first read: the last values stay until it has read). `series` is what the Overview read for this view (each
     * provider's series, read under the view's boundary); `previous` the snapshot last written */
    public static func of(_ s: State, series: [(String, [TrendPoint])], previous: WidgetSnapshot?) -> WidgetSnapshot? {
        let icons = s.settings.prefs.altIcons
        switch s.mode {
        case .demo: return WidgetSnapshot(mode: .sample, altIcons: icons)
        case .setup: return WidgetSnapshot(mode: .setup, altIcons: icons)
        case .live: break
        }
        if let view = s.view, let body = s.body {
            let bodies = series.compactMap { item -> JSON? in
                view.boundary(item.0).map { seriesBody(item.0, $0, item.1) }
            }
            return WidgetSnapshot(mode: .live, view: body, readAt: s.fetchedAt.map { Double($0) }, stale: s.error != nil, series: bodies,
                                  altIcons: icons)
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

    /** The same snapshot, its values said to be the last ones read (the app is quitting) */
    public var quitting: WidgetSnapshot {
        var s = self
        if s.mode == .live && s.view != nil { s.stale = true }
        return s
    }

    /** Whether the widget would draw the same: the time of the read counts only while it is shown (the values are the last ones) */
    public func sameShown(as other: WidgetSnapshot) -> Bool {
        var a = self
        var b = other
        if !a.stale { a.readAt = nil }
        if !b.stale { b.readAt = nil }
        return a == b
    }

    public var json: JSON {
        var o: [String: JSON] = [
            "version": .number(1), "mode": .string(mode.rawValue), "stale": .bool(stale), "series": .array(series),
            "alt_icons": .array(altIcons.map(JSON.string)),
        ]
        if let view { o["view"] = view }
        if let readAt { o["read_at"] = .number(readAt) }
        if let error { o["error"] = .string(error) }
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
                              altIcons: PROVIDER_ORDER.filter(icons.contains))
    }

    /** Writes it to the file at once (a reader never sees half of it), making the folder when needed */
    public func write(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try encoded.write(to: url, options: .atomic)
    }

    /** The snapshot in a file; nil when there is none, or it can't be read */
    public static func read(from url: URL) -> WidgetSnapshot? {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              let bytes = attributes[.size] as? NSNumber, bytes.intValue <= MAX_WIDGET_BYTES,
              let data = try? Data(contentsOf: url) else { return nil }
        return decode(data)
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
