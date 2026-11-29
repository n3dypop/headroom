// What the client knows between reads: its settings, the last view, the schedule of each server, and the rules for saving a
// server and its token and for taking a read's result. Kept apart from the app so the tests can run it with stand-ins.

import Foundation

/** A key of the settings file */
private struct SettingsKey: CodingKey {
    let stringValue: String
    init(_ s: String) { stringValue = s }
    init?(stringValue: String) { self.stringValue = stringValue }
    var intValue: Int? { nil }
    init?(intValue: Int) { return nil }
}

/** The saved settings (~/Library/Application Support/Headroom/desktop.json) */
public struct Settings: Codable, Equatable {
    /** The server's https origin (no path) */
    public var url = ""
    /** Show the built-in sample instead of reading the server */
    public var demo = false
    /** Which keychain item holds the server's read token (0: none). Each saved token gets a new one, so a save takes effect only
     * when the settings file is written, and an item the file doesn't name is never read */
    public var tokenSlot: UInt64 = 0
    /** The notch's look and behaviour (kept in the same file, beside the server) */
    public var prefs = Prefs()

    public init(url: String = "", demo: Bool = false, tokenSlot: UInt64 = 0, prefs: Prefs = Prefs()) {
        self.url = url
        self.demo = demo
        self.tokenSlot = tokenSlot
        self.prefs = prefs
    }

    /** Each key on its own: one that is missing or of the wrong type is its default, and the others are kept */
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: SettingsKey.self)
        url = (try? c.decode(String.self, forKey: SettingsKey("url"))) ?? ""
        demo = (try? c.decode(Bool.self, forKey: SettingsKey("demo"))) ?? false
        tokenSlot = (try? c.decode(UInt64.self, forKey: SettingsKey("token_slot"))) ?? 0
        var found: [String: JSON] = [:]
        for key in Prefs.keys {
            if let v = try? c.decode(JSON.self, forKey: SettingsKey(key)) { found[key] = v }
        }
        prefs = Prefs(json: found)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: SettingsKey.self)
        try c.encode(url, forKey: SettingsKey("url"))
        try c.encode(demo, forKey: SettingsKey("demo"))
        try c.encode(tokenSlot, forKey: SettingsKey("token_slot"))
        // Typed as the Windows client reads them (the position as a whole number)
        try c.encode(prefs.display, forKey: SettingsKey("display"))
        try c.encode(prefs.position, forKey: SettingsKey("position"))
        try c.encode(prefs.size.rawValue, forKey: SettingsKey("size"))
        try c.encode(prefs.theme.rawValue, forKey: SettingsKey("theme"))
        try c.encode(prefs.glassBackdrop, forKey: SettingsKey("glass_backdrop"))
        try c.encode(prefs.glassTint.rawValue, forKey: SettingsKey("glass_tint"))
        try c.encode(prefs.openOn.rawValue, forKey: SettingsKey("open_on"))
        try c.encode(prefs.foldDelay.rawValue, forKey: SettingsKey("fold_delay"))
        try c.encode(prefs.motion, forKey: SettingsKey("motion"))
        try c.encode(prefs.hideFullscreen, forKey: SettingsKey("hide_fullscreen"))
        try c.encode(prefs.notifyAlerts, forKey: SettingsKey("notify_alerts"))
        try c.encode(prefs.notifyReminders, forKey: SettingsKey("notify_reminders"))
        // Names in PROVIDER_ORDER's order, as strings
        try c.encode(prefs.altIcons, forKey: SettingsKey("alt_icons"))
        try c.encode(prefs.demoScenario, forKey: SettingsKey("demo_scenario"))
        try c.encode(prefs.checkUpdates, forKey: SettingsKey("check_updates"))
    }

    /** The same server and keychain item (what the token is read for; the prefs don't count) */
    public func sameToken(as other: Settings) -> Bool {
        url == other.url && tokenSlot == other.tokenSlot
    }
}

/** Why a read failed, in words for the user (never the server's own text) */
public enum ReadError: Error, Equatable {
    case notSetUp, tokenRejected, notFound, busy, server(Int), network, badBody

    public var text: String {
        switch self {
        case .notSetUp: return "Set the server and the read token in Settings"
        case .tokenRejected: return "The server didn't accept the token"
        case .notFound: return "No Headroom server at this address"
        case .busy: return "The server is busy; trying again later"
        case .server(let code): return "The server answered \(code)"
        case .network: return "Couldn't reach the server"
        case .badBody: return "The server's answer isn't a Headroom view"
        }
    }
}

public enum Mode: Equatable {
    /** The built-in sample */
    case demo
    /** No server or token yet */
    case setup
    case live
}

/** Where the settings and the token are kept: the settings file and the keychain (a stand-in in the tests) */
public protocol Keep {
    func write(_ s: Settings) throws
    func store(origin: String, slot: UInt64, token: String) throws
    func delete(origin: String, slot: UInt64) throws
    func read(_ s: Settings) -> String?
    /** Whether an item is there; true when the store can't tell (the slot isn't used then) */
    func has(origin: String, slot: UInt64) -> Bool
    func newSlot() -> UInt64
}

