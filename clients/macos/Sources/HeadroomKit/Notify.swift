// Notifications, as the widget tells them (packages/scriptable/Headroom.js: reminderPlan, sameReminder, reminderId, accountMark,
// marksAccount, selectAlerts, alertNotifications, notifyTitle, fullLimitName), and what the app keeps between them (NotifyState).
// Two kinds, each with its own switch:
// - time reminders, planned from the view: "~15 min left" before a forecast run-out, and "usable again" when a provider at the
//   limit resets
// - limit alerts, from the events the server judged (GET /v2/events), read right after the view
// clients/windows/tests/parity.json holds the widget's own answers (reminders, alerts, account_marks); the tests check these give
// the same.

import Foundation

private let MINUTE = 60_000.0
private let DAY = 24.0 * 60.0 * MINUTE
/** The run-out reminder rings this many minutes before the forecast run-out time */
let RUNOUT_LEAD_MINUTES = 15.0
/** Events older than this when read are not told (the moment has passed) */
let ALERT_MAX_AGE_MINUTES = 12.0 * 60.0
/** Most alerts listed in one notification */
let MAX_ALERT_LINES = 5
/** How long told cycles and fired reminders are remembered */
public let NOTIFY_KEEP_MS = 8.0 * DAY
/** Reset times this close are the same cycle (providers' reset times jitter by seconds to minutes) */
let CYCLE_TOLERANCE_MS = 10.0 * MINUTE
/** How long past its time a reminder still waiting holds its reset back */
let REMINDER_WAIT_MS = 10.0 * MINUTE
/** Errors worth a notification (the kinds the server makes provider_error events of) */
let ALERT_ERRORS = ["login_required", "safety_stop", "access_denied"]
/** Reminders the state keeps (the latest to ring first), told cycles, and event numbers shown */
private let KEPT_REMINDERS = 200
private let KEPT_TOLD = 2000
private let KEPT_DELIVERED = 200

private let RESET_MARK = "↻"
private let WARN_MARK = "⚠\u{FE0E}"

/** A notification's title: the provider's name, then the limit's full name ("Claude · 5h limit") */
public func notifyTitle(_ provider: String, _ limit: String? = nil) -> String {
    [providerName(provider), limit].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
}

/** The full name of a limit, as notification titles say it (5h limit, Weekly limit, Fable weekly limit) */
func fullLimitName(id: String, scope: String?, label: String?) -> String {
    let name = windowNameOf(id, label ?? "")
    if let scope, !scope.isEmpty { return "\(detailScopeName(scope)) \(name.lowercased()) limit" }
    return "\(name) limit"
}

func fullLimitName(_ w: Window) -> String {
    fullLimitName(id: w.id, scope: w.scope, label: w.label)
}

/** A short mark of the account a reminder is for (its provider's boundary stamp): "x" when there is none, otherwise two 32-bit
 * FNV-1a passes over its UTF-16 units from different offsets */
public func accountMark(_ boundary: String?) -> String {
    guard let boundary else { return "x" }
    func pass(_ start: UInt32) -> String {
        var h = start
        for u in boundary.utf16 { h = (h ^ UInt32(u)) &* 0x0100_0193 }
        return String(format: "%08x", h)
    }
    return pass(0x811c_9dc5) + pass(0x050c_5d1f)
}

/** Whether a reminder's identifier names its account (".<minutes>.<16 hex>.<8 hex>" at its end) */
public func marksAccount(_ id: String) -> Bool {
    let parts = id.split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count >= 4 else { return false }
    let hex = { (s: Substring, n: Int) in s.utf8.count == n && s.utf8.allSatisfy { ($0 >= 48 && $0 <= 57) || ($0 >= 97 && $0 <= 102) } }
    let minutes = parts[parts.count - 3]
    return hex(parts[parts.count - 1], 8) && hex(parts[parts.count - 2], 16) && !minutes.isEmpty
        && minutes.utf8.allSatisfy { $0 >= 48 && $0 <= 57 }
}

/** A settings generation as the 16 hex digits of a reminder's identifier */
public func generationMark(_ generation: UInt64) -> String {
    String(format: "%016llx", generation)
}

/** A mark of 8 random hex digits (an identifier's own part) */
public func randomMark() -> String {
    String(format: "%08x", UInt32.random(in: .min ... .max))
}

// MARK: - Time reminders

/** A time reminder the view plans */
public struct PlannedReminder: Equatable {
    /** "back" (usable again at the reset) or "runout" (~15 minutes left) */
    public var kind: String
    public var provider: String
    public var windowId: String
    /** The reset time of its cycle (ms) */
    public var cycle: Double
    public var fireAt: Double
    /** The provider's boundary stamp it was planned under */
    public var boundary: String?
    public var title: String
    public var body: String

