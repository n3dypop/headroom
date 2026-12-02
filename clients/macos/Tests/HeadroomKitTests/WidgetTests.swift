// The widget: the snapshot the app leaves for it (what it holds, and that it reads back as it was written), and the rows each
// home screen size draws, against the iPhone widget's own answers in clients/windows/tests/parity.json.

import Foundation
import XCTest
@testable import HeadroomKit

private func bodyOf(_ c: JSON) -> JSON {
    if let t = c["text"]?.string { return JSON.parse(t) ?? .null }
    return c["body"] ?? .null
}

/** What a layout draws, in words (for comparing two layouts) */
private func words(_ l: HomeLayout) -> String {
    var out = "\(l.size) \(l.arrangement) \(l.message ?? "") \(l.note ?? "") \(l.labelSize) \(l.smallSize) \(l.chartHeight)\n"
    for g in l.groups {
        out += "\(g.provider) \(g.message ?? "") \(g.fresh?.level ?? "-") \(g.freshText) \(g.extras)\n"
        for r in g.rows {
            out += "  \(r.id ?? "-") \(r.label) \(r.pct) \(r.time.map { "\($0.mark) \($0.timer ?? 0) \($0.text)" } ?? "") \(r.missingText) "
            out += "\(r.barPieces(width: 100, height: 8, color: "#000000").map { "\($0.x),\($0.w),\($0.alpha)" })\n"
        }
    }
    if let c = l.chart {
        out += "chart \(c.days) \(c.lines.map { "\($0.provider) \($0.lines.map { $0.map { "\($0.x),\($0.y)" } })" }) \(c.legend?.map(\.provider) ?? [])\n"
    }
    return out
}

/** A time line as the notch's card writes it ("↻ 2h 05m"), from the widget's */
private func timeText(_ t: HomeTime?, _ now: Double) -> String {
    guard let t else { return "" }
    let mark: String
    switch t.mark {
    case .warn: mark = "⚠"
    case .start: mark = "⧗"
    case .unknown: mark = "?"
    default: mark = "↻"
    }
    return "\(mark) \(t.timer.map { countdownText($0 - now) } ?? t.text)"
}

final class WidgetTests: XCTestCase {
    private let tz = TimeZone(identifier: "Asia/Tokyo")!

    /** Live, connected to a server with a token in its keychain item, the sample's view read */
    private func liveState(_ now: Double) -> State {
        var s = State()
        s.settings = Settings(url: "https://headroom.example.com", tokenSlot: 987_654_321_123)
        s.hasToken = true
        let body = demoBody(now)
        s.take(.success(sanitizeView(body)), now: Int64(now), mono: 1, body: body)
        return s
    }

    func testTheSnapshotReadsBackAsItWasWrittenAndHoldsNoToken() throws {
        let now = parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)
        var state = liveState(now)
        state.settings.prefs.setAltIcon("claude", true)
        let view = try XCTUnwrap(state.view)
        let series = demoSeries(view, now)
        let snapshot = try XCTUnwrap(WidgetSnapshot.of(state, series: series, previous: nil))
        XCTAssertEqual(snapshot.mode, .live)
        XCTAssertFalse(snapshot.stale)
        XCTAssertEqual(snapshot.altIcons, ["claude"])
        // Nothing of the server's address or its token's keychain item
        let text = try XCTUnwrap(String(data: snapshot.encoded, encoding: .utf8))
        for secret in ["987654321123", "headroom.example.com", "token", "slot", "https://"] {
            XCTAssertFalse(text.contains(secret), secret)
        }
        XCTAssertEqual(Set(try XCTUnwrap(JSON.parse(text)?.object).keys), ["version", "mode", "view", "read_at", "stale", "series", "alt_icons"])

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("headroom-widget-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let file = dir.appendingPathComponent(WIDGET_FILE)
        try snapshot.write(to: file)
        let read = try XCTUnwrap(WidgetSnapshot.read(from: file))
        XCTAssertEqual(read, snapshot)
        XCTAssertEqual(read.encoded, snapshot.encoded)

        // The widget draws from it what the app's own view gives, at later times too
        let readView = try XCTUnwrap(sanitizeView(try XCTUnwrap(read.view)))
        for later in [0.0, 7, 33, 61] {
            let at = now + later * 60_000
            let weekly = read.weekly(readView, now: at)
            XCTAssertEqual(weekly.map(\.0), series.map(\.0))
            for (a, b) in zip(weekly, series) { XCTAssertEqual(a.1, b.1.filter { $0.at >= at - TREND_HOURS * 3_600_000 }) }
            for size in HomeSize.allCases {
                let mine = homeLayout(view, size: size, width: 364, height: 382, now: at, tz: tz, series: series)
                let theirs = homeLayout(readView, size: size, width: 364, height: 382, now: at, tz: tz, series: weekly)
                XCTAssertEqual(words(mine), words(theirs), "\(size) at +\(later)m")
            }
        }
        XCTAssertNotNil(homeLayout(readView, size: .large, width: 364, height: 382, now: now, tz: tz, series: read.weekly(readView, now: now)).chart?.legend)
    }

