// The Overview's weekly chart and history are the widget's: the charts, the series and events as taken, the history and the weeks'
// days in clients/windows/tests/parity.json are the widget's own answers, as the Windows client's tests check them too.

import Foundation
import XCTest
@testable import HeadroomKit

private func zoneOf(_ f: JSON) throws -> TimeZone {
    try XCTUnwrap(TimeZone(identifier: try XCTUnwrap(f["time_zone"]?.string)))
}

/** The chart's size in the widget's answers */
private func chartSize(_ f: JSON) throws -> (Double, Double) {
    (try XCTUnwrap(f["chart_size"]?["width"]?.number), try XCTUnwrap(f["chart_size"]?["height"]?.number))
}

/** The series a case's chart takes: each provider's, as the widget takes it for its weekly limit */
private func seriesOf(_ c: JSON, _ now: Double) -> [(String, [TrendPoint])] {
    PROVIDER_ORDER.compactMap { p -> (String, [TrendPoint])? in
        guard let b = c["series"]?[p] else { return nil }
        return sanitizeHistory(b, provider: p, now: now).map { (p, $0) }
    }
}

final class WeekTests: XCTestCase {
    func testTheChartIsTheWidgets() throws {
        let f = try fixture()
        let tz = try zoneOf(f)
        let (w, h) = try chartSize(f)
        let charts = try XCTUnwrap(f["charts"]?.array)
        XCTAssertGreaterThan(charts.count, 20)
        for c in charts {
            let now = parseTimeForTest(c["now"]?.string, zone: tz)
            let view = try XCTUnwrap(sanitizeView(c["body"] ?? .null))
            let chart = chartModel(view, seriesOf(c, now), now, tz, width: w, height: h)
            let at = "\(c["name"]?.string ?? "?") at \(c["now"]?.string ?? "?")"
            if let d = diff(toJSON(chart.map { $0.json as Any } ?? NSNull()), c["chart"] ?? .null, at) { XCTFail(d) }
        }
    }

    func testTheSeriesAreTakenAsTheWidgetTakesThem() throws {
        let f = try fixture()
        let tz = try zoneOf(f)
        let now = parseTimeForTest(f["views"]?.array?.first?["shown"]?.array?.first?["now"]?.string, zone: tz)
        for c in try XCTUnwrap(f["histories"]?.array) {
            let got = sanitizeHistory(c["body"] ?? .null, provider: "claude", now: now)
            let json: Any = got.map { list in list.map { $0.json } as Any } ?? NSNull()
            if let d = diff(toJSON(json), c["points"] ?? .null, c["name"]?.string ?? "?") { XCTFail(d) }
        }
    }

    func testTheEventsAndTheHistoryAreTheWidgets() throws {
        let f = try fixture()
        let tz = try zoneOf(f)
        let now = parseTimeForTest(f["views"]?.array?.first?["shown"]?.array?.first?["now"]?.string, zone: tz)
        for c in try XCTUnwrap(f["events"]?.array) {
            let name = c["name"]?.string ?? "?"
            let got = sanitizeEvents(c["body"] ?? .null)
            if let d = diff(toJSON(got.map { $0.json as Any } ?? NSNull()), c["events"] ?? .null, "\(name): events") { XCTFail(d) }
            let history: Any = got.map { historyModel($0.events, provider: c["provider"]?.string, now, tz).map(\.json) as Any } ?? NSNull()
            if let d = diff(toJSON(history), c["history"] ?? .null, "\(name): history") { XCTFail(d) }
        }
    }

    func testTheWeeksDaysAreTheWidgets() throws {
        for z in try XCTUnwrap(fixture()["weeks"]?.array) {
            let tz = try XCTUnwrap(TimeZone(identifier: try XCTUnwrap(z["zone"]?.string)))
            for w in try XCTUnwrap(z["weeks"]?.array) {
                let days = weekDays(parseTimeForTest(w["now"]?.string, zone: tz), tz)
                let want = try XCTUnwrap(w["days"]?.array).compactMap(\.number)
                XCTAssertEqual(days, want, "\(tz.identifier) \(w["now"]?.string ?? "?")")
            }
        }
    }

    func testEverySampleHasTheWidgetsSeries() throws {
        let f = try fixture()
        let tz = try zoneOf(f)
        let (w, h) = try chartSize(f)
        for scenario in DEMO_SCENARIOS {
            let name = "demo \(scenario.name)"
            let charts = try XCTUnwrap(f["charts"]?.array).filter { $0["name"]?.string == name }
            XCTAssertEqual(charts.count, 2, name)
            for c in charts {
                let now = parseTimeForTest(c["now"]?.string, zone: tz)
                let view = try XCTUnwrap(sanitizeView(demoBody(now, scenario.name)), name)
                let chart = chartModel(view, demoSeries(view, now, scenario.name), now, tz, width: w, height: h)
                let at = "\(name) at \(c["now"]?.string ?? "?")"
                if let d = diff(toJSON(chart.map { $0.json as Any } ?? NSNull()), c["chart"] ?? .null, at) { XCTFail(d) }
            }
        }
    }

    func testSmallHelpers() throws {
        XCTAssertTrue(isStamp("") && isStamp("#0") && isStamp("2026-11-16T13:05:00.000Z#12"))
        XCTAssertFalse(isStamp("2026") || isStamp("x#1") || isStamp("#") || isStamp("#1a") || isStamp("#" + String(repeating: "1", count: 16)))
        // A series is drawn only with a view read under the same account
        let view = try XCTUnwrap(sanitizeView(demoBody(1_794_800_000_000)))
        XCTAssertEqual(view.boundary("claude"), "#0")
        XCTAssertTrue(sameAccount(view, "claude", .object(["boundary": .string("#0")])))
        XCTAssertFalse(sameAccount(view, "claude", .object(["boundary": .string("#1")])))
        XCTAssertFalse(sameAccount(view, "claude", .object([:])))
        XCTAssertEqual(weeklyProviders(view), ["codex", "claude", "gemini"])
        XCTAssertEqual(historyURL("https://h.example", "claude"), "https://h.example/v2/history?provider=claude&window=seven_day&hours=170")
        XCTAssertEqual(eventsURL("https://h.example"), "https://h.example/v2/events?after=0")
        XCTAssertEqual(eventsURL("https://h.example", after: 42), "https://h.example/v2/events?after=42")
        XCTAssertEqual(viewURL("https://h.example", "Asia/Tokyo"), "https://h.example/v2/view?tz=Asia%2FTokyo")
        // A malformed boundary leaves the view without them
        var body = demoBody(1_794_800_000_000)
        if case .object(var o) = body {
            o["boundaries"] = .object(["claude": .string("#0"), "codex": .number(1)])
            body = .object(o)
        }
        XCTAssertNil(try XCTUnwrap(sanitizeView(body)).boundary("claude"))
    }
}