    public var json: JSON {
        .object([
            "kind": .string(kind), "provider": .string(provider), "window_id": .string(windowId), "cycle": .number(cycle),
            "fire_at": .number(fireAt), "boundary": boundary.map { .string($0) } ?? .null, "title": .string(title), "body": .string(body),
        ])
    }
}

/** The time reminders planned from the view (overall limits only):
 * - back: a provider at the limit gets one at the latest reset among its overall limits at 100% (it can't be used until all of them
 *   reset); none when a reset time is unknown
 * - runout: an overall limit forecast to run out before its reset gets one RUNOUT_LEAD_MINUTES before the run-out time, or right
 *   away if that has passed */
public func reminderPlan(_ view: View, _ now: Double, _ tz: TimeZone) -> [PlannedReminder] {
    displayZone = tz
    var out: [PlannedReminder] = []
    for provider in PROVIDER_ORDER {
        guard let p = view.provider(provider) else { continue }
        let windows = p.mainWindowIds.compactMap { p.window($0) }.map { (shown: atDisplayTime($0, now, p), held: heldByWeekly($0, p, now) != nil) }
        // A 5-hour limit held by the weekly one is not its own reason: the weekly one is named
        let full = windows.filter { !$0.shown.resetPassed && $0.shown.w.usedPercent >= 100 && !$0.held }.map(\.shown)
        if let first = full.first {
            if !full.allSatisfy({ resetDate($0, now) != nil }) { continue }
            let last = full.dropFirst().reduce(first) { a, w in parseTime(w.w.resetsAt) > parseTime(a.w.resetsAt) ? w : a }
            let at = parseTime(last.w.resetsAt)
            out.append(PlannedReminder(kind: "back", provider: provider, windowId: last.w.id, cycle: at, fireAt: at, boundary: view.boundary(provider),
                                       title: notifyTitle(provider, fullLimitName(last.w)), body: "\(RESET_MARK) Reset · usable again"))
            continue
        }
        for (s, _) in windows {
            guard let p2 = projectionOf(s, now), p2.runsOut, let at = p2.at, at != 0 else { continue }
            let fire = Swift.max(now, at - RUNOUT_LEAD_MINUTES * MINUTE)
            let minutes = Swift.max(1, jsRound((at - fire) / MINUTE))
            out.append(PlannedReminder(kind: "runout", provider: provider, windowId: s.w.id, cycle: parseTime(s.w.resetsAt), fireAt: fire,
                                       boundary: view.boundary(provider), title: notifyTitle(provider, fullLimitName(s.w)),
                                       body: "\(WARN_MARK) ~\(jsNumber(minutes)) min left (runs out \(clockText(at, now)))"))
        }
    }
    return out
}

/** A time reminder the app keeps: planned (waiting for its time) or fired */
public struct ReminderRecord: Equatable {
    public var id: String
    public var kind: String
    public var provider: String
    public var windowId: String
    public var cycle: Double
    public var fireAt: Double
    public var boundary: String?
    /** Known to be scheduled (the app's own are) */
    public var confirmed: Bool?
    public var cancelling: Bool?
    public var title = ""
    public var body = ""
    /** Shown already (never again in its cycle) */
    public var fired = false
    /** Long past its time (the Mac slept) and planned again from a view already planned from: it waits for a new view, which shows it
     * if it still plans it (and drops it if not) */
    public var held = false

    public init(id: String, kind: String, provider: String, windowId: String, cycle: Double, fireAt: Double, boundary: String?,
                confirmed: Bool? = true, cancelling: Bool? = nil, title: String = "", body: String = "", fired: Bool = false,
                held: Bool = false) {
        self.id = id
        self.kind = kind
        self.provider = provider
        self.windowId = windowId
        self.cycle = cycle
        self.fireAt = fireAt
        self.boundary = boundary
        self.confirmed = confirmed
        self.cancelling = cancelling
        self.title = title
        self.body = body
        self.fired = fired
        self.held = held
    }

    /** From the state file (or the widget's records): nil when a field it needs isn't there */
    public init?(json: JSON) {
        guard let o = json.object, let id = o["id"]?.string, let kind = o["kind"]?.string, kind == "back" || kind == "runout",
              let provider = o["provider"]?.string, let windowId = o["window_id"]?.string,
              let cycle = o["cycle"]?.number, let fireAt = o["fire_at"]?.number else { return nil }
        self.init(id: id, kind: kind, provider: provider, windowId: windowId, cycle: cycle, fireAt: fireAt, boundary: o["boundary"]?.string,
                  confirmed: o["confirmed"]?.bool, cancelling: o["cancelling"]?.bool, title: o["title"]?.string ?? "",
                  body: o["body"]?.string ?? "", fired: o["fired"]?.bool ?? false, held: o["held"]?.bool ?? false)
    }

