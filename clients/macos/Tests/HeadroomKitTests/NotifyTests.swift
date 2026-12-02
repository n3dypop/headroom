// The notifications are the widget's: the time reminders it plans, the alerts it tells from events (and their notifications) and the
// account marks in clients/windows/tests/parity.json are its own answers, as the Windows client's tests check them too. Then what
// the app keeps between reads (NotifyState).

import Foundation
import XCTest
@testable import HeadroomKit

private func zoneOf(_ f: JSON) throws -> TimeZone {
    try XCTUnwrap(TimeZone(identifier: try XCTUnwrap(f["time_zone"]?.string)))
}

private func numbers(_ v: JSON?) -> [Double] {
    (v?.array ?? []).compactMap(\.number)
}

private func strings(_ v: JSON?) -> [String] {
    (v?.array ?? []).compactMap(\.string)
}

/** A case's opts as selectAlerts takes them (its lists as sets) */
private func optionsOf(_ o: JSON?) -> AlertOptions {
    var opts = AlertOptions()
    opts.told = Told(json: o?["told"])
    opts.reminders = (o?["reminders"]?.array ?? []).compactMap(ReminderRecord.init(json:))
    opts.times = o?["times"]?.bool ?? true
    opts.pending = o?["pending"]?.isNull == true ? nil : Set(strings(o?["pending"]))
    opts.delivered = Set(numbers(o?["delivered"]))
    opts.deliveredIds = Set(strings(o?["deliveredIds"]))
    return opts
}

/** A view at a time, with a limit forecast to run out (Claude's 5-hour limit) and one at its limit (Codex's weekly) */
private func sampleView(_ now: Double) throws -> View {
    try XCTUnwrap(sanitizeView(demoBody(now)))
}

private func event(_ seq: Double, _ kind: String, at: Double, provider: String? = "claude", window: String? = "five_hour", resets: Double? = nil,
                   boundary: String? = "#0") -> Event {
    let iso = { (ms: Double) in ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: ms / 1000)) }
    return Event(seq: seq, createdAt: iso(at), kind: kind, provider: provider, windowId: window, label: window, scope: nil,
                 cycle: resets.map(iso), threshold: nil, usedPercent: nil, etaMinutes: nil, resetsAt: resets.map(iso), blocked: nil,
                 errorCode: nil, confirmed: true, lastReceivedAt: nil, boundary: boundary)
}

final class NotifyTests: XCTestCase {
    func testTheRemindersAreTheWidgets() throws {
        let f = try fixture()
        let tz = try zoneOf(f)
        let cases = try XCTUnwrap(f["reminders"]?.array)
        XCTAssertGreaterThan(cases.count, 10)
        var planned = 0
        for c in cases {
            let now = parseTimeForTest(c["now"]?.string, zone: tz)
            let view = try XCTUnwrap(sanitizeView(c["body"] ?? .null))
            let got = reminderPlan(view, now, tz)
            planned += got.count
            let at = "\(c["name"]?.string ?? "?") at \(c["now"]?.string ?? "?")"
            if let d = diff(.array(got.map(\.json)), c["reminders"] ?? .null, at) { XCTFail(d) }
        }
        XCTAssertGreaterThan(planned, 0)
    }

    func testTheAlertsAreTheWidgets() throws {
        let f = try fixture()
        let tz = try zoneOf(f)
        let cases = try XCTUnwrap(f["alerts"]?.array)
        XCTAssertGreaterThan(cases.count, 5)
        for c in cases {
            let name = c["name"]?.string ?? "?"
            let now = parseTimeForTest(c["now"]?.string, zone: tz)
            let view = try XCTUnwrap(sanitizeView(c["body"] ?? .null), name)
            let events = try XCTUnwrap(sanitizeEvents(c["events"] ?? .null), name).events
            let result = selectAlerts(events, view, now, tz, optionsOf(c["opts"]))
            if let d = diff(result.json, c["result"] ?? .null, "\(name): result") { XCTFail(d) }
            let notes = alertNotifications(result.alerts).map(\.json)
            if let d = diff(.array(notes), c["notifications"] ?? .null, "\(name): notifications") { XCTFail(d) }
        }
    }

    func testTheAccountMarksAreTheWidgets() throws {
        let marks = try XCTUnwrap(fixture()["account_marks"]?.array)
        XCTAssertEqual(marks.count, 4)
        for m in marks {
            XCTAssertEqual(accountMark(m["boundary"]?.string), m["mark"]?.string, "\(String(describing: m["boundary"]))")
        }
    }

