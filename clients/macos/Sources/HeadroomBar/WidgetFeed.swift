// The widget's snapshot (~/Library/Application Support/Headroom/widget.json): written when what the widget would draw changes (and the
// time of the read, every 10 minutes, so the widget can tell the app still reads), never on a tick, and the widget told to draw again
// only then. While a large widget is placed, the weekly series its chart draws are read too. The widget reads that file only (it has no
// network and no token).

import AppKit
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
    /** Whether a large widget is placed (its chart wants the weekly series), and when that was last asked */
    private var largePlaced = false
    private var askedAt: Date?
    /** The icons the app last read (a change is drawn at once) */
    private var iconsSeen: String?

    private enum Reload {
        case not, soon, now
    }

    init() {
        last = url.flatMap { WidgetSnapshot.read(from: $0) }
    }

    /** Writes what the app shows now when the widget would draw something else */
    func update(_ app: AppState) {
        let state = app.with { $0 }
        if state.mode == .live && state.view != nil { wantSeries(app) }
        // The weekly series read for this view (by the Overview, or for a large widget)
        let series = state.mode == .live ? state.view.map { Weekly.shown(app, $0).0 } ?? [] : []
        guard let next = WidgetSnapshot.of(state, series: series, previous: last) else { return }
        let (due, urgent) = next.change(from: last, now: Date().timeIntervalSince1970 * 1000)
        if !due { return }
        // Only the time of the read, while the widget still takes the values as current: written, not drawn
        let drawn = last.map { !next.sameShown(as: $0) } ?? true
        write(next, urgent ? .now : drawn ? .soon : .not)
    }

    /** The app read the icons again (its window opened): the widget draws them at once when they changed */
    func iconsRead(_ icons: ProviderIcons) {
        let seen = PROVIDER_ORDER.map { p in
            [icons.first[p], icons.second[p]].map { $0.map { "\($0.size.width)x\($0.size.height)" } ?? "-" }.joined(separator: "/")
        }.joined(separator: ",")
        if seen == iconsSeen { return }
        iconsSeen = seen
        reload(urgent: true)
    }

    /** The app is quitting: the widget says its values are the last ones read (waits for the write) */
    func quit() {
        guard let last, last.mode == .live, last.view != nil, !last.stale, let url else { return }
        let snapshot = last.quitting
        self.last = snapshot
        let written = queue.sync { (try? snapshot.write(to: url)) != nil }
        if written { WidgetCenter.shared.reloadAllTimelines() }
    }

    /** While a large widget is placed, the weekly series are read on their own schedule (5 minutes at least between reads). Which
     * widgets are placed is asked once a minute at most */
    private func wantSeries(_ app: AppState) {
        if largePlaced { Weekly.want(app, forWidget: true) }
        if let at = askedAt, Date().timeIntervalSince(at) < 60 { return }
        askedAt = Date()
        WidgetCenter.shared.getCurrentConfigurations { result in
            let large = (try? result.get())?.contains { $0.family == .systemLarge } ?? false
            DispatchQueue.main.async {
                let was = self.largePlaced
                self.largePlaced = large
                if large && !was { Weekly.want(app, forWidget: true) }
            }
        }
    }

    private func write(_ snapshot: WidgetSnapshot, _ reload: Reload) {
        guard let url else { return }
        last = snapshot
        queue.async {
            let written = (try? snapshot.write(to: url)) != nil
            DispatchQueue.main.async {
                if written {
                    if reload != .not { self.reload(urgent: reload == .now) }
                } else if self.last == snapshot {
                    // Tried again with the next change
                    self.last = nil
                }
            }
        }
    }

    /** Has the widget draw the file again: now, or when RELOAD_GAP_S has passed since the last time (by the clock: a Mac asleep
     * meanwhile doesn't hold it up) */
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
        DispatchQueue.main.asyncAfter(wallDeadline: .now() + (RELOAD_GAP_S - since)) { [weak self] in
            guard let self, self.waiting, self.reloads == mine else { return }
            self.reload(urgent: true)
        }
    }
}
