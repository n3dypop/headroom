// The Overview's weekly series and events, for its Weekly usage and History cards: read from the server only while the Overview is
// shown and can be seen (and the series alone while a large widget is placed, for its chart), in live mode with a view, off the main
// thread (the view's read is not held up), on a schedule of their own
// like the view's (5 minutes after a read; longer after failures in a row), which outlives the window, so closing and opening it
// again never reads sooner. What was read (a few kilobytes) is kept for the settings it was read for, so the window opened again
// within the wait shows it. Before each request the read checks it is still wanted (the window open, the Overview shown and seen,
// the same settings); a read stopped there, a failed request or an answer that isn't one fails the whole read, which keeps what
// was shown and waits longer. A series is kept with the account boundary it was read under, so one read under another account is
// never drawn with the view.

import Foundation
import HeadroomKit

/** What was read: each provider's series with the boundary it was read under, and the events (the last 30; nil: not read, as for
 * the widget) */
private struct Read {
    var series: [(provider: String, boundary: String, points: [TrendPoint])]
    var events: Events?
}

/** Whether the Overview can take a read: the window's epoch (it moves on when the window closes) and whether the Overview is shown
 * and can be seen. Read on the reading queue too */
private final class Gate {
    private let lock = NSLock()
    private var epoch: UInt64 = 0
    private var seen = false

    var current: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return epoch
    }

    /** The Overview is shown and can be seen, in the window of this epoch */
    func open(_ at: UInt64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return seen && epoch == at
    }

    func set(seen now: Bool) {
        lock.lock()
        seen = now
        lock.unlock()
    }

    func close() {
        lock.lock()
        epoch += 1
        seen = false
        lock.unlock()
    }
}

/** The reads, one at a time */
private let queue = DispatchQueue(label: "Headroom weekly")
private let gate = Gate()

/** A server's own wait and whether a read of it is under way (moving to another server and back keeps them) */
private struct Wait {
    var schedule = Schedule()
    var busy = false
}

/** Used on the main thread only, but for the gate and what was read (under its lock: the settings let it go as they change) */
enum Weekly {
    private static var waits: [String: Wait] = [:]
    /** What was read, and the settings' generation it was read for (only the generation in use is kept). Under gotLock, which is
     * taken after the app's lock, never the other way */
    private static var got: (generation: UInt64, read: Read)?
    /** The settings' generation in use when they last changed: a read for older settings is never stored (under gotLock) */
    private static var settingsFloor: UInt64 = 0
    private static let gotLock = NSLock()

    private static func withGot<R>(_ f: (inout (generation: UInt64, read: Read)?) -> R) -> R {
        gotLock.lock()
        defer { gotLock.unlock() }
        return f(&got)
    }
    /** Told when a read is over */
    static var onRead: (() -> Void)?
    /** Told too, for the app's own use (the window's onRead goes when it closes) */
    static var onDone: (() -> Void)?

    /** Whether the Overview is shown and can be seen (a read under way stops before its next request when it is not) */
    static func setSeen(_ seen: Bool) {
        gate.set(seen: seen)
    }

    /** Reads when the schedule allows it and no read is under way. Live mode with a view only. For the widget (a large one is placed):
     * the series only, wanted while the settings stay, the Overview's events kept as they were */
    static func want(_ app: AppState, forWidget: Bool = false) {
        let job = app.with { s -> (UInt64, Settings, View)? in
            // Not for the values saved before the app started: once a read has brought a view
            guard s.mode == .live, s.cachedAt == nil, let view = s.view else { return nil }
            return (s.generation, s.settings, view)
        }
        guard let (generation, settings, view) = job else { return }
        // What was read for other settings is not shown again: it goes at once
        withGot { got in
            if let g = got, g.generation != generation { got = nil }
        }
        let base = settings.url
        // Under way, or not yet time (a wait holds for new settings on the same server too)
        var wait = waits[base] ?? Wait()
        if wait.busy || !wait.schedule.mayRead(monoMs()) { return }
        wait.busy = true
        waits[base] = wait
        let epoch = gate.current
        // Still wanted: the window open, the Overview shown and seen, and the settings the read started for
        let wanted = { (forWidget || gate.open(epoch)) && app.with { $0.mode == .live && $0.generation == generation } }
        queue.async {
            let result: Result<(JSON?, [(String, String, JSON)]), ReadError> = app.keep.read(settings)
                .map { Weekly.fetch(base, $0, view, wanted, events: !forWidget) } ?? .failure(.notSetUp)
            DispatchQueue.main.async {
                // The series' times are read here: reading them may use the time zone the screen's models set
                let read = result.flatMap { Weekly.check($0.0, $0.1) }
                var wait = Weekly.waits[base] ?? Wait()
                wait.busy = false
                let mono = monoMs()
                // Kept only for the settings still in use
                let current = app.with { $0.mode == .live ? $0.generation : nil }
                switch read {
                case .success(let read):
                    wait.schedule.succeeded(mono)
                    guard current == generation else { break }
                    // Never for settings changed since, nor over a read for newer settings
                    Weekly.withGot { got in
                        let newer = got.map { $0.generation > generation } ?? false
                        guard generation >= Weekly.settingsFloor && !newer else { return }
                        var next = read
                        // A read without the events keeps those read before for these settings
                        if next.events == nil, let g = got, g.generation == generation { next.events = g.read.events }
                        got = (generation, next)
                    }
                case .failure:
                    wait.schedule.failed(mono)
                }
                Weekly.waits[base] = wait
                Weekly.onRead?()
                Weekly.onDone?()
            }
        }
    }