    func testIdentifiers() {
        let item = PlannedReminder(kind: "back", provider: "claude", windowId: "five_hour", cycle: 1_794_834_000_000, fireAt: 1_794_834_000_000,
                                   boundary: "#0", title: "Claude · 5h limit", body: "↻ Reset · usable again")
        let id = reminderId(generationMark(0), item, op: "0123abcd")
        XCTAssertEqual(id, "headroom.0000000000000000.back.claude.all.29913900.07c8788668f88a0c.0123abcd")
        XCTAssertTrue(marksAccount(id))
        XCTAssertFalse(marksAccount("headroom.0000000000000000.back.claude.all.29913900.0123abcd"), "an earlier version's")
        XCTAssertEqual(generationMark(255), "00000000000000ff")
        XCTAssertEqual(randomMark().count, 8)
        var runout = item
        runout.kind = "runout"
        XCTAssertTrue(reminderId("ab", runout, op: "x").hasPrefix("headroom.ab.runout.claude.five_hour.29913900."))
    }

    func testTheFirstReadOnlySetsTheCursor() throws {
        let tz = TimeZone(identifier: "UTC")!
        let now = 1_794_834_300_000.0
        let view = try sampleView(now)
        var s = NotifyState(key: "https://a.example#1")
        let limit = event(3, "limit", at: now - 10 * 60_000, resets: now + 60 * 60_000)
        XCTAssertEqual(s.take(Events(lastSeq: 3, oldestSeq: 1, events: [limit]), view: view, now: now, tz: tz, times: true), [])
        XCTAssertEqual(s.cursor, 3)
        // Past the cursor: told once, then never again
        let next = event(4, "limit", at: now - 5 * 60_000, provider: "codex", window: "seven_day", resets: now + 600 * 60_000)
        let told = s.take(Events(lastSeq: 4, oldestSeq: 1, events: [limit, next]), view: view, now: now, tz: tz, times: true)
        XCTAssertEqual(told.map(\.title), ["Codex · Weekly limit"])
        XCTAssertEqual(told.first?.alerts.map(\.seq), [4])
        XCTAssertEqual(s.cursor, 4)
        XCTAssertEqual(s.delivered, [4])
        XCTAssertEqual(s.told.limits.count, 1)
        s.cursor = 3
        XCTAssertEqual(s.take(Events(lastSeq: 4, oldestSeq: 1, events: [limit, next]), view: view, now: now, tz: tz, times: true), [],
                       "an event shown is not shown again")
        // Turned off: the cursor is forgotten, so turning on again starts from then
        s.stopAlerts()
        XCTAssertNil(s.cursor)
        // Read back from the file as it was written
        XCTAssertEqual(NotifyState(json: JSON.parse(try JSONSerialization.data(withJSONObject: s.json.foundation))), s)
        XCTAssertEqual(NotifyState(json: .string("x")), NotifyState())
    }

    func testAResetWaitsForItsReminder() throws {
        let tz = TimeZone(identifier: "UTC")!
        let now = 1_794_834_300_000.0
        let reset = now - 60_000
        // A view where the limit has reset (nothing at 100%)
        var body = demoBody(now)
        if case .object(var o) = body { o["claude"] = .null; o["codex"] = .null; body = .object(o) }
        let view = try XCTUnwrap(sanitizeView(body))
        var s = NotifyState(key: "k")
        s.cursor = 0
        let item = PlannedReminder(kind: "back", provider: "claude", windowId: "five_hour", cycle: reset, fireAt: reset, boundary: "#0",
                                   title: "Claude · 5h limit", body: "↻ Reset · usable again")
        s.plan([item], now: now - 120_000, gen: generationMark(1), op: { "0123abcd" })
        s.told = Told(limits: [ToldMark(list: "limits", key: "claude.five_hour.\(ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: reset / 1000)))",
                                        at: now - 3_600_000, eventAt: now - 3_600_000, boundary: "#0", until: now + NOTIFY_KEEP_MS)])
        let ev = event(5, "reset", at: now - 30_000, resets: reset)
        // Planned and due, not fired yet: held, and the cursor stays before it
        XCTAssertEqual(s.take(Events(lastSeq: 9, oldestSeq: 1, events: [ev]), view: view, now: now, tz: tz, times: true), [])
        XCTAssertEqual(s.cursor, 4)
        // Fired: the reminder said it, so the reset isn't told
        XCTAssertEqual(s.fireDue(now: now).map(\.id), [s.reminders[0].id])
        XCTAssertEqual(s.fireDue(now: now), [], "a reminder fires once")
        XCTAssertEqual(s.take(Events(lastSeq: 9, oldestSeq: 1, events: [ev]), view: view, now: now, tz: tz, times: true), [])
        XCTAssertEqual(s.cursor, 9)
        // Without its reminder, the reset is told
        var t = NotifyState(key: "k")
        t.cursor = 0
        t.told = s.told
        let told = t.take(Events(lastSeq: 9, oldestSeq: 1, events: [ev]), view: view, now: now, tz: tz, times: true)
        XCTAssertEqual(told.map(\.body), ["↻ Reset · usable again"])
    }