    public var json: JSON {
        var o: [String: JSON] = [
            "id": .string(id), "kind": .string(kind), "provider": .string(provider), "window_id": .string(windowId), "cycle": .number(cycle),
            "fire_at": .number(fireAt), "boundary": boundary.map { .string($0) } ?? .null, "title": .string(title), "body": .string(body),
            "fired": .bool(fired),
        ]
        if let confirmed { o["confirmed"] = .bool(confirmed) }
        if let cancelling { o["cancelling"] = .bool(cancelling) }
        if held { o["held"] = .bool(true) }
        return .object(o)
    }
}

/** The same reminder in the same cycle (a back reminder is per provider) */
func sameReminder(_ a: (kind: String, provider: String, windowId: String, cycle: Double),
                  _ b: (kind: String, provider: String, windowId: String, cycle: Double)) -> Bool {
    a.kind == b.kind && a.provider == b.provider && (a.kind == "back" || a.windowId == b.windowId) && abs(a.cycle - b.cycle) <= CYCLE_TOLERANCE_MS
}

/** The identifier of a reminder: the settings generation (16 hex digits), what it is, its cycle's minute, its account and `op` */
public func reminderId(_ gen: String, _ item: PlannedReminder, op: String) -> String {
    "headroom.\(gen).\(item.kind).\(item.provider).\(item.kind == "back" ? "all" : item.windowId).\(jsNumber(jsRound(item.cycle / MINUTE))).\(accountMark(item.boundary)).\(op)"
}

// MARK: - Limit alerts

/** A cycle told (a limit reached, or a warning), kept until its reset has passed and at least NOTIFY_KEEP_MS */
public struct ToldMark: Equatable {
    /** "limits" or "warned" */
    public var list: String
    public var key: String
    public var at: Double
    public var eventAt: Double?
    public var boundary: String?
    public var until: Double?

    public init(list: String, key: String, at: Double, eventAt: Double?, boundary: String?, until: Double?) {
        self.list = list
        self.key = key
        self.at = at
        self.eventAt = eventAt
        self.boundary = boundary
        self.until = until
    }

    public init?(json: JSON) {
        guard let o = json.object, let list = o["list"]?.string, let key = o["key"]?.string, let at = o["at"]?.number else { return nil }
        self.init(list: list, key: key, at: at, eventAt: o["event_at"]?.number, boundary: o["boundary"]?.string, until: o["until"]?.number)
    }

    public var json: JSON {
        var o: [String: JSON] = ["list": .string(list), "key": .string(key), "at": .number(at), "boundary": boundary.map { .string($0) } ?? .null]
        if let eventAt { o["event_at"] = .number(eventAt) }
        if let until { o["until"] = .number(until) }
        return .object(o)
    }
}

public struct Told: Equatable {
    public var limits: [ToldMark] = []
    public var warned: [ToldMark] = []

    public init(limits: [ToldMark] = [], warned: [ToldMark] = []) {
        self.limits = limits
        self.warned = warned
    }

    public init(json: JSON?) {
        limits = (json?["limits"]?.array ?? []).compactMap(ToldMark.init(json:))
        warned = (json?["warned"]?.array ?? []).compactMap(ToldMark.init(json:))
    }

    public var json: JSON {
        .object(["limits": .array(limits.map(\.json)), "warned": .array(warned.map(\.json))])
    }
}

/** What selectAlerts is told it already did */
public struct AlertOptions {
    public var told = Told()
    /** The time reminders planned or fired */
    public var reminders: [ReminderRecord] = []
    /** Whether time reminders are on (warnings are left to them then) */
    public var times = true
    /** Each provider's last accepted account switch (ms), when known */
    public var since: [String: Double] = [:]
    /** The reminders waiting (nil: not known) */
    public var pending: Set<String>? = nil
    /** Event numbers shown already */
    public var delivered: Set<Double> = []
    /** The reminders shown already */
    public var deliveredIds: Set<String> = []

    public init() {}
}

/** One thing to tell from an event */
public struct Alert: Equatable {
    public var seq: Double
    public var provider: String?
    /** The limit's short name (5h, Weekly), nil for one without a limit */
    public var limit: String?
    /** The limit's full name (5h limit) */
    public var titleLimit: String?
    public var text: String
    /** The told entry it adds */
    public var mark: ToldMark?

    public var json: JSON {
        .object([
            "seq": .number(seq), "provider": provider.map { .string($0) } ?? .null, "limit": limit.map { .string($0) } ?? .null,
            "title_limit": titleLimit.map { .string($0) } ?? .null, "text": .string(text), "mark": mark?.json ?? .null,
        ])
    }
}