    /** The events' answer, and the series' answers of the providers the details show that have a weekly limit and a known boundary
     * (one read under another account than the view's is left out). A failed request (the server busy, not reached, ...) fails the
     * read, so the wait grows; one that was no longer wanted, too */
    private static func fetch(_ base: String, _ token: String, _ view: View, _ wanted: () -> Bool, events withEvents: Bool)
        -> Result<(JSON?, [(String, String, JSON)]), ReadError> {
        if !wanted() { return .failure(.notSetUp) }
        var events: JSON?
        if withEvents {
            switch readEvents(base: base, token: token) {
            case .success(let body): events = body
            case .failure(let e): return .failure(e)
            }
        }
        var bodies: [(String, String, JSON)] = []
        for p in weeklyProviders(view) {
            guard let boundary = view.boundary(p) else { continue }
            if !wanted() { return .failure(.notSetUp) }
            switch readHistory(base: base, token: token, provider: p) {
            case .success(let body):
                // An answer without its boundary stamp isn't what the server sends; one under another account is left out
                if body["boundary"]?.string == nil { return .failure(.badBody) }
                if sameAccount(view, p, body) { bodies.append((p, boundary, body)) }
            case .failure(let e): return .failure(e)
            }
        }
        return .success((events, bodies))
    }

    /** The answers checked as the widget checks them: one that isn't what the server sends fails the whole read */
    private static func check(_ events: JSON?, _ bodies: [(String, String, JSON)]) -> Result<Read, ReadError> {
        var all: Events?
        if let events {
            guard var checked = sanitizeEvents(events) else { return .failure(.badBody) }
            // Only the last 30 are shown
            checked.events = Array(checked.events.suffix(30))
            all = checked
        }
        let now = Double(nowMs())
        var series: [(provider: String, boundary: String, points: [TrendPoint])] = []
        for (p, boundary, body) in bodies {
            guard let points = sanitizeHistory(body, provider: p, now: now) else { return .failure(.badBody) }
            series.append((p, boundary, points))
        }
        return .success(Read(series: series, events: all))
    }

    /** What was read for the settings in use: the series drawn with this view (same boundaries) and the events (nil: not read),
     * copied out of the lock (nothing is held while they are drawn) */
    static func shown(_ app: AppState, _ view: View) -> ([(String, [TrendPoint])], Events?) {
        let generation = app.with { $0.mode == .live ? $0.generation : nil }
        let kept = withGot { got -> (generation: UInt64, read: Read)? in
            // Read for other settings: let go
            if let g = got, g.generation != generation { got = nil }
            return got
        }
        guard let g = kept, g.generation == generation else { return ([], nil) }
        let series = g.read.series.filter { view.boundary($0.provider) == $0.boundary }.map { ($0.provider, $0.points) }
        return (series, g.read.events)
    }

    /** The settings changed (to `generation`): what was read for the old ones goes at once, and a read for them finishing later is
     * not stored (on any thread; called under the app's lock) */
    static func forget(_ generation: UInt64) {
        withGot { got in
            got = nil
            settingsFloor = Swift.max(settingsFloor, generation)
        }
    }

    /** The window closed: a read under way stops before its next request */
    static func close() {
        gate.close()
        onRead = nil
    }
}