    func testRemindersKeepTheirIdentifierAndFireOnce() {
        let now = 1_794_834_300_000.0
        var s = NotifyState(key: "k")
        var item = PlannedReminder(kind: "runout", provider: "claude", windowId: "five_hour", cycle: now + 3_600_000, fireAt: now + 600_000,
                                   boundary: "#0", title: "Claude · 5h limit", body: "⚠︎ ~15 min left (runs out 23:04)")
        var ops = ["aaaaaaaa", "bbbbbbbb", "cccccccc"].makeIterator()
        let op = { ops.next() ?? "dddddddd" }
        s.plan([item], now: now, gen: generationMark(2), op: op)
        let id = s.reminders[0].id
        XCTAssertEqual(s.nextFireAt, now + 600_000)
        // The same reminder, its reset jittered and its time moved: the same identifier, the new time
        item.cycle += 120_000
        item.fireAt = now + 300_000
        s.plan([item], now: now, gen: generationMark(2), op: op)
        XCTAssertEqual(s.reminders.map(\.id), [id])
        XCTAssertEqual(s.nextFireAt, now + 300_000)
        XCTAssertEqual(s.fireDue(now: now + 299_000), [])
        XCTAssertEqual(s.fireDue(now: now + 300_000).map(\.id), [id])
        XCTAssertNil(s.nextFireAt)
        // Planned again in its cycle: never fired twice
        item.fireAt = now + 400_000
        s.plan([item], now: now + 400_000, gen: generationMark(2), op: op)
        XCTAssertEqual(s.reminders.map(\.id), [id])
        XCTAssertEqual(s.fireDue(now: now + 500_000), [])
        // Another cycle is a reminder of its own
        var later = item
        later.cycle += 5 * 3_600_000
        later.fireAt = now + 5 * 3_600_000
        s.plan([later], now: now + 400_000, gen: generationMark(2), op: op)
        XCTAssertEqual(s.reminders.count, 2)
        XCTAssertEqual(s.planned.count, 1)
        // No longer planned: the planned one goes, the fired one stays as a record
        s.plan([], now: now + 400_000, gen: generationMark(2), op: op)
        XCTAssertEqual(s.reminders.map(\.id), [id])
        // Another account's reminder (its stamp) is its own
        var other = item
        other.boundary = "2026-11-16T13:05:00.000Z#12"
        s.plan([other], now: now + 400_000, gen: generationMark(2), op: op)
        XCTAssertEqual(s.planned.count, 1)
        XCTAssertNotEqual(s.planned[0].id, id)
        // Time reminders off: the planned ones go, the fired stay
        s.dropPlanned(now: now + 400_000)
        XCTAssertEqual(s.reminders.map(\.id), [id])
        // Forgotten once kept long enough
        s.plan([], now: now + 300_000 + NOTIFY_KEEP_MS + 1, gen: generationMark(2), op: op)
        XCTAssertEqual(s.reminders, [])
    }

    func testAReminderJustDueIsShownThoughNoLongerPlanned() {
        let reset = 1_794_834_000_000.0
        var s = NotifyState(key: "k")
        let back = PlannedReminder(kind: "back", provider: "claude", windowId: "five_hour", cycle: reset, fireAt: reset, boundary: "#0",
                                   title: "Claude · 5h limit", body: "↻ Reset · usable again")
        s.plan([back], now: reset - 60_000, gen: generationMark(3), op: { "0123abcd" })
        // Read right after its reset (the plan no longer has it): kept, and shown once
        s.plan([], now: reset + 5_000, gen: generationMark(3))
        XCTAssertEqual(s.fireDue(now: reset + 5_000).map(\.body), ["↻ Reset · usable again"])
        // Another account's (the provider switched since): not shown
        var other = NotifyState(key: "k")
        other.plan([back], now: reset - 60_000, gen: generationMark(3))
        other.plan([], now: reset + 5_000, gen: generationMark(3), switched: { $0.boundary == "#0" })
        XCTAssertEqual(other.fireDue(now: reset + 5_000), [])
        // Past REMINDER_WAIT_MS it goes unshown
        var late = NotifyState(key: "k")
        late.plan([back], now: reset - 60_000, gen: generationMark(3))
        late.plan([], now: reset + 11 * 60_000, gen: generationMark(3))
        XCTAssertEqual(late.reminders, [])
    }

