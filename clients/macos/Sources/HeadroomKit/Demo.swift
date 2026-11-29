// The samples the client shows until it is connected (or when chosen in Settings): the widget's own (DEMO_SCENARIOS), each built the
// way the widget's demoResult builds it, relative to now. "three" (Codex, Claude and Gemini on an ordinary day) unless another is
// chosen.

import Foundation

private let MINUTE = 60_000.0

/** A sample the widget offers: its name and the title the list shows */
public struct DemoScenario: Equatable {
    public let name: String
    public let title: String
}

/** The widget's samples, in its order */
public let DEMO_SCENARIOS = [
    DemoScenario(name: "three", title: "Everyday (Codex, Claude and Gemini)"),
    DemoScenario(name: "normal", title: "Gemini off (Codex and Claude)"),
    DemoScenario(name: "runout", title: "Runs out before the reset"),
    DemoScenario(name: "reached", title: "Limit reached (0% until the reset)"),
    DemoScenario(name: "reset", title: "Reset time passed (estimated)"),
    DemoScenario(name: "firstuse", title: "Not used yet (starts on first use)"),
    DemoScenario(name: "no5h", title: "Codex with a weekly limit only"),
    DemoScenario(name: "stale", title: "Old values (the PCs asleep)"),
    DemoScenario(name: "offline", title: "Can't update (iPhone offline)"),
    DemoScenario(name: "attention", title: "Needs you (sign in, account changed)"),
    DemoScenario(name: "nochart", title: "Just set up (no chart yet)"),
]

/** The sample shown when none is chosen */
public let DEFAULT_DEMO = "three"

/** A time `minutes` from now in whole seconds, as the server writes it ("2026-11-16T13:05:00.000Z"); no formatter is made */
private func at(_ now: Double, _ minutes: Double) -> String {
    let seconds = Int(((now + minutes * MINUTE) / 1000).rounded(.down))
    let day = Int((Double(seconds) / 86_400).rounded(.down))
    let rest = seconds - day * 86_400
    let (y, m, d) = civilFromDays(day)
    return String(format: "%04d-%02d-%02dT%02d:%02d:%02d.000Z", y, m, d, rest / 3600, rest % 3600 / 60, rest % 60)
}

private struct W {
    var scope: String?
    var recent: Double?
    var rate: Double?
    var resets: Double?? = nil
    var detail = false
    /** Minutes since the window was read */
    var age = 1.0
}

private func win(_ now: Double, _ id: String, _ used: Double, _ o: W = W()) -> (String, JSON) {
    let five = id.contains("five_hour")
    let resets: JSON
    switch o.resets {
    case .some(.none): resets = .null
    case .some(.some(let m)): resets = .string(at(now, m))
    case .none: resets = .string(at(now, five ? 180 : 3 * 1440))
    }
    let n = { (v: Double?) in v.map(JSON.number) ?? .null }
    return (id, .object([
        "id": .string(id), "label": .string(id), "scope": o.scope.map(JSON.string) ?? .null, "used_percent": .number(used),
        "recent_consumed_percent": n(o.recent), "recent_quality": .string(o.recent == nil ? "unknown" : "exact"),
        "recent_minutes": .number(five ? 60 : 1440), "confidence": .string("high"), "fetched_at": .string(at(now, -o.age)), "resets_at": resets,
        "eta_at": .null, "reset_first": .null, "eta_minutes": .null, "rate_15m": .null,
        "rate_60m": n(o.rate), "rate_24h": n(o.rate), "rate_pace": .number(o.rate ?? 0), "detail_only": .bool(o.detail),
    ]))
}

/** The PC each sample's values came from */
private let SAMPLE_PCS = ["max": "desktop", "plus": "laptop", "pro": "desktop"]

private func provider(_ plan: String, _ windows: [(String, JSON)]) -> JSON {
    let ids = { (main: Bool) in
        windows.filter { !main || $0.1["scope"]?.isNull == true }.map(\.0).joined(separator: ",")
    }
    return .object([
        "status": .string("ok"), "plan": .string(plan), "error_code": .null, "collector": .string(SAMPLE_PCS[plan] ?? ""),
        "main_window_ids": .string(ids(true)), "window_ids": .string(ids(false)),
        "windows": .object(Dictionary(uniqueKeysWithValues: windows)),
    ])
}

/** A provider whose PC waits for the user */
private func failed(_ plan: String, _ code: String) -> JSON {
    .object([
        "status": .string("error"), "plan": .string(plan), "error_code": .string(code), "main_window_ids": .string(""),
        "window_ids": .string(""), "windows": .object([:]),
    ])
}

private func r(_ recent: Double, _ rate: Double, age: Double = 1) -> W {
    W(recent: recent, rate: rate, age: age)
}