public struct AlertResult {
    public var alerts: [Alert]
    public var told: Told
    /** Events not told yet whose reminder may still ring (the cursor stays before the first) */
    public var held: [Double]
    /** A collection stopped and resumed in one batch, which cancel out */
    public var cancelled: [Double]

    public var json: JSON {
        .object(["alerts": .array(alerts.map(\.json)), "told": told.json, "held": .array(held.map { .number($0) }),
                 "cancelled": .array(cancelled.map { .number($0) })])
    }
}

/** What to tell from new events, so a limit that runs out rings at most three times per cycle:
 * - warning: the first of "limit soon" (30 and 15 minutes) and 95% in a cycle, overall limits only, when time reminders are off
 *   ("limit soon" is checked against the view's forecast now)
 * - limit reached: always, unless its reset has already passed
 * - reset: only after a limit reached that was told, and not when a reset reminder rang at that reset, or another limit of the
 *   provider is still at 100%
 * - 80% of a weekly or monthly limit
 * - collection stopped and resumed (both in one batch cancel out), sign-in required, safety stop, access denied
 * - not told: sudden use, "limit soon" at 5 minutes, events older than ALERT_MAX_AGE_MINUTES */
public func selectAlerts(_ events: [Event], _ view: View?, _ now: Double, _ tz: TimeZone, _ opts: AlertOptions = AlertOptions()) -> AlertResult {
    displayZone = tz
    let t = now
    var held: [Double] = []
    func keyOf(_ e: Event) -> String {
        "\(e.provider ?? "null").\(e.windowId ?? "null").\(e.cycle ?? "null")"
    }
    func eventAt(_ e: Event) -> Double {
        let x = parseTime(e.createdAt)
        return x.isFinite ? x : t
    }
    // When the account a stamp names was accepted (its time part; "" or "#n" names none)
    func stampTime(_ b: String?) -> Double {
        guard let b else { return .nan }
        return parseTime(String(b.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false).first ?? ""))
    }
    func since(_ e: Event) -> Double {
        e.provider.flatMap { opts.since[$0] } ?? .nan
    }
    func cutOf(_ e: Event) -> Double {
        [since(e), stampTime(e.boundary)].filter(\.isFinite).max() ?? .nan
    }
    // Whether a mark (or another event) belongs to the same account as e: by the stamps both were judged under, otherwise by which
    // side of a known switch each was made on
    func sameAcct(_ boundary: String?, _ at: Double, _ e: Event) -> Bool {
        if let b = boundary, let eb = e.boundary { return b == eb }
        let cuts = [since(e), stampTime(e.boundary), stampTime(boundary)].filter(\.isFinite)
        if cuts.isEmpty { return true }
        if !at.isFinite { return false }
        let lo = Swift.min(at, eventAt(e)), hi = Swift.max(at, eventAt(e))
        return !cuts.contains { lo < $0 && $0 <= hi }
    }
    func markAt(_ x: ToldMark) -> Double {
        if let v = x.eventAt, v.isFinite { return v }
        return x.boundary != nil ? x.at : .nan
    }
    func has(_ list: [ToldMark], _ e: Event) -> Bool {
        list.contains { $0.key == keyOf(e) && sameAcct($0.boundary, markAt($0), e) }
    }
    // The view says something about an event only if it was built under the same account
    func viewFor(_ e: Event) -> View? {
        let b = e.provider.flatMap { view?.boundary($0) }
        if let b, let eb = e.boundary { return b != eb ? nil : view }
        if b == nil && e.boundary != nil { return stampTime(e.boundary).isFinite ? nil : view }
        let accepted = stampTime(b)
        return accepted.isFinite && eventAt(e) < accepted ? nil : view
    }
    func reminderOf(_ r: ReminderRecord, _ e: Event) -> Bool {
        if let rb = r.boundary, let eb = e.boundary { return rb == eb }
        return !cutOf(e).isFinite
    }
    func alive(_ x: ToldMark) -> Bool {
        ((x.until.flatMap { $0.isFinite ? $0 : nil }) ?? (x.at + NOTIFY_KEEP_MS)) > t
    }
    var limits = opts.told.limits.filter(alive)
    var warned = opts.told.warned.filter(alive)
    func future(_ iso: String?) -> Bool {
        let x = parseTime(iso)
        return x.isFinite && x > t
    }
    func untilOf(_ e: Event) -> Double {
        let r = parseTime(e.resetsAt)
        return Swift.max(t + NOTIFY_KEEP_MS, (r.isFinite ? r : 0) + DAY)
    }
    let list = events.filter {
        let created = parseTime($0.createdAt)
        return created.isFinite && t - created <= ALERT_MAX_AGE_MINUTES * MINUTE
    }
    // Stopped and resumed in one batch cancel out, only when neither is shown already
    let untold = list.filter { !opts.delivered.contains($0.seq) }
    let stopped = untold.first { $0.kind == "collection_stopped" }
    let resumed = untold.first { $0.kind == "collection_resumed" }
    let bothCollection = stopped != nil && resumed != nil
    let cancelled = bothCollection ? [stopped!.seq, resumed!.seq] : []
    let limitsInBatch = list.filter { $0.kind == "limit" && $0.windowId != nil }
    func limitInBatch(_ e: Event) -> Bool {
        limitsInBatch.contains { keyOf($0) == keyOf(e) && sameAcct($0.boundary, eventAt($0), e) }
    }
    func providerOf(_ e: Event) -> Provider? {
        guard let v = viewFor(e), let name = e.provider else { return nil }
        return v.provider(name)
    }
    /** A limit the view shows used up (on its own, or a 5-hour one held by a used-up weekly one): none of it is left, whatever the
     * event saw before */
    func usedUpNow(_ e: Event) -> Bool {
        guard let p = providerOf(e), let id = e.windowId, let w = p.window(id) else { return false }
        let s = atDisplayTime(w, now, p)
        return !s.resetPassed && s.w.usedPercent >= 100
    }
    func stillFull(_ e: Event) -> Bool {
        guard let p = providerOf(e) else { return false }
        return p.mainWindowIds.contains { id in
            guard let w = p.window(id) else { return false }
            let s = atDisplayTime(w, now, p)
            return !s.resetPassed && s.w.usedPercent >= 100
        }
    }
    var alerts: [Alert] = []
    func push(_ e: Event, _ text: String, _ mark: ToldMark? = nil) {
        alerts.append(Alert(seq: e.seq, provider: e.provider, limit: eventLimit(e),
                            titleLimit: e.windowId.map { fullLimitName(id: $0, scope: e.scope, label: e.label) }, text: text, mark: mark))
    }
    func mark(_ list: String, _ e: Event) -> ToldMark {
        ToldMark(list: list, key: keyOf(e), at: t, eventAt: eventAt(e), boundary: e.boundary, until: untilOf(e))
    }
    for e in list {
        let overall = e.windowId != nil && e.scope == nil
        // When the limit comes back, after the phrase: "⊘ Limit reached · ↻ 15:00"
        let back = future(e.resetsAt) ? " · \(RESET_MARK) \(clockText(parseTime(e.resetsAt), now))" : ""
        let soonWarning = e.kind == "soon" && (e.threshold == 30 || e.threshold == 15)
        if e.kind == "limit" {
            if e.provider == nil { continue }
            if e.windowId == nil {
                push(e, eventPhrase(e))
                continue
            }
            // Its reset passed: not told (but one already shown is remembered, so its reset is handled)
            if !future(e.resetsAt) && !opts.delivered.contains(e.seq) { continue }
            let m = mark("limits", e)
            limits.append(m)
            push(e, eventPhrase(e) + back, m)
        } else if e.kind == "reset" {
            guard let provider = e.provider, e.windowId != nil, has(limits, e) else { continue }
            let cycle = parseTime(e.cycle)
            let due = opts.reminders.filter { r in
                r.kind == "back" && r.provider == provider && r.fireAt <= t + MINUTE && cycle.isFinite && abs(r.cycle - cycle) <= CYCLE_TOLERANCE_MS
                    && reminderOf(r, e)
            }
            // Whether its reminder rang can't be told without the list of those waiting: held
            guard let pending = opts.pending else {
                if !due.isEmpty {
                    held.append(e.seq)
                    continue
                }
                if stillFull(e) { continue }
                push(e, "\(eventPhrase(e)) · usable again")
                continue
            }
            // It rang if it was shown (an identifier that names this account), or it is known to have been scheduled and no longer waits
            let rang = due.contains { r in
                (marksAccount(r.id) && opts.deliveredIds.contains(r.id)) || (!pending.contains(r.id) && r.confirmed == true && r.cancelling != true)
            }
            if rang || stillFull(e) { continue }
            // Still waiting though due: held, so it and the reset aren't both told (not for long past its time)
            if opts.times && due.contains(where: { pending.contains($0.id) && $0.cancelling != true && $0.fireAt > t - REMINDER_WAIT_MS }) {
                held.append(e.seq)
                continue
            }
            push(e, "\(eventPhrase(e)) · usable again")
        } else if soonWarning || (e.kind == "threshold" && e.threshold == 95) {
            if opts.times || !overall || e.provider == nil || has(warned, e) || limitInBatch(e) || has(limits, e) || usedUpNow(e) { continue }
            var text = eventPhrase(e) + back
            if e.kind == "soon" {
                // The run-out time: the view's forecast now if it has the limit (a forecast that lasts drops the warning), otherwise at
                // the latest the event's creation plus its minutes
                let p = providerOf(e)
                let w = p.flatMap { p in e.windowId.flatMap { p.window($0) } }
                let forecast = w.flatMap { projectionOf(atDisplayTime($0, now, p), now) }
                if w != nil && forecast?.runsOut != true { continue }
                let at = forecast?.runsOut == true ? (forecast?.at ?? .nan) : parseTime(e.createdAt) + (e.etaMinutes ?? 0) * MINUTE
                if !(at > t) { continue }
                text = "\(WARN_MARK) ~\(jsNumber(Swift.max(1, jsRound((at - t) / MINUTE)))) min left at this pace"
            } else if !future(e.resetsAt) {
                continue
            }
            let m = mark("warned", e)
            warned.append(m)
            push(e, text, m)
        } else if e.kind == "threshold" && e.threshold == 80 {
            let name = windowNameOf(e.windowId ?? "", "")
            if !overall || e.provider == nil || (name != "Weekly" && name != "Monthly") || !future(e.resetsAt) { continue }
            push(e, eventPhrase(e) + back)
        } else if e.kind == "collection_stopped" || e.kind == "collection_resumed" {
            if bothCollection { continue }
            let last = parseTime(e.lastReceivedAt)
            push(e, e.kind == "collection_stopped" && last.isFinite ? "\(eventPhrase(e)) since \(clockText(last, now))" : eventPhrase(e))
        } else if e.kind == "provider_error", e.provider != nil, let code = e.errorCode, ALERT_ERRORS.contains(code) {
            push(e, eventPhrase(e))
        }
    }
    return AlertResult(alerts: alerts, told: Told(limits: limits, warned: warned), held: held, cancelled: cancelled)
}