    func testTheSnapshotSaysWhatTheAppShows() throws {
        let now = parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)
        var demo = State()
        demo.settings.demo = true
        XCTAssertEqual(WidgetSnapshot.of(demo, series: [], previous: nil), WidgetSnapshot(mode: .sample))
        XCTAssertEqual(WidgetSnapshot.of(State(), series: [], previous: nil), WidgetSnapshot(mode: .setup))

        let live = liveState(now)
        let shown = try XCTUnwrap(WidgetSnapshot.of(live, series: [], previous: nil))
        // A later read of the same values: the same drawing, nothing to write
        var again = live
        again.fetchedAt = Int64(now) + 300_000
        let next = try XCTUnwrap(WidgetSnapshot.of(again, series: [], previous: shown))
        XCTAssertNotEqual(next, shown)
        XCTAssertTrue(next.sameShown(as: shown))
        // A failed read: the last values, said to be so (with when they were read)
        again.error = ReadError.network.text
        let failed = try XCTUnwrap(WidgetSnapshot.of(again, series: [], previous: shown))
        XCTAssertTrue(failed.stale)
        XCTAssertFalse(failed.sameShown(as: shown))
        XCTAssertEqual(failed.readAt, now + 300_000)
        XCTAssertEqual(shown.quitting.stale, true)
        XCTAssertEqual(WidgetSnapshot(mode: .sample).quitting, WidgetSnapshot(mode: .sample))

        // Just started, nothing read yet: what the widget has stays; a failed read says it is the last values
        var started = State()
        started.settings = live.settings
        started.hasToken = true
        XCTAssertNil(WidgetSnapshot.of(started, series: [], previous: shown))
        started.error = ReadError.network.text
        let kept = try XCTUnwrap(WidgetSnapshot.of(started, series: [], previous: shown))
        XCTAssertEqual(kept.view, shown.view)
        XCTAssertTrue(kept.stale)
        // Nothing from before: the error
        XCTAssertEqual(WidgetSnapshot.of(started, series: [], previous: nil), WidgetSnapshot(mode: .live, error: ReadError.network.text))
        // Other settings since: nothing of the old ones
        started.generation = 1
        started.error = nil
        XCTAssertEqual(WidgetSnapshot.of(started, series: [], previous: shown), WidgetSnapshot(mode: .live))