/** The sample `name` at `now` (milliseconds), in the server's shape (an unknown name is drawn as "normal" is, as the widget does) */
public func demoBody(_ now: Double, _ name: String = DEFAULT_DEMO) -> JSON {
    let w = { (id: String, used: Double, o: W) in win(now, id, used, o) }
    let age = name == "offline" ? 26.0 : 1
    let claude: [(String, JSON)]
    switch name {
    case "runout": claude = [w("five_hour", 70, r(25, 30)), w("seven_day", 30, r(4, 0.3))]
    case "stale": claude = [w("five_hour", 35, r(6, 4, age: 30)), w("seven_day", 22, r(3, 0.4, age: 30))]
    case "reset": claude = [w("five_hour", 80, W(resets: .some(-20))), w("seven_day", 45, r(5, 0.5))]
    case "reached": claude = [w("five_hour", 45, r(5, 3)), w("seven_day", 30, r(4, 0.4))]
    default:
        claude = [w("five_hour", 35, r(6, 4, age: age)), w("seven_day", 22, r(3, 0.4, age: age)),
                  w("seven_day_fable", 10, W(scope: "Fable", age: age))]
    }
    let codex: [(String, JSON)]
    switch name {
    case "runout": codex = [w("five_hour", 15, r(2, 2)), w("seven_day", 65, r(12, 1.2))]
    case "no5h": codex = [w("seven_day", 41, r(5, 0.5)), w("codex_other_seven_day", 12, W(scope: "codex_other"))]
    case "stale": codex = [w("five_hour", 20, r(2, 3, age: 90)), w("seven_day", 41, r(5, 0.5, age: 90))]
    case "reset": codex = [w("five_hour", 100, W(resets: .some(120))), w("seven_day", 60, r(6, 0.6))]
    case "reached": codex = [w("five_hour", 100, W(resets: .some(95))), w("seven_day", 58, r(6, 0.6))]
    default: codex = [w("five_hour", 20, r(2, 3, age: age)), w("seven_day", 41, r(5, 0.5, age: age))]
    }
    // Gemini (in "three", "reached", "firstuse" and "attention"; turned off on the PCs in the others): its own model limit (Argon) at
    // 100%, and the Claude and GPT models it offers (in the details only). Not used yet: no reset time until the first use
    let partner = { (id: String, used: Double) in w(id, used, W(scope: "Claude and GPT", detail: true, age: age)) }
    let gemini: JSON
    switch name {
    case "attention": gemini = failed("pro", "account_changed")
    case "three", "reached", "firstuse":
        gemini = provider("pro", [
            name == "firstuse" ? w("five_hour", 0, W(resets: .some(nil), age: age)) : w("five_hour", 28, r(4, 3, age: age)),
            w("seven_day", 33, r(4, 0.4, age: age)),
            w("seven_day_argon", 100, W(scope: "Argon", resets: .some(2 * 1440), age: age)),
            partner("partner_five_hour", 8), partner("partner_seven_day", 5),
        ])
    default: gemini = .null
    }
    return .object([
        "view_version": .number(1), "data_version": .number(1),
        "boundaries": .object(["claude": .string("#0"), "codex": .string("#0"), "gemini": .string("#0")]),
        "claude": name == "error" || name == "attention" ? failed("max", "login_required") : provider("max", claude),
        "codex": name == "error" ? .null : provider("plus", codex),
        "gemini": gemini,
    ])
}

/** When the sample's values were saved, for one drawn as the last values read ("offline": 25 minutes before); nil for the others */
public func demoCachedAt(_ name: String, _ now: Double) -> Double? {
    name == "offline" ? now - 25 * MINUTE : nil
}

/** The sample's weekly series (the widget's demoResult draws the same sawtooth): rising from 0% at each weekly reset to the value
 * now, the cycle before it rising to 70% at most. A break on the point right after each reset. None for a sample without a chart */
public func demoSeries(_ view: View, _ now: Double, _ name: String = DEFAULT_DEMO) -> [(String, [TrendPoint])] {
    if ["nochart", "error", "offline"].contains(name) { return [] }
    return PROVIDER_ORDER.compactMap { p -> (String, [TrendPoint])? in
        guard let w = view.provider(p)?.window(TREND_WINDOW) else { return nil }
        let resetAgo = 7 * 1440 - (parseTime(w.resetsAt) - now) / MINUTE
        var list: [JSON] = []
        var m = -TREND_HOURS * 60
        while m <= 0 {
            let since = m + resetAgo
            let used = since >= 0
                ? Swift.max(0, w.usedPercent * (since / Swift.max(resetAgo, 1)))
                : Swift.min(95, 70 * ((since + 7 * 1440) / (7 * 1440)))
            list.append(.object([
                "at": .string(at(now, m)), "used_percent": .number(jsRound(used * 10) / 10),
                "break": since >= 0 && since < 120 ? .string("reset") : .null,
            ]))
            m += 120
        }
        let body = JSON.object(["provider": .string(p), "windows": .object([TREND_WINDOW: .array(list)])])
        return sanitizeHistory(body, provider: p, now: now).map { (p, $0) }
    }
}
