// Notifications on this Mac, as the widget tells them (HeadroomKit's Notify.swift), in live mode only:
// - limit alerts: the server's events, read right after each successful read of the view (no reads of their own), from where the
//   last read stopped; the first read for a server and token only marks where that is (what happened before isn't told)
// - time reminders: planned from each view read; one timer, for the earliest, only while one is planned; each shown once, and only
//   within REMINDER_WAIT_MS of its time (one overdue longer, as after a night asleep, goes unshown)
// Nothing is shown before the system has answered whether Headroom may notify. Outside live mode the cursor is forgotten and nothing
// is planned, so coming back never tells what happened meanwhile. They need Headroom.app: without an app bundle (swift run) the
// system has no app to show them for, so they are off. What was told and planned is kept in
// ~/Library/Application Support/Headroom/notify.json, beside the settings (never a token). The state is used on the main thread; the
// events are read and the file is written off it.

import AppKit
import Foundation
import HeadroomKit
import UserNotifications

/** The largest whole number a double holds exactly (an event number is never larger) */
private let SAFE = 9_007_199_254_740_991.0

final class Notifier: NSObject {
    /** Whether this copy runs from Headroom.app (notifications need its bundle) */
    static let available = Bundle.main.bundleIdentifier != nil

    private let app: AppState
    private var state = NotifyState()
    /** The events are read here, one read at a time; a read asked for while one is under way follows it */
    private let reading = DispatchQueue(label: "Headroom events")
    private var readBusy = false
    private var readNext: (generation: UInt64, settings: Settings, token: String)?
    /** The file is written here, in order */
    private let writing = DispatchQueue(label: "Headroom notify state")
    private var written: JSON?
    /** The last write failed (used on the writing queue) */
    private var unsaved = false
    /** The data version of the view the reminders were last planned from */
    private var plannedVersion: UInt64?
    /** Set only while a reminder is planned */
    private var timer: DispatchSourceTimer?
    private var timerAt: Double?
    /** Authorization was asked for in this run */
    private var asked = false
    /** What the system said of notifying (nil until it has said) */
    private var authorization: UNAuthorizationStatus?
    /** Told (on the main thread) when the system has answered the request to notify */
    var onAuthorization: (() -> Void)?

    private static var fileURL: URL? {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
            .appendingPathComponent("Headroom").appendingPathComponent("notify.json")
    }

    init(app: AppState) {
        self.app = app
        super.init()
        guard Self.available else { return }
        // A small file, read at start as the settings are
        if let url = Self.fileURL, let data = try? Data(contentsOf: url) {
            state = NotifyState(json: JSON.parse(data))
            written = state.json
            // Those whose time came while the app wasn't running wait for the first view
            state.holdDue(now: Double(nowMs()))
        }
        readAuthorization()
    }

    private static func key(_ s: Settings) -> String {
        NotifyState.key(url: s.url, tokenSlot: s.tokenSlot)
    }

    /** The settings, the view and the generation in live mode; nil otherwise. The values saved before the app started are not a
     * view here: nothing is planned from them until a read */
    private func live() -> (settings: Settings, view: View?, generation: UInt64)? {
        app.with { s in s.mode == .live ? (s.settings, s.cachedAt == nil ? s.view : nil, s.generation) : nil }
    }

    /** Whether the system has answered (allowed or not): until then nothing is shown, as it would be lost */
    private var decided: Bool {
        authorization.map { $0 != .notDetermined } ?? false
    }

    // MARK: After a read of the view

    /** A view was read for these settings (on the reading thread): the reminders are planned again, and the events read */
    func viewRead(generation: UInt64, settings: Settings, token: String) {
        guard Self.available else { return }
        DispatchQueue.main.async { [self] in
            guard let now = live(), now.generation == generation, now.settings.sameToken(as: settings), now.view != nil else { return }
            let prefs = now.settings.prefs
            state.use(Self.key(settings))
            if prefs.notifyAlerts || prefs.notifyReminders { askOnce() }
            updateReminders()
            guard prefs.notifyAlerts else {
                state.stopAlerts()
                save()
                return
            }
            save()
            fetchEvents(generation: generation, settings: settings, token: token)
        }
    }

    /** Reads the events past the cursor (all of them the first time, to learn the last number), then tells what is new; only for
     * the generation and the cursor it was read for */
    private func fetchEvents(generation: UInt64, settings: Settings, token: String) {
        if readBusy {
            readNext = (generation, settings, token)
            return
        }
        readBusy = true
        let cursor = state.cursor
        let key = Self.key(settings)
        reading.async { [self] in
            let after = cursor.flatMap { $0 >= 0 && $0 <= SAFE ? UInt64($0) : nil } ?? 0
            let events = (try? readEvents(base: settings.url, token: token, after: after).get()).flatMap(sanitizeEvents)
            DispatchQueue.main.async { [self] in
                readBusy = false
                apply(events, generation: generation, key: key, cursor: cursor)
                // One asked for meanwhile (new settings' first read among them) is read now, not at the next view
                if let next = readNext {
                    readNext = nil
                    if let now = live(), now.generation == next.generation, now.settings.prefs.notifyAlerts {
                        fetchEvents(generation: next.generation, settings: next.settings, token: next.token)
                    }
                }
            }
        }
    }