public struct SaveError: Error, Equatable {
    public var text: String
    public init(_ text: String) { self.text = text }
}

/** A removed token's keychain item that couldn't be deleted (no settings name it, so it is never read) */
public struct KeptItem: Equatable {
    public let origin: String
    public let slot: UInt64
}

/** What Remove token did */
public enum Removal: Equatable {
    /** The token is forgotten and its item deleted */
    case gone
    /** Forgotten, but an item stayed in the keychain (it couldn't be deleted; it is never read again) */
    case kept
    /** There was no token to remove */
    case nothing
}

public struct State {
    public var settings = Settings()
    /** Removed tokens' items that couldn't be deleted: Remove token tries them again while the app runs */
    public var keptItems: [KeptItem] = []
    /** A read token is kept for the server in the settings */
    public var hasToken = false
    /** Moves on with every change of the server or the token: a read started before it isn't taken */
    public var generation: UInt64 = 0
    /** When the server in the settings may be read next */
    public var schedule = Schedule()
    /** The same for servers used before (moving away and back doesn't read sooner) */
    public var waits: [String: Schedule] = [:]
    /** The last view the server gave that could be shown (checked) */
    public var view: View?
    /** The view as the server sent it (for the widget) */
    public var body: JSON?
    public var error: String?
    public var fetchedAt: Int64?
    /** While the view shown is the one saved before the app started (view-cache.json): when it was saved (NaN when the file
     * doesn't say). nil once a read brought one */
    public var cachedAt: Double?

    public init() {}

    public var mode: Mode {
        if settings.demo { return .demo }
        if settings.url.isEmpty || !hasToken { return .setup }
        return .live
    }

    /** New settings: what was read before is dropped and a read started before is not taken (its timing still counts) */
    mutating func startOver() {
        generation += 1
        view = nil
        body = nil
        error = nil
        fetchedAt = nil
        cachedAt = nil
    }

    /** Shows the view saved before the app started, in live mode before the first read (the footer says they are the last values);
     * showing it is not a read: the schedule is untouched */
    public mutating func showCached(_ c: CachedView) {
        guard mode == .live, view == nil, fetchedAt == nil else { return }
        view = c.view
        body = c.body
        cachedAt = c.savedAt
    }

    /** Another server in the settings: its own wait (none for one never read) */
    mutating func switchServer(from old: String, to new: String) {
        if !old.isEmpty { waits[old] = schedule }
        schedule = waits.removeValue(forKey: new) ?? Schedule()
    }

    /** The schedule of a server: the current one's, or one used before */
    public mutating func withSchedule(of url: String, _ change: (inout Schedule) -> Void) {
        if url == settings.url {
            change(&schedule)
        } else {
            var s = waits[url] ?? Schedule()
            change(&s)
            waits[url] = s
        }
    }

    /** Saves the server and (when given) its token: persist, then apply. The token goes to the keychain only, never to a file or a
     * log; each saved token gets an item of its own, which only the settings file names, so the save takes effect when the file is
     * written */
    public mutating func save(url: String, token: String?, demo: Bool, keep: Keep) throws {
        apply(try State.persist(settings: settings, hasToken: hasToken, url: url, token: token, demo: demo, keep: keep))
    }

    /** Forgets the token: persist, then apply */
    @discardableResult
    public mutating func removeToken(keep: Keep) throws -> Removal {
        let saved = try State.persistRemoval(settings: settings, kept: keptItems, keep: keep)
        apply(saved)
        keptItems = saved.kept
        return saved.removal
    }

    /** A save written to the keychain and the settings file, to be applied to the state */
    public struct Saved {
        public let old: Settings
        public let next: Settings
        /** A new token was stored */
        public let newEntry: Bool
        public let hasToken: Bool
        /** A removal's: the items that couldn't be deleted (the old token's, and ones left before) */
        public var kept: [KeptItem] = []
        /** A removal's outcome */
        public var removal = Removal.gone
    }

