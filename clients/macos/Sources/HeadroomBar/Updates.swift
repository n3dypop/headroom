// The update notice, while "Check for new versions" is on: GitHub's latest release is asked once a day at most (on the app's own
// turns: its start, each turn of the reader, waking; also when the switch is turned on, unless it asked less than an hour before),
// never with the server's token or anything about the user. A newer version
// is told once and offered in the menu bar's menu, where choosing it installs it (SelfUpdate.swift). Only Headroom.app has a version
// to compare (a bare build never asks).

import AppKit
import Foundation
import HeadroomKit

/** Takes the answer up to MAX_RELEASE_BYTES and refuses redirects; `done` gets the release's version (nil when it isn't one) */
private final class ReleaseReading: NSObject, URLSessionDataDelegate {
    private var body = Data()
    private var refused = false
    private let done: (Version?) -> Void

    init(done: @escaping (Version?) -> Void) {
        self.done = done
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let http = response as? HTTPURLResponse, http.statusCode == 200, http.expectedContentLength <= Int64(MAX_RELEASE_BYTES) else {
            refused = true
            return completionHandler(.cancel)
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        body.append(data)
        if body.count > MAX_RELEASE_BYTES {
            refused = true
            body = Data()
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let ok = !refused && error == nil && (task.response as? HTTPURLResponse)?.statusCode == 200
        done(ok ? JSON.parse(body).flatMap(releaseVersion) : nil)
    }
}

/** One GET of the latest release (its own request: no token, no server, a generic User-Agent); `done` on the main thread */
private func readLatestRelease(_ done: @escaping (Version?) -> Void) {
    guard let url = URL(string: LATEST_RELEASE_URL), url.scheme == "https" else { return done(nil) }
    var request = URLRequest(url: url)
    request.httpMethod = "GET"
    request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
    request.setValue("headroom-desktop", forHTTPHeaderField: "User-Agent")
    let config = URLSessionConfiguration.ephemeral
    config.timeoutIntervalForRequest = 20
    config.timeoutIntervalForResource = 20
    config.httpCookieStorage = nil
    config.httpShouldSetCookies = false
    config.urlCache = nil
    config.urlCredentialStorage = nil
    let session = URLSession(configuration: config, delegate: ReleaseReading { version in
        DispatchQueue.main.async { done(version) }
    }, delegateQueue: nil)
    session.dataTask(with: request).resume()
    session.finishTasksAndInvalidate()
}

/** Asks for new versions while the switch is on (main thread only) */
final class Updates {
    /** The app's own version (Headroom.app's CFBundleShortVersionString); nil for a bare build */
    static let current: Version? = (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String).flatMap { Version($0) }

    private let app: AppState
    private let notifier: Notifier
    private static let file = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
        .appendingPathComponent("Headroom").appendingPathComponent(UPDATE_FILE)
    private var state: UpdateState
    private var busy = false
    /** The version being installed (Update chosen in the menu) */
    private(set) var installing: Version?
    /** The version a try to install failed for, and why */
    private var failure: (v: Version, why: String)?
    /** Why the last try to install the version offered failed */
    var failed: String? {
        guard let failure, failure.v == offered else { return nil }
        return failure.why
    }
    private var wasOn: Bool
    /** Told when the version offered may have changed */
    var onChange: (() -> Void)?

    init(app: AppState, notifier: Notifier) {
        self.app = app
        self.notifier = notifier
        state = Self.file.flatMap { try? Data(contentsOf: $0) }.map { UpdateState(data: $0) } ?? UpdateState()
        wasOn = app.with { $0.settings.prefs.checkUpdates }
    }

    private var on: Bool {
        app.with { $0.settings.prefs.checkUpdates }
    }

    /** The version the menu offers: the switch on, and newer than this app */
    var offered: Version? {
        guard on, let current = Self.current else { return nil }
        return state.available(current)
    }

    /** Asks GitHub when it is time (the last time `age` ago or more); called on the app's own turns, so no timer of its own */
    func check(age: Double = UPDATE_CHECK_MS) {
        guard on, let current = Self.current, !busy, state.due(now: Double(nowMs()), age: age) else { return }
        busy = true
        readLatestRelease { [self] version in
            busy = false
            // A failure counts as the day's check (tried again the next day), and says nothing
            var next = state
            next.took(version, now: Double(nowMs()))
            save(next)
            onChange?()
            // Told once: marked so only when its notification was shown (a refusal, or the switch turned off meanwhile, tells it
            // with a later check)
            guard on, let tell = state.toTell(current) else { return }
            notifier.tellUpdate(tell) { [self] shown in
                guard shown else { return }
                var told = state
                told.didTell(tell)
                save(told)
                // Turned off while it was being shown: it goes
                if !on { notifier.forgetUpdate(tell) }
            }
        }
    }

    /** The prefs changed: turned on, asks at once when the last time is an hour old; turned off, the notice goes (the menu item
     * and the notification) */
    func prefsChanged() {
        let now = on
        if now == wasOn { return }
        wasOn = now
        if now {
            check(age: UPDATE_TURNED_ON_MS)
        } else {
            for v in [state.told, state.newest].compactMap({ $0 }) { notifier.forgetUpdate(v) }
        }
        onChange?()
    }

    /** Written when it changed only */
    private func save(_ next: UpdateState) {
        if next == state { return }
        state = next
        guard let file = Self.file else { return }
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? Data(next.json.text.utf8).write(to: file, options: .atomic)
    }

    /** Update chosen in the menu: installs version `v` while it is offered, off the main thread. Once it is in place the app
     * starts again from it; when it couldn't be, a notification says why */
    func install(_ v: Version) {
        guard installing == nil, offered == v else { return }
        installing = v
        failure = nil
        onChange?()
        DispatchQueue.global(qos: .userInitiated).async { [self] in
            let result = SelfUpdate.install(v)
            DispatchQueue.main.async { [self] in
                installing = nil
                switch result {
                case .success(let app):
                    if SelfUpdate.startAgain(app) {
                        NSApp.terminate(nil)
                        return
                    }
                    failure = (v, "It is installed, and starts the next time Headroom starts.")
                    notifier.tellUpdateFailed(v, failure!.why)
                case .failure(let why):
                    failure = (v, why.says)
                    notifier.tellUpdateFailed(v, why.says)
                }
                onChange?()
            }
        }
    }

    /** Opens a version's release page in the default browser */
    static func open(_ v: Version) {
        if let url = URL(string: releasePage(v)) { NSWorkspace.shared.open(url) }
    }
}
