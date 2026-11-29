// The widget's snapshot (~/Library/Application Support/Headroom/widget.json): written when what the app shows changes, never on a
// tick, and the widget told to draw again only then. The widget reads that file only (it has no network and no token).

import Foundation
import HeadroomKit
import WidgetKit

/** New values are drawn this soon at most (the iPhone widget's own refresh); WidgetKit allows a widget a limited number of reloads a
 * day. Connecting, a failed read and the like are drawn at once */
private let RELOAD_GAP_S = 15 * 60.0

final class WidgetFeed {
    private let url = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
        .appendingPathComponent("Headroom").appendingPathComponent(WIDGET_FILE)
    /** The writes, one at a time, off the main thread */
    private let queue = DispatchQueue(label: "Headroom widget")
    /** What the file holds (main thread only, as the rest): read once at start, then what was written */
    private var last: WidgetSnapshot?
    private var lastReload: Date?
    /** A reload waiting for its time, and its number (a reload meanwhile makes it needless) */
    private var waiting = false
    private var reloads = 0

    init() {
        last = url.flatMap { WidgetSnapshot.read(from: $0) }
    }

    /** Writes what the app shows now when the widget would draw something else */
    func update(_ app: AppState) {
        let state = app.with { $0 }
        // The Overview's weekly series for this view (read only while the Overview was open)
        let series = state.mode == .live ? state.view.map { Weekly.shown(app, $0).0 } ?? [] : []
        guard let next = WidgetSnapshot.of(state, series: series, previous: last) else { return }
        if let last, next.sameShown(as: last) { return }
        // Only new values (the same mode, still read): drawn within RELOAD_GAP_S
        let urgent = last.map { $0.mode != next.mode || $0.stale != next.stale || ($0.view == nil) != (next.view == nil) || $0.error != next.error } ?? true
        write(next, urgent: urgent)
    }

    /** The app is quitting: the widget says its values are the last ones read (waits for the write) */
    func quit() {
        guard let last, last.mode == .live, last.view != nil, !last.stale, let url else { return }
        let snapshot = last.quitting
        self.last = snapshot
        let written = queue.sync { (try? snapshot.write(to: url)) != nil }
        if written { WidgetCenter.shared.reloadAllTimelines() }
    }

    private func write(_ snapshot: WidgetSnapshot, urgent: Bool) {
        guard let url else { return }
        last = snapshot
        queue.async {
            let written = (try? snapshot.write(to: url)) != nil
            DispatchQueue.main.async {
                if written {
                    self.reload(urgent: urgent)
                } else if self.last == snapshot {
                    // Tried again with the next change
                    self.last = nil
                }
            }
        }
    }

    /** Has the widget draw the file again: now, or when RELOAD_GAP_S has passed since the last time */
    private func reload(urgent: Bool) {
        let since = lastReload.map { Date().timeIntervalSince($0) } ?? .infinity
        if urgent || since >= RELOAD_GAP_S {
            reloads += 1
            waiting = false
            lastReload = Date()
            WidgetCenter.shared.reloadAllTimelines()
            return
        }
        if waiting { return }
        waiting = true
        let mine = reloads
        DispatchQueue.main.asyncAfter(deadline: .now() + (RELOAD_GAP_S - since)) { [weak self] in
            guard let self, self.waiting, self.reloads == mine else { return }
            self.reload(urgent: true)
        }
    }
}
