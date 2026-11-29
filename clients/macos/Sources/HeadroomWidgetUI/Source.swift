// What the widget draws from: the app's snapshot (widget.json) and the providers' icons, both read from the app's folder in the
// user's own Library (the widget's sandbox lets it read that folder, nothing else). Each page is HeadroomKit's own model at a time.

import AppKit
import Foundation
import HeadroomKit

/** ~/Library/Application Support/Headroom/ of the user, also inside the sandbox (whose home is its container) */
public func headroomFolder() -> URL {
    var home = NSHomeDirectory()
    if let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir { home = String(cString: dir) }
    return URL(fileURLWithPath: home).appendingPathComponent("Library/Application Support/Headroom", isDirectory: true)
}

/** One page of the widget at one time */
public struct WidgetPage {
    public enum Content {
        /** A short text in the middle (nothing set yet, an error) */
        case message(String)
        case home(HomeLayout)
    }

    public let content: Content
    /** The providers' icons (a provider without one is drawn with its letters) */
    public let icons: [String: NSImage]

    /** Times within the page's life when it changes on its own (milliseconds) */
    public var outs: [Double] {
        if case .home(let l) = content { return l.outs }
        return []
    }
}

/** The models set the time zone they read times in: one page is made at a time */
private let making = NSLock()

public struct WidgetSource {
    public let snapshot: WidgetSnapshot?
    public let icons: [String: NSImage]

    public init(snapshot: WidgetSnapshot?, icons: [String: NSImage] = [:]) {
        self.snapshot = snapshot
        self.icons = icons
    }

    /** The snapshot and the icons in a folder (the app's, by default) */
    public static func load(from folder: URL = headroomFolder()) -> WidgetSource {
        let snapshot = WidgetSnapshot.read(from: folder.appendingPathComponent(WIDGET_FILE))
        var icons: [String: NSImage] = [:]
        for p in PROVIDER_ORDER {
            let alt = snapshot?.altIcons.contains(p) == true ? icon(folder, p, alt: true) : nil
            if let i = alt ?? icon(folder, p, alt: false) { icons[p] = i }
        }
        return WidgetSource(snapshot: snapshot, icons: icons)
    }

    /** An icon: a PNG of MAX_ICON_BYTES at most, as the app reads them */
    private static func icon(_ folder: URL, _ provider: String, alt: Bool) -> NSImage? {
        let url = folder.appendingPathComponent("icons/\(alt ? "alt/" : "")\(provider).png")
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              let bytes = attributes[.size] as? NSNumber, bytes.intValue <= MAX_ICON_BYTES,
              let data = try? Data(contentsOf: url), usableIcon(data),
              let image = NSImage(data: data), image.size.width > 0, image.size.height > 0
        else { return nil }
        return image
    }

    /** The page of a size at a time. `preview` (the widget gallery): the sample when nothing is set yet */
    public func page(_ size: HomeSize, width: Double, height: Double, at date: Date, preview: Bool = false) -> WidgetPage {
        making.lock()
        defer { making.unlock() }
        let now = (date.timeIntervalSince1970 * 1000).rounded(.down)
        let tz = TimeZone.current
        let slot = iconSlot(PROVIDER_ORDER.map { p in icons[p].map { Double($0.size.width / $0.size.height) } })
        func message(_ text: String) -> WidgetPage {
            WidgetPage(content: .message(text), icons: icons)
        }
        func home(_ layout: HomeLayout) -> WidgetPage {
            WidgetPage(content: .home(layout), icons: icons)
        }
        func sample() -> WidgetPage {
            guard let view = sanitizeView(demoBody(now)) else { return message("Open Headroom to connect") }
            return home(homeLayout(view, size: size, width: width, height: height, now: now, tz: tz, series: demoSeries(view, now), demo: true,
                                   iconSlot: slot))
        }
        guard let s = snapshot, s.mode != .setup else { return preview ? sample() : message("Open Headroom to connect") }
        if s.mode == .sample { return sample() }
        guard let body = s.view else { return message(s.error ?? "No data yet") }
        guard let view = sanitizeView(body) else { return message("Open Headroom to connect") }
        return home(homeLayout(view, size: size, width: width, height: height, now: now, tz: tz, series: s.weekly(view, now: now),
                               cached: s.stale, cachedAt: s.readAt, iconSlot: slot))
    }
}
