// The Overview's weekly series and events, for its Weekly usage and History cards: read from the server only while the Overview is
// shown and can be seen, in live mode with a view, off the main thread (the view's read is not held up), on a schedule of their own
// like the view's (5 minutes after a read; longer after failures in a row), which outlives the window, so closing and opening it
// again never reads sooner. What was read (a few kilobytes) is kept for the settings it was read for, so the window opened again
// within the wait shows it; a read under way when the window closes stops before its next request. A series is kept with the
// account boundary it was read under, so one read under another account is never drawn with the view.

import Foundation
import HeadroomKit

/** What was read: each provider's series with the boundary it was read under, and the events (nil: they couldn't be read) */
private struct Read {
    var series: [(provider: String, boundary: String, points: [TrendPoint])]
    var events: Events?
}

/** Moves on when the window closes: a read under way stops before its next request (read on the reading queue too) */
private final class Epoch {
    private let lock = NSLock()
    private var value: UInt64 = 0

    var current: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return value
    }

    func next() {
        lock.lock()
        value += 1
        lock.unlock()
    }
}

/** The reads, one at a time */
private let queue = DispatchQueue(label: "Headroom weekly")
private let open = Epoch()

/** A server's own wait and whether a read of it is under way (moving to another server and back keeps them) */
private struct Wait {
    var schedule = Schedule()
    var busy = false
}

/** Used on the main thread only, but for the epoch and what was read (under its lock: the settings let it go as they change) */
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

    /** Reads when the schedule allows it and no read is under way. Live mode with a view only */
    static func want(_ app: AppState) {
        let job = app.with { s -> (UInt64, Settings, View)? in
            guard s.mode == .live, let view = s.view else { return nil }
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
        let epoch = open.current
        queue.async {
            let result: Result<(Events?, [(String, String, JSON)]), ReadError> = app.keep.read(settings)
                .map { Weekly.fetch(base, $0, view, epoch) } ?? .failure(.notSetUp)
            DispatchQueue.main.async {
                var wait = Weekly.waits[base] ?? Wait()
                wait.busy = false
                let mono = monoMs()
                // Kept only for the settings still in use
                let current = app.with { $0.mode == .live ? $0.generation : nil }
                switch result {
                case .success(let (events, bodies)):
                    wait.schedule.succeeded(mono)
                    guard current == generation else { break }
                    // The series' times are read here: reading them may use the time zone the screen's models set
                    let now = Double(nowMs())
                    var series: [(provider: String, boundary: String, points: [TrendPoint])] = []
                    for (p, boundary, body) in bodies {
                        if let points = sanitizeHistory(body, provider: p, now: now) { series.append((p, boundary, points)) }
                    }
                    let read = Read(series: series, events: events)
                    // Never for settings changed since, nor over a read for newer settings
                    Weekly.withGot { got in
                        let newer = got.map { $0.generation > generation } ?? false
                        if generation >= Weekly.settingsFloor && !newer { got = (generation, read) }
                    }
                case .failure:
                    wait.schedule.failed(mono)
                }
                Weekly.waits[base] = wait
                Weekly.onRead?()
            }
        }
    }

    /** The events, and the series' answers of the providers the details show that have a weekly limit and a known boundary. A
     * failed request (the server busy, not reached, ...) fails the read, so the wait grows; one that the window's closing stopped,
     * too */
    private static func fetch(_ base: String, _ token: String, _ view: View, _ epoch: UInt64)
        -> Result<(Events?, [(String, String, JSON)]), ReadError> {
        if open.current != epoch { return .failure(.notSetUp) }
        let events: Events?
        switch readEvents(base: base, token: token) {
        case .success(let body):
            // Only the last 30 are shown
            events = sanitizeEvents(body).map { all -> Events in
                var last = all
                last.events = Array(all.events.suffix(30))
                return last
            }
        case .failure(let e): return .failure(e)
        }
        var bodies: [(String, String, JSON)] = []
        for p in weeklyProviders(view) {
            guard let boundary = view.boundary(p) else { continue }
            if open.current != epoch { return .failure(.notSetUp) }
            switch readHistory(base: base, token: token, provider: p) {
            case .success(let body):
                // Read under another account than the view's: not drawn with it
                if sameAccount(view, p, body) { bodies.append((p, boundary, body)) }
            case .failure(let e): return .failure(e)
            }
        }
        return .success((events, bodies))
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
        open.next()
        onRead = nil
    }
}