    /** An events read taken, if it is still the one wanted. A failed read changes nothing (the cursor stays); nor does one that would
     * tell something before the system has answered */
    private func apply(_ events: Events?, generation: UInt64, key: String, cursor: Double?) {
        guard let events, let now = live(), now.generation == generation, now.settings.prefs.notifyAlerts,
              state.key == key, state.cursor == cursor, cursor == nil || decided else { return }
        let notes = state.take(events, view: now.view, now: Double(nowMs()), tz: TimeZone.current, times: now.settings.prefs.notifyReminders)
        save()
        for n in notes {
            post(id: "headroom.alert.\(state.mark).\(Int64(n.alerts.first?.seq ?? 0))", title: n.title, body: n.body, provider: n.provider)
        }
    }

    // MARK: Time reminders

    /** The time reminders brought up to date, from the view read, the timer, or a change of the switches alike: planned again from
     * the view when there is one (without one, those to come stay as they are), those overdue past REMINDER_WAIT_MS dropped unshown,
     * those due shown once the system has answered, and the timer set for the next */
    private func updateReminders() {
        guard let now = live(), state.key == Self.key(now.settings) else {
            setTimer(nil)
            return
        }
        let t = Double(nowMs())
        guard now.settings.prefs.notifyReminders else {
            state.dropPlanned(now: t)
            setTimer(nil)
            save()
            return
        }
        let plan = now.view.map { reminderPlan($0, t, TimeZone.current) }
        if let plan, let view = now.view {
            // A view not planned from before: a reminder long past its time (the Mac slept) is planned again only from one
            let fresh = plannedVersion != view.dataVersion
            plannedVersion = view.dataVersion
            // A provider whose account switched since a reset reminder was planned: that reminder was for the other account
            state.plan(plan, now: t, gen: generationMark(now.generation), switched: { r in
                guard let was = r.boundary, let current = view.boundary(r.provider) else { return false }
                return was != current
            }, fresh: fresh)
        }
        guard decided else {
            // Held until the system answers (then this runs again)
            state.prune(now: t)
            setTimer(nil)
            save()
            return
        }
        let due = state.fireDue(now: t)
        save()
        // The words worked out again now (a run-out says the minutes left now)
        for r in due {
            let text = state.text(of: r, in: plan ?? [])
            post(id: r.id, title: text.title, body: text.body, provider: r.provider)
        }
        setTimer(state.nextFireAt)
    }

    /** One timer, at the time of the next reminder (on the wall clock, so a Mac asleep meanwhile is woken to it on waking); none when
     * none is planned */
    private func setTimer(_ at: Double?) {
        if at == timerAt && (at == nil) == (timer == nil) { return }
        timer?.cancel()
        timer = nil
        timerAt = at
        guard let at else { return }
        let t = DispatchSource.makeTimerSource(queue: .main)
        let seconds = Swift.max(0, (at - Double(nowMs())) / 1000)
        t.schedule(wallDeadline: .now() + seconds, leeway: .seconds(1))
        t.setEventHandler { [weak self] in
            guard let self else { return }
            self.timer?.cancel()
            self.timer = nil
            self.timerAt = nil
            self.updateReminders()
        }
        timer = t
        t.resume()
    }

    // MARK: Settings and switches

    /** The settings or the switches may have changed (on the main thread): other settings start afresh; reminders turned off go;
     * alerts turned off forget the cursor; outside live mode (the sample, or not set up) both, so coming back tells nothing of the
     * meantime */
    func settingsChanged() {
        guard Self.available else { return }
        guard let now = live() else {
            state.stopAlerts()
            state.dropPlanned(now: Double(nowMs()))
            setTimer(nil)
            save()
            return
        }
        let prefs = now.settings.prefs
        state.use(Self.key(now.settings))
        if !prefs.notifyAlerts { state.stopAlerts() }
        if prefs.notifyAlerts || prefs.notifyReminders { askOnce() }
        updateReminders()
        save()
    }