/** One notification of a read's alerts */
public struct AlertNotification: Equatable {
    /** nil: not of one provider (collection stopped or resumed) */
    public var provider: String?
    public var title: String
    public var body: String
    public var alerts: [Alert]

    public var json: JSON {
        .object(["provider": provider.map { .string($0) } ?? .null, "title": .string(title), "body": .string(body),
                 "seqs": .array(alerts.map { .number($0.seq) })])
    }
}

/** The notifications for a read's alerts: one per provider (Codex, Claude, Gemini, then those without one). One alert: the limit's full
 * name in the title; several: "Claude · 2 updates" with a line each, up to MAX_ALERT_LINES */
public func alertNotifications(_ alerts: [Alert]) -> [AlertNotification] {
    var out: [AlertNotification] = []
    for provider in PROVIDER_ORDER.map(Optional.some) + [nil] {
        let list = alerts.filter { a in (a.provider.flatMap { PROVIDER_ORDER.contains($0) ? $0 : nil }) == provider }
        if list.isEmpty { continue }
        let title = { (limit: String?) in provider.map { notifyTitle($0, limit) } ?? "Headroom" }
        if list.count == 1 {
            out.append(AlertNotification(provider: provider, title: title(list[0].titleLimit ?? list[0].limit), body: list[0].text, alerts: list))
            continue
        }
        var lines = list.prefix(MAX_ALERT_LINES).map { a -> String in
            guard let limit = a.titleLimit ?? a.limit, !limit.isEmpty else { return a.text }
            return "\(limit) \(a.text)"
        }
        if list.count > MAX_ALERT_LINES { lines.append("+\(list.count - MAX_ALERT_LINES) more") }
        out.append(AlertNotification(provider: provider, title: "\(title(nil)) · \(list.count) updates", body: lines.joined(separator: "\n"), alerts: list))
    }
    return out
}