        // A series read under another account isn't drawn with the view
        let view = try XCTUnwrap(live.view)
        var other = try XCTUnwrap(WidgetSnapshot.of(live, series: demoSeries(view, now), previous: nil))
        XCTAssertEqual(other.weekly(view, now: now).count, other.series.count)
        other.series = other.series.map { s in
            guard var o = s.object else { return s }
            o["boundary"] = .string("#other")
            return .object(o)
        }
        XCTAssertTrue(other.weekly(view, now: now).isEmpty)
    }

    func testTheWidgetGetsTheValuesSavedBeforeAndTheSampleChosen() throws {
        let now = parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)
        let body = demoBody(now - 30 * 60_000)
        let cache = try XCTUnwrap(readViewCache(Data(viewCacheJSON(savedAt: now - 30 * 60_000, origin: "https://headroom.example.com", body: body).text.utf8),
                                                origin: "https://headroom.example.com"))
        var s = State()
        s.settings = Settings(url: "https://headroom.example.com", tokenSlot: 1)
        s.hasToken = true
        s.showCached(cache)
        // At start, marked as the last values, of the time they were saved or the later one the widget had for them
        let shown = try XCTUnwrap(WidgetSnapshot.of(s, series: [], previous: WidgetSnapshot(mode: .live, view: widgetView(body), readAt: now)))
        XCTAssertTrue(shown.stale)
        XCTAssertEqual(shown.readAt, now, "the widget's file has a later time for the same values")
        XCTAssertEqual(try XCTUnwrap(WidgetSnapshot.of(s, series: [], previous: nil)).readAt, now - 30 * 60_000)
        let otherValues = WidgetSnapshot(mode: .live, view: widgetView(demoBody(now)), readAt: now)
        XCTAssertEqual(try XCTUnwrap(WidgetSnapshot.of(s, series: [], previous: otherValues)).readAt, now - 30 * 60_000)
        XCTAssertEqual(shown.view, widgetView(body))
        XCTAssertTrue(shown.cached(at: now))
        // A failed read: the same
        s.take(.failure(.network), now: Int64(now), mono: 1)
        XCTAssertEqual(WidgetSnapshot.of(s, series: [], previous: shown), shown)

        // The sample chosen, read back as written; a name the widget doesn't know is the default
        var demo = State()
        demo.settings.demo = true
        demo.settings.prefs.demoScenario = "offline"
        let sample = try XCTUnwrap(WidgetSnapshot.of(demo, series: [], previous: nil))
        XCTAssertEqual(sample.sample, "offline")
        XCTAssertEqual(WidgetSnapshot.decode(sample.encoded), sample)
        XCTAssertTrue(sample.change(from: WidgetSnapshot(mode: .sample), now: now) == (true, true))
        XCTAssertEqual(WidgetSnapshot.decode(Data(#"{"version":1,"mode":"sample","sample":"elsewhere"}"#.utf8))?.sample, DEFAULT_DEMO)
        XCTAssertEqual(WidgetSnapshot(mode: .live, sample: "offline").sample, DEFAULT_DEMO, "only the sample's")
    }

    func testOnlyASnapshotIsRead() {
        for text in ["", "[]", "{}", "{\"version\":2,\"mode\":\"live\"}", "{\"version\":1,\"mode\":\"other\"}", "not json"] {
            XCTAssertNil(WidgetSnapshot.decode(Data(text.utf8)), text)
        }
        XCTAssertNil(WidgetSnapshot.decode(Data(repeating: 0x20, count: MAX_WIDGET_BYTES + 1)))
        let s = WidgetSnapshot.decode(Data("{\"version\":1,\"mode\":\"sample\",\"view\":{\"a\":1},\"alt_icons\":[\"gemini\",\"x\",\"claude\"]}".utf8))
        XCTAssertEqual(s, WidgetSnapshot(mode: .sample, altIcons: ["claude", "gemini"]))
        XCTAssertEqual(isoTime(parseTimeForTest("2026-11-16T13:05:07.123Z", zone: tz)), "2026-11-16T13:05:07.123Z")
        XCTAssertEqual(JSON.parse(JSON.object(["a\"\\\n\u{1}": .array([.number(0.1), .number(1e21), .bool(true), .null])]).text),
                       JSON.object(["a\"\\\n\u{1}": .array([.number(0.1), .number(1e21), .bool(true), .null])]))
    }

    /** Each size's rows are the iPhone widget's: large every limit, medium and small the overall ones and those at 100%, small one
     * of the same length for every provider */
    func testEachSizeShowsTheWidgetsRows() throws {
        let f = try fixture()
        var checked = 0
        for v in try XCTUnwrap(f["views"]?.array) {
            let name = v["name"]?.string ?? "?"
            let view = try XCTUnwrap(sanitizeView(bodyOf(v)), name)
            for s in try XCTUnwrap(v["shown"]?.array) {
                let now = parseTimeForTest(s["now"]?.string, zone: tz)
                let at = "\(name) at \(s["now"]?.string ?? "?")"
                let cells = try XCTUnwrap(s["cells"]?.array)
                for size in HomeSize.allCases {
                    let groups = homeRows(view, size, now, tz)
                    XCTAssertEqual(groups.map(\.provider), cells.map { $0["provider"]?.string ?? "" }, at)
                    let many = groups.count >= 2
                    for (g, cell) in zip(groups, cells) {
                        XCTAssertEqual(g.message, cell["message"]?.string, "\(at) \(g.provider)")
                        let all = try XCTUnwrap(cell["rows"]?.array)
                        let p = view.provider(g.provider)
                        // The rows the size keeps of the large size's (the notch card's)
                        let expected: [JSON]
                        switch size {
                        case .large:
                            expected = all
                        case .medium, .small:
                            expected = all.filter { r in
                                guard let id = r["id"]?.string, let w = p?.window(id) else { return true }
                                return w.scope == nil || w.detailOnly || atDisplayTime(w, now, p).w.usedPercent >= 100
                            }
                        }
                        if size == .small && many {
                            XCTAssertLessThanOrEqual(g.rows.count, 1, at)
                            if let r = g.rows.first, !r.missing {
                                let id = try XCTUnwrap(r.id)
                                XCTAssertNil(p?.window(id)?.scope, at)
                                let cellRow = try XCTUnwrap(all.first { $0["id"]?.string == id }, at)
                                let value = r.pct.replacingOccurrences(of: "⚠\u{FE0E} ", with: "").replacingOccurrences(of: "↻ ", with: "")
                                XCTAssertEqual("\(value) left", cellRow["left"]?.string, at)
                            } else if let r = g.rows.first {
                                XCTAssertEqual(r.missingText, "Not available", at)
                            }
                            continue
                        }
                        XCTAssertEqual(g.rows.count, expected.count, "\(at) \(size) \(g.provider)")
                        for (r, e) in zip(g.rows, expected) {
                            let where_ = "\(at) \(size) \(g.provider) \(r.id ?? "missing")"
                            XCTAssertEqual(r.missing, e["missing"]?.bool, where_)
                            XCTAssertEqual(r.label, e["label"]?.string, where_)
                            if r.missing {
                                XCTAssertEqual(r.missingText, e["text"]?.string, where_)
                                continue
                            }
                            XCTAssertEqual(r.id, e["id"]?.string, where_)
                            if size == .small {
                                XCTAssertNil(r.time, where_)
                                continue
                            }
                            XCTAssertEqual("\(r.pct) left", e["left"]?.string, where_)
                            XCTAssertEqual(timeText(r.time, now), e["time"]?.string, where_)
                            let bar = try XCTUnwrap(r.bar, where_)
                            let pieces = try XCTUnwrap(e["pieces"])
                            XCTAssertEqual(bar.remaining, (pieces["solid"]?.number ?? .nan) + (pieces["projected"]?.number ?? .nan), accuracy: 1e-9, where_)
                            XCTAssertEqual(bar.projected, pieces["projected"]?.number ?? .nan, accuracy: 1e-12, where_)
                            XCTAssertEqual(bar.recent, pieces["recent"]?.number ?? .nan, accuracy: 1e-12, where_)
                            XCTAssertEqual(bar.faded, pieces["faded"]?.bool, where_)
                            checked += 1
                        }
                    }
                    // What a layout shows of them: some of them, in their order, within the size
                    for (w, h) in [(170.0, 170.0), (364, 170), (364, 382), (329, 155), (338, 354)] {
                        let l = homeLayout(view, size: size, width: w, height: h, now: now, tz: tz)
                        if l.message != nil { continue }
                        XCTAssertEqual(l.groups.map(\.provider), groups.map(\.provider), at)
                        for (a, b) in zip(l.groups, groups) {
                            var rest = b.rows.map(\.label)[...]
                            for r in a.rows {
                                guard let i = rest.firstIndex(of: r.label) else { XCTFail("\(at) \(size): \(r.label) out of order"); break }
                                rest = rest[(i + 1)...]
                            }
                            if !b.rows.isEmpty { XCTAssertFalse(a.rows.isEmpty, at) }
                        }
                    }
                }
            }
        }
        XCTAssertGreaterThan(checked, 100)
    }

    func testBarsAreTheWidgetsOwn() {
        // A thin first piece is as wide as the bar is high; gray never thinner than its rounding
        let pieces = barPieces(BarSegments(remaining: 0.03125, recent: 0.015625, projected: 0, faded: false), width: 64, height: 8, color: "#D97757")
        XCTAssertEqual(pieces.count, 2)
        XCTAssertEqual(pieces[0].w, 8)
        XCTAssertEqual(pieces[1].x, 8)
        XCTAssertEqual(pieces[1].w, 5)
        XCTAssertTrue(pieces[1].concaveLeft)
        XCTAssertEqual(pieces[1].leftCap, pieces[0].rightCap)
        let full = barPieces(BarSegments(remaining: 0.625, recent: 0.125, projected: 0.25, faded: true), width: 100, height: 8, color: "#D97757")
        XCTAssertEqual(full.map(\.w), [37.5, 25, 12.5])
        XCTAssertEqual(full.map(\.alpha), [0.35, 0.35 * 0.35, 0.35])
        XCTAssertEqual(barPieces(BarSegments(remaining: 0, recent: 0, projected: 0, faded: false), width: 100, height: 8, color: "#000000"), [])
        XCTAssertEqual(barShape(0, 10, 8, leftCap: 4, rightCap: 4, concaveLeft: false),
                       [.move(4, 0), .line(6, 0), .quad(10, 4, 10, 0), .quad(6, 8, 10, 8), .line(4, 8), .quad(0, 4, 0, 8), .quad(4, 0, 0, 0), .close])
        XCTAssertEqual(textWidth("5h limit", 10), (0.6 + 0.56 + 0.28 + 0.56 * 5) * 10, accuracy: 1e-9)
        XCTAssertEqual(timerWidth(3 * 3_600_000, 0, 10), (10 * 0.62 * 7 + 4).rounded(.up))
        XCTAssertEqual(iconSlot([nil, 1, 2]), 2.0.squareRoot(), accuracy: 1e-12)
        XCTAssertEqual(iconSlot([nil, nil, nil]), 1)
    }
}

extension WidgetTests {
    /** The snapshot keeps of a view only what the widget reads: the same drawing, none of what changes with every read */
    func testTheSnapshotKeepsWhatTheWidgetReadsOfAView() throws {
        let f = try fixture()
        var checked = 0
        for v in try XCTUnwrap(f["views"]?.array) {
            let name = v["name"]?.string ?? "?"
            let body = bodyOf(v)
            let kept = widgetView(body)
            let a = try XCTUnwrap(sanitizeView(body), name)
            let b = try XCTUnwrap(sanitizeView(kept), "\(name): the kept view is refused")
            XCTAssertEqual(a.dataVersion, b.dataVersion)
            for s in try XCTUnwrap(v["shown"]?.array) {
                let now = parseTimeForTest(s["now"]?.string, zone: tz)
                if let d = diff(toJSON(notchModel(a, now, tz).map(\.json)), toJSON(notchModel(b, now, tz).map(\.json)), name) { XCTFail(d) }
                for size in HomeSize.allCases {
                    XCTAssertEqual(words(homeLayout(a, size: size, width: 364, height: 382, now: now, tz: tz)),
                                   words(homeLayout(b, size: size, width: 364, height: 382, now: now, tz: tz)), "\(name) \(size)")
                }
                checked += 1
            }
        }
        XCTAssertGreaterThan(checked, 50)
        // What changes with every read is left out
        var body = try XCTUnwrap(demoBody(parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)).object)
        body["generated_at"] = .string("2026-11-18T09:30:01.000Z")
        body["summary"] = .string("x")
        body["pcs"] = .object(["desktop": .object(["received_minutes_ago": .number(3)])])
        var claude = try XCTUnwrap(body["claude"]?.object)
        var windows = try XCTUnwrap(claude["windows"]?.object)
        var five = try XCTUnwrap(windows["five_hour"]?.object)
        five["resets_in"] = .number(123)
        five["resets_at_local"] = .string("18:30")
        windows["five_hour"] = .object(five)
        claude["windows"] = .object(windows)
        body["claude"] = .object(claude)
        let text = widgetView(.object(body)).text
        for gone in ["generated_at", "summary", "pcs", "received_minutes_ago", "resets_in", "_local", "collector", "desktop", "laptop"] {
            XCTAssertFalse(text.contains(gone), gone)
        }
        XCTAssertTrue(text.contains("rate_pace") && text.contains("detail_only") && text.contains("boundaries"))
    }

    func testTheSnapshotIsWrittenWhenTheWidgetWouldDrawSomethingElse() throws {
        let now = parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)
        let minute = 60_000.0
        let live = liveState(now)
        let shown = try XCTUnwrap(WidgetSnapshot.of(live, series: [], previous: nil))
        XCTAssertTrue(shown.change(from: nil, now: now) == (true, true))
        // The same values read again: not written until the time in the file is 10 minutes old, then without drawing (the widget
        // still takes them as current), or at once when it may already say they are the last ones
        var again = live
        again.fetchedAt = Int64(now + 5 * minute)
        XCTAssertTrue(try XCTUnwrap(WidgetSnapshot.of(again, series: [], previous: shown)).change(from: shown, now: now + 5 * minute) == (false, false))
        again.fetchedAt = Int64(now + 10 * minute)
        XCTAssertTrue(try XCTUnwrap(WidgetSnapshot.of(again, series: [], previous: shown)).change(from: shown, now: now + 10 * minute) == (true, false))
        again.fetchedAt = Int64(now + 25 * minute)
        XCTAssertTrue(try XCTUnwrap(WidgetSnapshot.of(again, series: [], previous: shown)).change(from: shown, now: now + 25 * minute) == (true, true))
        // New values: drawn with the next reload; a failed read, another icon, the sample: at once
        var newer = live
        let body = demoBody(now + minute)
        newer.take(.success(sanitizeView(body)), now: Int64(now + minute), mono: 2, body: body)
        let next = try XCTUnwrap(WidgetSnapshot.of(newer, series: [], previous: shown))
        XCTAssertTrue(next.change(from: shown, now: now + minute) == (true, false))
        // Only the server's number for its data moved (a save with nothing else new): not written
        var renumbered = shown
        if case .object(var o)? = renumbered.view {
            o["data_version"] = .number((o["data_version"]?.number ?? 0) + 1)
            renumbered.view = .object(o)
        }
        XCTAssertNotEqual(renumbered.view, shown.view)
        XCTAssertTrue(renumbered.change(from: shown, now: now + 5 * minute) == (false, false))
        // A provider stopped (its access denied): at once
        var stopped = live
        var parts = try XCTUnwrap(demoBody(now + minute).object)
        var claude = try XCTUnwrap(parts["claude"]?.object)
        claude["error_code"] = .string("access_denied")
        parts["claude"] = .object(claude)
        stopped.take(.success(sanitizeView(.object(parts))), now: Int64(now + minute), mono: 2, body: .object(parts))
        XCTAssertTrue(try XCTUnwrap(WidgetSnapshot.of(stopped, series: [], previous: shown)).change(from: shown, now: now + minute) == (true, true))
        var failed = live
        failed.error = ReadError.network.text
        XCTAssertTrue(try XCTUnwrap(WidgetSnapshot.of(failed, series: [], previous: shown)).change(from: shown, now: now) == (true, true))
        var icons = live
        icons.settings.prefs.setAltIcon("codex", true)
        XCTAssertTrue(try XCTUnwrap(WidgetSnapshot.of(icons, series: [], previous: shown)).change(from: shown, now: now) == (true, true))
        XCTAssertTrue(WidgetSnapshot(mode: .sample).change(from: shown, now: now) == (true, true))

        // The widget says the values are the last ones after a failed read, or when the app hasn't read for 20 minutes
        XCTAssertFalse(shown.cached(at: now + 19 * minute))
        XCTAssertTrue(shown.cached(at: now + 21 * minute))
        XCTAssertTrue(shown.quitting.cached(at: now))
        XCTAssertFalse(WidgetSnapshot(mode: .sample).cached(at: now + 100 * minute))
        XCTAssertFalse(WidgetSnapshot(mode: .live, error: "x").cached(at: now + 100 * minute))
    }

    func testTheWeeklySeriesStayWhileTheyAreOfTheViewsAccount() throws {
        let now = parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)
        let live = liveState(now)
        let view = try XCTUnwrap(live.view)
        let read = try XCTUnwrap(WidgetSnapshot.of(live, series: demoSeries(view, now), previous: nil))
        XCTAssertEqual(read.series.compactMap { $0["provider"]?.string }, ["codex", "claude", "gemini"])
        // Started again, nothing read yet: the series before stay
        let kept = try XCTUnwrap(WidgetSnapshot.of(live, series: [], previous: read))
        XCTAssertEqual(kept.series, read.series)
        // One read again: it replaces its own, the others stay, in the providers' order
        let one = demoSeries(view, now + 60_000).filter { $0.0 == "claude" }
        let mixed = try XCTUnwrap(WidgetSnapshot.of(live, series: one, previous: read))
        XCTAssertEqual(mixed.series.compactMap { $0["provider"]?.string }, ["codex", "claude", "gemini"])
        XCTAssertEqual(mixed.series[0], read.series[0])
        // Another account (a new boundary): those before go
        var other = live
        var body = try XCTUnwrap(demoBody(now).object)
        body["boundaries"] = .object(["claude": .string("#1"), "codex": .string("#0"), "gemini": .string("#0")])
        body["data_version"] = .number(2)
        other.take(.success(sanitizeView(.object(body))), now: Int64(now), mono: 2, body: .object(body))
        let moved = try XCTUnwrap(WidgetSnapshot.of(other, series: [], previous: read))
        XCTAssertEqual(moved.series.compactMap { $0["provider"]?.string }, ["codex", "gemini"])
    }

    func testAMissingFileIsToldFromOneThatCantBeRead() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("headroom-widget-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let file = dir.appendingPathComponent(WIDGET_FILE)
        XCTAssertEqual(WidgetSnapshot.load(from: file), WidgetSnapshot.Loaded.none)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data("not a snapshot".utf8).write(to: file)
        XCTAssertEqual(WidgetSnapshot.load(from: file), .unreadable)
        try WidgetSnapshot(mode: .setup).write(to: file)
        XCTAssertEqual(WidgetSnapshot.load(from: file), .snapshot(WidgetSnapshot(mode: .setup)))
    }

    /** The widget's "est." mark asks for a value whose reset was estimated but hasn't passed, which no value is: never drawn, as on
     * the iPhone; a value past its reset says "↻ Reset" instead */
    func testAResetValueSaysReset() throws {
        let now = parseTimeForTest("2026-11-18T09:30:00.000Z", zone: tz)
        let view = try XCTUnwrap(sanitizeView(demoBody(now)))
        for size in [HomeSize.medium, .large] {
            let later = homeRows(view, size, now + 4 * 3_600_000, tz)
            let five = try XCTUnwrap(later.first { $0.provider == "claude" }?.rows.first { $0.id == "five_hour" })
            XCTAssertEqual(five.time, HomeTime(mark: .reset, timer: nil, text: "Reset"))
            XCTAssertEqual(five.partsText, "")
            XCTAssertEqual(five.pct, "100%")
        }
        let small = homeRows(view, .small, now + 4 * 3_600_000, tz)
        XCTAssertEqual(small.first { $0.provider == "claude" }?.rows.first?.pct, "↻ 100%")
    }

    /** A click on the widget opens the Overview: its link is the app's scheme, and only that link is taken */
    func testTheWidgetsLinkOpensTheOverview() {
        XCTAssertEqual(WidgetLink.overview.absoluteString, "headroom-desktop://overview")
        XCTAssertTrue(WidgetLink.isOverview(WidgetLink.overview))
        XCTAssertTrue(WidgetLink.isOverview(URL(string: "HEADROOM-DESKTOP://Overview")!))
        XCTAssertFalse(WidgetLink.isOverview(URL(string: "headroom-desktop://settings")!))
        XCTAssertFalse(WidgetLink.isOverview(URL(string: "https://overview")!))
    }
}