    /** Writes the state when it changed (off the main thread, in order). One that fails is written again with the next save (each
     * read), and when the app quits */
    private func save() {
        let json = state.json
        if json == written { return }
        written = json
        guard let url = Self.fileURL, let data = try? JSONSerialization.data(withJSONObject: json.foundation, options: [.sortedKeys]) else { return }
        writing.async { [self] in
            do {
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: .atomic)
                unsaved = false
            } catch {
                unsaved = true
                // Not written after all: the next save writes it
                DispatchQueue.main.async { [self] in
                    if written == json { written = nil }
                }
            }
        }
    }

    /** Waits for the writes asked for so far (before quitting); one that failed is tried once more */
    func finishSaving() {
        guard Self.available else { return }
        if writing.sync(execute: { unsaved }) {
            written = nil
            save()
            writing.sync {}
        }
    }

    // MARK: The system's notifications

    /** Asks once a run whether Headroom may notify (the system asks the user only the first time); what is held is shown once it has
     * answered */
    func askOnce() {
        guard Self.available, !asked else { return }
        asked = true
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { [weak self] _, _ in
            DispatchQueue.main.async {
                self?.readAuthorization()
                self?.onAuthorization?()
            }
        }
    }

    /** What the system says of notifying, kept; the reminders held meanwhile are shown once it has answered */
    private func readAuthorization() {
        Self.authorization { [weak self] status in
            guard let self else { return }
            let was = self.decided
            self.authorization = status
            if !was && self.decided { self.updateReminders() }
        }
    }

    /** Whether the system lets Headroom notify (on the main thread; nil without Headroom.app) */
    static func authorization(_ done: @escaping (UNAuthorizationStatus?) -> Void) {
        guard available else { return done(nil) }
        UNUserNotificationCenter.current().getNotificationSettings { s in
            let status = s.authorizationStatus
            DispatchQueue.main.async { done(status) }
        }
    }

    /** System Settings at Headroom's notifications (the list of apps when that can't be opened) */
    static func openSystemSettings() {
        let id = Bundle.main.bundleIdentifier ?? ""
        for s in ["x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=\(id)",
                  "x-apple.systempreferences:com.apple.preference.notifications"] {
            if let u = URL(string: s), NSWorkspace.shared.open(u) { return }
        }
    }

    /** A newer version is out (the update notice has its own switch, so this is shown whatever the alerts' are); `done` says, on
     * the main thread, whether the notification was shown (not when notifying isn't allowed) */
    func tellUpdate(_ v: Version, done: @escaping (Bool) -> Void) {
        guard Self.available else { return done(false) }
        asked = true
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { [weak self] granted, _ in
            DispatchQueue.main.async {
                guard let self else { return done(false) }
                self.readAuthorization()
                self.onAuthorization?()
                guard granted else { return done(false) }
                self.post(id: UPDATE_NOTICE + v.description, title: "Headroom v\(v) is available",
                          body: "Choose Update to v\(v) in Headroom's menu bar menu to install it, or click here to open its release page.",
                          provider: "update") { shown in
                    DispatchQueue.main.async { done(shown) }
                }
            }
        }
    }

    /** Version `v` couldn't be installed: why (a click opens its release page) */
    func tellUpdateFailed(_ v: Version, _ why: String) {
        guard Self.available else { return }
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { [weak self] granted, _ in
            DispatchQueue.main.async {
                guard let self, granted else { return }
                self.post(id: UPDATE_NOTICE + v.description, title: "Couldn't update to Headroom v\(v)",
                          body: "\(why) Click here to open its release page.", provider: "update")
            }
        }
    }

    /** The update notice of a version goes from Notification Center (the switch was turned off) */
    func forgetUpdate(_ v: Version) {
        guard Self.available else { return }
        let id = UPDATE_NOTICE + v.description
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [id])
        UNUserNotificationCenter.current().removePendingNotificationRequests(withIdentifiers: [id])
    }

    /** One notification, grouped by provider; `added` says whether the system took it */
    private func post(id: String, title: String, body: String, provider: String?, added: ((Bool) -> Void)? = nil) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        content.threadIdentifier = "headroom.\(provider ?? "all")"
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { error in
            added?(error == nil)
        }
    }
}

/** The update notice's identifier, before its version: a click on it opens that version's release page */
private let UPDATE_NOTICE = "headroom.update.v"

/** The notification center's delegate: set before the app finishes launching (so a click that started it is handled), and told
 * where to open once the app has its window. Shown also while Headroom is the active app; a click opens the Overview */
final class NotificationClicks: NSObject, UNUserNotificationCenterDelegate {
    /** A click came before the app could open its window */
    private var clicked = false
    /** Told (on the main thread) when a notification is clicked */
    var onOpen: (() -> Void)? {
        didSet {
            if clicked, let onOpen {
                clicked = false
                onOpen()
            }
        }
    }

    func install() {
        guard Notifier.available else { return }
        UNUserNotificationCenter.current().delegate = self
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .list, .sound])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler completionHandler: @escaping () -> Void) {
        let id = response.notification.request.identifier
        if response.actionIdentifier == UNNotificationDefaultActionIdentifier, id.hasPrefix(UPDATE_NOTICE),
           let v = Version(String(id.dropFirst(UPDATE_NOTICE.count))) {
            DispatchQueue.main.async { Updates.open(v) }
        } else if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                if let open = self.onOpen { open() } else { self.clicked = true }
            }
        }
        completionHandler()
    }
}