// MARK: - What the app keeps between reads

/** The notifications' state for one server and token (notify.json beside the settings; never a token) */
public struct NotifyState: Equatable {
    /** The settings it is for (the server and the token's slot): other settings start a fresh state */
    public var key = ""
    /** The last event number handled; nil until the first read, which only sets it (what happened before isn't told) */
    public var cursor: Double?
    public var told = Told()
    /** The time reminders planned (not fired yet) and fired (kept NOTIFY_KEEP_MS) */
    public var reminders: [ReminderRecord] = []
    /** The event numbers shown, the latest last */
    public var delivered: [Double] = []

    public init(key: String = "") {
        self.key = key
    }

    /** The key of a server's origin and its token's keychain slot */
    public static func key(url: String, tokenSlot: UInt64) -> String {
        "\(url)#\(tokenSlot)"
    }

    /** The server a key names (its origin, before the slot) */
    static func server(of key: String) -> String {
        key.lastIndex(of: "#").map { String(key[..<$0]) } ?? key
    }

    /** For other settings: a fresh state (the cursor unset, nothing planned). A new token for the same server keeps what was shown
     * (the reminders fired, the cycles and the events told), so nothing is shown twice in its cycle; another server starts afresh */
    public mutating func use(_ key: String) {
        if self.key == key { return }
        var next = NotifyState(key: key)
        if !self.key.isEmpty && NotifyState.server(of: self.key) == NotifyState.server(of: key) {
            next.reminders = reminders.filter(\.fired)
            next.told = told
            next.delivered = delivered
        }
        self = next
    }

