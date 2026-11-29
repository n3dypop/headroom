// The widget's snapshot (~/Library/Application Support/Headroom/widget.json): written when what the app shows changes, never on a
// tick, and the widget told to draw again only then. The widget reads that file only (it has no network and no token).

import Foundation
import HeadroomKit
import WidgetKit

final class WidgetFeed {
    private let url = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
        .appendingPathComponent("Headroom").appendingPathComponent(WIDGET_FILE)
    /** The writes, one at a time, off the main thread */
    private let queue = DispatchQueue(label: "Headroom widget")
    /** What the file holds (main thread only): read once at start, then what was written */
    private var last: WidgetSnapshot?

    init() {
        last = url.flatMap { WidgetSnapshot.read(from: $0) }
    }

    /** Writes what the app shows now when the widget would draw something else (main thread) */
    func update(_ app: AppState) {
        let state = app.with { $0 }
        // The Overview's weekly series for this view (read only while the Overview was open)
        let series = state.mode == .live ? state.view.map { Weekly.shown(app, $0).0 } ?? [] : []
        guard let next = WidgetSnapshot.of(state, series: series, previous: last) else { return }
        if let last, next.sameShown(as: last) { return }
        write(next)
    }

    /** The app is quitting: the widget says its values are the last ones read (waits for the write) */
    func quit() {
        guard let last, last.mode == .live, last.view != nil, !last.stale, let url else { return }
        let snapshot = last.quitting
        self.last = snapshot
        let written = queue.sync { (try? snapshot.write(to: url)) != nil }
        if written { WidgetCenter.shared.reloadAllTimelines() }
    }

    private func write(_ snapshot: WidgetSnapshot) {
        guard let url else { return }
        last = snapshot
        queue.async {
            let written = (try? snapshot.write(to: url)) != nil
            DispatchQueue.main.async {
                if written {
                    WidgetCenter.shared.reloadAllTimelines()
                } else if self.last == snapshot {
                    // Tried again with the next change
                    self.last = nil
                }
            }
        }
    }
}