    /** Writes a save to the keychain and the settings file (no state is touched: this can take its time, outside any lock) */
    public static func persist(settings old: Settings, hasToken: Bool, url rawURL: String, token rawToken: String?, demo: Bool,
                               keep: Keep) throws -> Saved {
        let url: String
        if rawURL.trimmingCharacters(in: .whitespaces).isEmpty {
            url = ""
        } else {
            guard let u = normalizeBaseURL(rawURL) else { throw SaveError("Enter an https:// address with the host name only (no path)") }
            url = u
        }
        var token = rawToken?.trimmingCharacters(in: .whitespacesAndNewlines)
        if token?.isEmpty == true { token = nil }
        if token != nil && url.isEmpty { throw SaveError("Enter the server the token is for") }
        let sameServer = url == old.url
        if !demo && (url.isEmpty || (token == nil && !(sameServer && hasToken))) {
            throw SaveError("Enter the server and its read token, or choose the sample")
        }
        // The same token for the same server again: nothing to store, and what is shown stays
        if let t = token, sameServer, keep.read(old) == t { token = nil }
        var slot: UInt64 = sameServer ? old.tokenSlot : 0
        if let t = token {
            // A slot no item of this server has (and never the one in use), so storing can't touch the token in use
            guard let free = (0..<8).lazy.map({ _ in keep.newSlot() }).first(where: { n in
                n != 0 && !(url == old.url && n == old.tokenSlot) && !keep.has(origin: url, slot: n)
            }) else { throw SaveError("Couldn't find a free place for the token") }
            try keep.store(origin: url, slot: free, token: t)
            slot = free
        }
        // The prefs as they were: a save of the server is never a change of the look
        let next = Settings(url: url, demo: demo, tokenSlot: slot, prefs: old.prefs)
        let newEntry = token != nil
        do {
            try keep.write(next)
        } catch {
            // The old settings and token stay as they were; the new item goes
            if newEntry { try? keep.delete(origin: next.url, slot: slot) }
            throw error
        }
        // The old item is no longer named
        if (old.url, old.tokenSlot) != (next.url, slot) { try? keep.delete(origin: old.url, slot: old.tokenSlot) }
        // Asked of the keychain itself (never a guess made before it answered)
        return Saved(old: old, next: next, newEntry: newEntry, hasToken: keep.read(next) != nil)
    }

    /** Writes a removal: the settings stop naming the token first, then its item goes (tried twice), and items left by earlier
     * removals are tried again */
    public static func persistRemoval(settings old: Settings, kept before: [KeptItem] = [], keep: Keep) throws -> Saved {
        var next = old
        next.tokenSlot = 0
        try keep.write(next)
        // Each tried twice; an item that stays is never read again (no settings name it)
        let gone = { (e: KeptItem) in
            (try? keep.delete(origin: e.origin, slot: e.slot)) != nil || (try? keep.delete(origin: e.origin, slot: e.slot)) != nil
        }
        var all = before
        if old.tokenSlot != 0 { all.append(KeptItem(origin: old.url, slot: old.tokenSlot)) }
        var saved = Saved(old: old, next: next, newEntry: false, hasToken: false)
        saved.kept = all.filter { !gone($0) }
        saved.removal = all.isEmpty ? .nothing : saved.kept.isEmpty ? .gone : .kept
        return saved
    }

    /** Applies a written save to the state (brief: the reader's results meanwhile are kept, and a read started before is not taken
     * when the server or the token changed) */
    public mutating func apply(_ saved: Saved) {
        let newServer = saved.old.url != saved.next.url
        if newServer { switchServer(from: saved.old.url, to: saved.next.url) }
        // A new token: the wait is cut back to 5 minutes after the server's last read (failures were likely the old token's)
        if saved.newEntry { schedule.newToken() }
        let removed = saved.old.tokenSlot != 0 && saved.next.tokenSlot == 0
        let newSource = newServer || saved.newEntry || removed || hasToken != saved.hasToken
        // The prefs stay the state's own: ones changed while the save was written are not taken back (their own write follows)
        let prefs = settings.prefs
        settings = saved.next
        settings.prefs = prefs
        hasToken = saved.hasToken
        if newSource { startOver() }
    }

    /** What a read brought, applied to the state of the generation it was started in (`body`: the view as the server sent it) */
    public mutating func take(_ result: Result<View?, ReadError>, now: Int64, mono: Int64, body: JSON? = nil) {
        switch result {
        case .success(let view?):
            // A view older than the one shown (it arrived late, or the server read an earlier copy) is not shown, as on the widget
            if self.view.map({ view.dataVersion >= $0.dataVersion }) ?? true {
                self.view = view
                self.body = body
            }
            error = nil
            fetchedAt = now
            cachedAt = nil
            schedule.succeeded(mono)
        case .success(nil):
            // A view the widget would refuse isn't shown either: the last one stays, and the error says why
            error = ReadError.badBody.text
            schedule.failed(mono)
        case .failure(let e):
            error = e.text
            schedule.failed(mono)
        }
    }

    /** The line under the card: where the values come from and how old they are; and whether it warns */
    public func footer(now: Int64) -> (String, Bool) {
        switch mode {
        case .demo:
            // A sample of values that couldn't be updated says so, as the widget does
            if let t = demoCachedAt(settings.prefs.demoScenario, Double(now)) { return (cachedNote(t, Double(now)), true) }
            return ("Sample data (Settings to connect)", false)
        case .setup: return (ReadError.notSetUp.text, true)
        case .live:
            // The values saved before, until a read brings new ones (a failed read keeps them, with this note)
            if let t = cachedAt { return (cachedNote(t, Double(now)), true) }
            if let e = error { return ("⚠ \(e)", true) }
            guard let at = fetchedAt else { return ("Reading…", false) }
            let minutes = Int64((Double(now - at) / 60_000).rounded(.down))
            return (minutes < 1 ? "Read just now" : "Read \(minutes) min ago", false)
        }
    }
}