    /** A short mark of the server the state is for, in the identifiers of its notifications (another server's event of the same
     * number never takes the place of one shown) */
    public var mark: String {
        String(accountMark(NotifyState.server(of: key)).prefix(8))
    }

    /** From the file: what can't be read is left at its default */
    public init(json: JSON?) {
        guard let o = json?.object else { return }
        key = o["key"]?.string ?? ""
        // A whole number an event number can be (never one past what a UInt64 or a double holds exactly)
        cursor = o["cursor"]?.number.flatMap { $0 >= 0 && $0 <= 9_007_199_254_740_991 && $0.rounded(.towardZero) == $0 ? $0 : nil }
        told = Told(json: o["told"])
        reminders = (o["reminders"]?.array ?? []).compactMap(ReminderRecord.init(json:))
        delivered = (o["delivered"]?.array ?? []).compactMap(\.number)
    }

    public var json: JSON {
        .object([
            "key": .string(key), "cursor": cursor.map { .number($0) } ?? .null, "told": told.json,
            "reminders": .array(reminders.map(\.json)), "delivered": .array(delivered.map { .number($0) }),
        ])
    }

    /** The reminders waiting for their time (not those waiting for a new view) */
    public var planned: [ReminderRecord] {
        reminders.filter { !$0.fired && !$0.held }
    }

    /** When the next planned reminder is due */
    public var nextFireAt: Double? {
        planned.map(\.fireAt).min()
    }

    /** Takes a new plan: a reminder still planned keeps its identifier (its time follows the plan), one fired is never planned again in
     * its cycle, one no longer planned goes (a fired one is kept as a record). One for another account is a reminder of its own.
     * `switched`: whether a reminder's provider has switched accounts since it was planned (its reset is then the other account's).
     * `fresh`: the plan is from a view not planned from before; one long past its time (the Mac slept) is shown only from one (until
     * then it is held, so a later plan from the same view doesn't take it for a new one) */
    public mutating func plan(_ plan: [PlannedReminder], now: Double, gen: String, op: () -> String = randomMark,
                              switched: (ReminderRecord) -> Bool = { _ in false }, fresh: Bool = true) {
        var used = Set<Int>()
        var out: [ReminderRecord] = []
        for item in plan {
            let match = reminders.indices.first { i in
                let r = reminders[i]
                return !used.contains(i) && sameReminder((r.kind, r.provider, r.windowId, r.cycle), (item.kind, item.provider, item.windowId, item.cycle))
                    && (item.boundary == nil || r.boundary == item.boundary)
            }
            if let i = match {
                used.insert(i)
                var r = reminders[i]
                if !r.fired && !fresh && (r.held || r.fireAt <= now - REMINDER_WAIT_MS) {
                    r.held = true
                    out.append(r)
                    continue
                }
                if !r.fired {
                    r.held = false
                    r.windowId = item.windowId
                    r.cycle = item.cycle
                    r.fireAt = item.fireAt
                    r.boundary = item.boundary ?? r.boundary
                    r.title = item.title
                    r.body = item.body
                }
                out.append(r)
                continue
            }
            out.append(ReminderRecord(id: reminderId(gen, item, op: op()), kind: item.kind, provider: item.provider, windowId: item.windowId,
                                      cycle: item.cycle, fireAt: item.fireAt, boundary: item.boundary, confirmed: true, title: item.title,
                                      body: item.body))
        }
        for (i, r) in reminders.enumerated() where !used.contains(i) {
            // Judged against a new view now: no longer held
            var r = r
            r.held = r.held && !fresh
            // One fired stays as a record; a reset reminder due within the last REMINDER_WAIT_MS stays to be shown (it leaves the plan at
            // its own time), unless it was another account's; a run-out reminder the plan dropped goes (its forecast eased). One held
            // waits on while the view isn't new
            if r.fired ? r.fireAt > now - NOTIFY_KEEP_MS
                : (r.held && !fresh && now - r.fireAt <= NOTIFY_KEEP_MS)
                    || (r.kind == "back" && r.fireAt <= now && now - r.fireAt <= REMINDER_WAIT_MS && !switched(r)) {
                out.append(r)
            }
        }
        // The latest to ring first: every one planned, then those fired
        if out.count > KEPT_REMINDERS {
            out = Array(out.sorted { ($0.fired ? 1 : 0, -$0.fireAt) < ($1.fired ? 1 : 0, -$1.fireAt) }.prefix(KEPT_REMINDERS))
        }
        reminders = out
    }