    func testAReminderLongOverdueGoesUnshown() {
        let t = 1_794_834_300_000.0
        let runout = PlannedReminder(kind: "runout", provider: "claude", windowId: "five_hour", cycle: t + 3_600_000, fireAt: t, boundary: "#0",
                                     title: "Claude · 5h limit", body: "⚠︎ ~15 min left (runs out 23:15)")
        var s = NotifyState(key: "k")
        s.plan([runout], now: t - 1000, gen: generationMark(4))
        // Asleep through it (the timer, or no view yet): not shown, and not recorded as fired
        XCTAssertEqual(s.fireDue(now: t + 11 * 60_000), [])
        XCTAssertEqual(s.reminders, [])
        // Within REMINDER_WAIT_MS it is shown
        var due = NotifyState(key: "k")
        due.plan([runout], now: t - 1000, gen: generationMark(4))
        XCTAssertEqual(due.fireDue(now: t + 10 * 60_000).count, 1)
        // Long past its time and planned again from the same view (a timer after the Mac slept): not shown; from a new view: now
        var slept = NotifyState(key: "k")
        slept.plan([runout], now: t - 1000, gen: generationMark(4))
        var again = runout
        again.fireAt = t + 12 * 60_000
        slept.plan([again], now: t + 12 * 60_000, gen: generationMark(4), fresh: false)
        XCTAssertEqual(slept.fireDue(now: t + 12 * 60_000), [])
        XCTAssertEqual(slept.nextFireAt, nil)
        // Held: a later plan from the same view doesn't take it for a new one; a new view still planning it shows it
        var later = runout
        later.fireAt = t + 20 * 60_000
        slept.plan([later], now: t + 20 * 60_000, gen: generationMark(4), fresh: false)
        XCTAssertEqual(slept.fireDue(now: t + 20 * 60_000), [])
        XCTAssertEqual(slept.reminders.map(\.held), [true])
        XCTAssertEqual(NotifyState(json: slept.json).reminders.map(\.held), [true])
        slept.plan([later], now: t + 21 * 60_000, gen: generationMark(4), fresh: true)
        XCTAssertEqual(slept.fireDue(now: t + 21 * 60_000).count, 1)
        var woke = NotifyState(key: "k")
        woke.plan([runout], now: t - 1000, gen: generationMark(4))
        woke.plan([again], now: t + 12 * 60_000, gen: generationMark(4), fresh: true)
        XCTAssertEqual(woke.fireDue(now: t + 12 * 60_000).count, 1)
        // Due while the app wasn't running: held for the first view, which shows it if it still plans it
        var restarted = NotifyState(key: "k")
        restarted.plan([runout], now: t - 120_000, gen: generationMark(4))
        restarted.holdDue(now: t + 8 * 60_000)
        XCTAssertEqual(restarted.fireDue(now: t + 8 * 60_000), [])
        XCTAssertEqual(restarted.nextFireAt, nil)
        var first = runout
        first.fireAt = t + 9 * 60_000
        restarted.plan([first], now: t + 9 * 60_000, gen: generationMark(4), fresh: true)
        XCTAssertEqual(restarted.fireDue(now: t + 9 * 60_000).count, 1)
        // A reset reminder due while the app wasn't running, gone from the first view's plan (the limit is back): shown then
        let back = PlannedReminder(kind: "back", provider: "claude", windowId: "five_hour", cycle: t, fireAt: t, boundary: "#0",
                                   title: "Claude · 5h limit", body: "Back")
        var reset = NotifyState(key: "k")
        reset.plan([back], now: t - 120_000, gen: generationMark(4))
        reset.holdDue(now: t + 8 * 60_000)
        XCTAssertEqual(reset.fireDue(now: t + 8 * 60_000), [])
        reset.plan([], now: t + 9 * 60_000, gen: generationMark(4), fresh: true)
        XCTAssertEqual(reset.fireDue(now: t + 9 * 60_000).count, 1)
        // A run-out reminder the plan dropped goes, even just due (its forecast eased)
        var eased = NotifyState(key: "k")
        eased.plan([runout], now: t - 1000, gen: generationMark(4))
        eased.plan([], now: t + 1000, gen: generationMark(4))
        XCTAssertEqual(eased.reminders, [])
        // Without a view (no plan), those to come stay as they are
        var waiting = NotifyState(key: "k")
        waiting.plan([runout], now: t - 1000, gen: generationMark(4))
        waiting.prune(now: t - 500)
        XCTAssertEqual(waiting.planned.count, 1)
        XCTAssertEqual(waiting.fireDue(now: t - 500), [])
    }

