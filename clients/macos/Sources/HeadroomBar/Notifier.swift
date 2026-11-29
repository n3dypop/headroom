// Notifications on this Mac, as the widget tells them (HeadroomKit's Notify.swift), in live mode only:
// - limit alerts: the server's events, read right after each successful read of the view (no reads of their own), from where the
//   last read stopped; the first read for a server and token only marks where that is (what happened before isn't told)
// - time reminders: planned from each view read; one timer, for the earliest, only while one is planned; each shown once
// They need Headroom.app: without an app bundle (swift run) the system has no app to show them for, so they are off. What was told
// and planned is kept in ~/Library/Application Support/Headroom/notify.json, beside the settings (never a token). The state is used
// on the main thread; the events are read and the file is written off it.

import AppKit
import Foundation
import HeadroomKit
import UserNotifications

final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    /** Whether this copy runs from Headroom.app (notifications need its bundle) */
    static let available = Bundle.main.bundleIdentifier != nil

    private let app: AppState
    private var state = NotifyState()
    /** The events are read here, one read at a time */
    private let reading = DispatchQueue(label: "Headroom events")
    private var readBusy = false
    /** The file is written here, in order */
    private let writing = DispatchQueue(label: "Headroom notify state")
    private var written: JSON?
    /** Set only while a reminder is planned */
    private var timer: DispatchSourceTimer?
    private var timerAt: Double?
    /** Authorization was asked for in this run */
    private var asked = false
    /** Told (on the main thread) when a notification is clicked */
    var onOpen: (() -> Void)?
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
        }
        UNUserNotificationCenter.current().delegate = self
    }

    /** The settings a state is for: the server and the token's keychain item (a new token starts afresh) */
    private static func key(_ s: Settings) -> String {
        "\(s.url)#\(s.tokenSlot)"
    }

    /** The settings, the view and the generation in live mode; nil otherwise */
    private func live() -> (settings: Settings, view: View?, generation: UInt64)? {
        app.with { s in s.mode == .live ? (s.settings, s.view, s.generation) : nil }
    }

    // MARK: After a read of the view

    /** A view was read for these settings (on the reading thread): the reminders are planned again, and the events read */
    func viewRead(generation: UInt64, settings: Settings, token: String) {
        guard Self.available else { return }
        DispatchQueue.main.async { [self] in
            guard let now = live(), now.generation == generation, now.settings.sameToken(as: settings), let view = now.view else { return }
            let prefs = now.settings.prefs
            use(Self.key(settings))
            if prefs.notifyAlerts || prefs.notifyReminders { askOnce() }
            replan(view, prefs, generation)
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
        if readBusy { return }
        readBusy = true
        let cursor = state.cursor
        let key = Self.key(settings)
        reading.async { [self] in
            let after = UInt64(Swift.max(0, cursor ?? 0))
            let events = (try? readEvents(base: settings.url, token: token, after: after).get()).flatMap(sanitizeEvents)
            DispatchQueue.main.async { [self] in
                readBusy = false
                // A failed read changes nothing (the cursor stays)
                guard let events, let now = live(), now.generation == generation, now.settings.prefs.notifyAlerts,
                      state.key == key, state.cursor == cursor else { return }
                let notes = state.take(events, view: now.view, now: Double(nowMs()), tz: TimeZone.current,
                                       times: now.settings.prefs.notifyReminders)
                save()
                for n in notes {
                    post(id: "headroom.alert.\(Int64(n.alerts.first?.seq ?? 0))", title: n.title, body: n.body, provider: n.provider)
                }
            }
        }
    }

    /** The reminders planned from the view (or dropped while they are off), those due shown, and the timer set for the next */
    private func replan(_ view: View, _ prefs: Prefs, _ generation: UInt64) {
        let now = Double(nowMs())
        if prefs.notifyReminders {
            state.plan(reminderPlan(view, now, TimeZone.current), now: now, gen: generationMark(generation))
        } else {
            state.dropPlanned(now: now)
        }
        fireDue()
    }

    /** Shows the reminders due (each once) and sets the timer for the next one */
    private func fireDue() {
        guard let now = live(), now.settings.prefs.notifyReminders, state.key == Self.key(now.settings) else {
            setTimer(nil)
            return
        }
        let t = Double(nowMs())
        let due = state.fireDue(now: t)
        if !due.isEmpty {
            save()
            // The words worked out again now (a run-out shown late says the minutes left now)
            let plan = now.view.map { reminderPlan($0, t, TimeZone.current) } ?? []
            for r in due {
                let text = state.text(of: r, in: plan)
                post(id: r.id, title: text.title, body: text.body, provider: r.provider)
            }
        }
        setTimer(state.nextFireAt)
    }

    /** One timer, at the time of the next reminder (on the wall clock, so a Mac asleep meanwhile shows it on waking); none when none is
     * planned */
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
            self.fireDue()
        }
        timer = t
        t.resume()
    }

    // MARK: Settings and switches

    /** The settings or the switches may have changed (on the main thread): other settings start afresh; reminders turned off go;
     * alerts turned off forget the cursor; outside live mode nothing waits */
    func settingsChanged() {
        guard Self.available else { return }
        guard let now = live() else {
            setTimer(nil)
            return
        }
        let prefs = now.settings.prefs
        let before = state
        use(Self.key(now.settings))
        if !prefs.notifyAlerts { state.stopAlerts() }
        if prefs.notifyAlerts || prefs.notifyReminders { askOnce() }
        if prefs.notifyReminders, let view = now.view {
            // Planned from the view shown (turned on again, a view read meanwhile)
            replan(view, prefs, now.generation)
        } else if !prefs.notifyReminders {
            state.dropPlanned(now: Double(nowMs()))
            setTimer(nil)
        } else {
            fireDue()
        }
        if state != before { save() }
    }

    /** A fresh state for other settings (cursor unset) */
    private func use(_ key: String) {
        if state.key == key { return }
        state = NotifyState(key: key)
        setTimer(nil)
    }

    /** Writes the state when it changed (off the main thread, in order) */
    private func save() {
        let json = state.json
        if json == written { return }
        written = json
        guard let url = Self.fileURL, let data = try? JSONSerialization.data(withJSONObject: json.foundation, options: [.sortedKeys]) else { return }
        writing.async {
            try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? data.write(to: url, options: .atomic)
        }
    }

    /** Waits for the writes asked for so far (before quitting) */
    func finishSaving() {
        writing.sync {}
    }

    // MARK: The system's notifications

    /** Asks once a run whether Headroom may notify (the system asks the user only the first time) */
    func askOnce() {
        guard Self.available, !asked else { return }
        asked = true
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { [weak self] _, _ in
            DispatchQueue.main.async { self?.onAuthorization?() }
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

    /** One notification, grouped by provider */
    private func post(id: String, title: String, body: String, provider: String?) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        content.threadIdentifier = "headroom.\(provider ?? "all")"
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { _ in }
    }

    /** Shown also while Headroom is the active app */
    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .list, .sound])
    }

    /** A click opens Headroom's window at the Overview */
    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler completionHandler: @escaping () -> Void) {
        if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
            DispatchQueue.main.async { [weak self] in self?.onOpen?() }
        }
        completionHandler()
    }
}