    /** At start: a reminder whose time came while the app wasn't running is held for the first view (judged against it, not shown
     * as it was planned) */
    public mutating func holdDue(now: Double) {
        for i in reminders.indices where !reminders[i].fired && reminders[i].fireAt <= now {
            reminders[i].held = true
        }
    }

    /** Time reminders turned off: the planned ones go (those fired stay, so a reset they told isn't told again) */
    public mutating func dropPlanned(now: Double) {
        reminders = reminders.filter { $0.fired && $0.fireAt > now - NOTIFY_KEEP_MS }
    }

    /** A reminder's title and body as they would be planned now (a run-out's minutes counted from now), or as planned when the plan
     * no longer has it */
    public func text(of r: ReminderRecord, in plan: [PlannedReminder]) -> (title: String, body: String) {
        let item = plan.first { item in
            sameReminder((r.kind, r.provider, r.windowId, r.cycle), (item.kind, item.provider, item.windowId, item.cycle))
                && (item.boundary == nil || r.boundary == item.boundary)
        }
        return item.map { ($0.title, $0.body) } ?? (r.title, r.body)
    }

    /** Drops the planned reminders more than REMINDER_WAIT_MS past their time (unshown, so not recorded as fired: a Mac asleep through
     * a run-out never says "~15 min left" hours later), and the fired ones kept long enough. Those still to come stay as they are, and
     * those held wait for a new view (not for ever) */
    public mutating func prune(now: Double) {
        reminders = reminders.filter {
            $0.fired ? $0.fireAt > now - NOTIFY_KEEP_MS : now - $0.fireAt <= ($0.held ? NOTIFY_KEEP_MS : REMINDER_WAIT_MS)
        }
    }

    /** The planned reminders due now (at most REMINDER_WAIT_MS past their time), marked fired (each is shown once); those overdue
     * longer are dropped unshown */
    public mutating func fireDue(now: Double) -> [ReminderRecord] {
        prune(now: now)
        var due: [ReminderRecord] = []
        for i in reminders.indices where !reminders[i].fired && !reminders[i].held && reminders[i].fireAt <= now {
            reminders[i].fired = true
            due.append(reminders[i])
        }
        return due
    }

    /** An events read taken: the first one only sets the cursor; later ones tell what selectAlerts chooses of the events past the
     * cursor not shown yet. The cursor moves to the read's last number, but stays just before an event held back (read again next
     * time); a pair that cancelled out counts as handled. The notifications to show */
    public mutating func take(_ events: Events, view: View?, now: Double, tz: TimeZone, times: Bool) -> [AlertNotification] {
        guard let cursor else {
            self.cursor = events.lastSeq
            return []
        }
        let shown = Set(delivered)
        let fresh = events.events.filter { $0.seq > cursor && !shown.contains($0.seq) }
        var opts = AlertOptions()
        opts.told = told
        opts.reminders = reminders
        opts.times = times
        opts.pending = Set(planned.map(\.id))
        opts.delivered = shown
        opts.deliveredIds = Set(reminders.filter(\.fired).map(\.id))
        let picked = selectAlerts(fresh, view, now, tz, opts)
        told = keepTold(picked.told, now: now)
        for seq in picked.alerts.map(\.seq) + picked.cancelled where !delivered.contains(seq) { delivered.append(seq) }
        if delivered.count > KEPT_DELIVERED { delivered = Array(delivered.suffix(KEPT_DELIVERED)) }
        let waitBefore = picked.held.filter { $0 > cursor }
        self.cursor = waitBefore.min().map { Swift.max(cursor, $0 - 1) } ?? events.lastSeq
        return alertNotifications(picked.alerts)
    }

    /** Limit alerts turned off: the cursor is forgotten, so turning them on again starts from then (old events are not told) */
    public mutating func stopAlerts() {
        cursor = nil
    }
}

/** Told cycles that still matter (keep time not passed), up to KEPT_TOLD: when there are more, those kept longest stay */
func keepTold(_ told: Told, now: Double) -> Told {
    func keep(_ list: [ToldMark]) -> [ToldMark] {
        let alive = list.filter { ($0.until ?? -.infinity) > now }
        if alive.count <= KEPT_TOLD { return alive }
        return Array(alive.sorted { ($0.until ?? 0) > ($1.until ?? 0) }.prefix(KEPT_TOLD))
    }
    return Told(limits: keep(told.limits), warned: keep(told.warned))
}