    func testANewTokenKeepsWhatWasShownAndAnotherServerStartsAfresh() {
        let t = 1_794_834_300_000.0
        let a1 = NotifyState.key(url: "https://a.example", tokenSlot: 1)
        let a2 = NotifyState.key(url: "https://a.example", tokenSlot: 2)
        var s = NotifyState(key: a1)
        s.cursor = 40
        s.delivered = [39, 40]
        s.told = Told(limits: [ToldMark(list: "limits", key: "claude.five_hour.x", at: t, eventAt: t, boundary: "#0", until: t + NOTIFY_KEEP_MS)])
        s.reminders = [
            ReminderRecord(id: "fired", kind: "back", provider: "claude", windowId: "five_hour", cycle: t, fireAt: t, boundary: "#0", fired: true),
            ReminderRecord(id: "planned", kind: "runout", provider: "codex", windowId: "seven_day", cycle: t + 9e6, fireAt: t + 1e6, boundary: "#0"),
        ]
        let mark = s.mark
        s.use(a1)
        XCTAssertEqual(s.cursor, 40, "the same settings stay as they are")
        s.use(a2)
        XCTAssertNil(s.cursor)
        XCTAssertEqual(s.reminders.map(\.id), ["fired"])
        XCTAssertEqual(s.told.limits.count, 1)
        XCTAssertEqual(s.delivered, [39, 40])
        XCTAssertEqual(s.mark, mark, "the same server's notifications")
        s.use(NotifyState.key(url: "https://b.example", tokenSlot: 2))
        XCTAssertEqual(s, NotifyState(key: "https://b.example#2"))
        XCTAssertNotEqual(s.mark, mark)
    }

    func testACursorBeyondAnEventNumberIsNotRead() {
        XCTAssertNil(NotifyState(json: JSON.parse(#"{"key":"k","cursor":1e30}"#)).cursor)
        XCTAssertNil(NotifyState(json: JSON.parse(#"{"key":"k","cursor":-1}"#)).cursor)
        XCTAssertNil(NotifyState(json: JSON.parse(#"{"key":"k","cursor":1.5}"#)).cursor)
        XCTAssertEqual(NotifyState(json: JSON.parse(#"{"key":"k","cursor":9007199254740991}"#)).cursor, 9_007_199_254_740_991)
    }

    func testAReminderSaysTheMinutesLeftWhenShown() {
        let now = 1_794_834_300_000.0
        let s = NotifyState(key: "k")
        let r = ReminderRecord(id: "a", kind: "runout", provider: "claude", windowId: "five_hour", cycle: now + 3_600_000, fireAt: now,
                               boundary: "#0", title: "Claude · 5h limit", body: "⚠︎ ~15 min left (runs out 23:04)")
        var item = PlannedReminder(kind: "runout", provider: "claude", windowId: "five_hour", cycle: now + 3_600_000, fireAt: now, boundary: "#0",
                                   title: "Claude · 5h limit", body: "⚠︎ ~6 min left (runs out 23:04)")
        XCTAssertEqual(s.text(of: r, in: [item]).body, "⚠︎ ~6 min left (runs out 23:04)")
        item.windowId = "seven_day"
        XCTAssertEqual(s.text(of: r, in: [item]).body, r.body, "not in the plan: as planned")
    }

    func testTheSamplePlansReminders() throws {
        let now = 1_794_834_300_000.0
        let plan = reminderPlan(try sampleView(now), now, TimeZone(identifier: "UTC")!)
        for r in plan {
            XCTAssertTrue(r.kind == "back" || r.kind == "runout")
            XCTAssertGreaterThanOrEqual(r.fireAt, now)
            XCTAssertTrue(r.title.hasPrefix(providerName(r.provider)))
        }
    }
}
