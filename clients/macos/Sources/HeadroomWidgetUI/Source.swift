// What the widget draws from: the app's snapshot (widget.json) and the providers' icons, both read from the app's folder in the
// user's own Library (the widget's sandbox lets it read that file and the icons folder, nothing else). Each page is HeadroomKit's own
// model at a time.

import AppKit
import Foundation
import HeadroomKit
import ImageIO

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
/** Icons are kept at this many pixels at most on their longer side (about twice the largest they are drawn at) */
private let ICON_PIXELS = 48
private let NOT_CONNECTED = "Open Headroom to connect"

public struct WidgetSource {
    public let loaded: WidgetSnapshot.Loaded
    public let icons: [String: NSImage]

    public init(snapshot: WidgetSnapshot?, icons: [String: NSImage] = [:]) {
        self.init(loaded: snapshot.map(WidgetSnapshot.Loaded.snapshot) ?? WidgetSnapshot.Loaded.none, icons: icons)
    }

    public init(loaded: WidgetSnapshot.Loaded, icons: [String: NSImage] = [:]) {
        self.loaded = loaded
        self.icons = icons
    }

    /** The snapshot and the icons in a folder (the app's, by default) */
    public static func load(from folder: URL = headroomFolder()) -> WidgetSource {
        let loaded = WidgetSnapshot.load(from: folder.appendingPathComponent(WIDGET_FILE))
        var alt: [String] = []
        if case .snapshot(let s) = loaded { alt = s.altIcons }
        var icons: [String: NSImage] = [:]
        for p in PROVIDER_ORDER {
            let second = alt.contains(p) ? icon(folder, p, alt: true) : nil
            if let i = second ?? icon(folder, p, alt: false) { icons[p] = i }
        }
        return WidgetSource(loaded: loaded, icons: icons)
    }

    /** An icon: a PNG of MAX_ICON_BYTES at most, as the app reads them, made small (the widget keeps only what it draws) */
    private static func icon(_ folder: URL, _ provider: String, alt: Bool) -> NSImage? {
        let url = folder.appendingPathComponent("icons/\(alt ? "alt/" : "")\(provider).png")
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              let bytes = attributes[.size] as? NSNumber, bytes.intValue <= MAX_ICON_BYTES,
              let data = try? Data(contentsOf: url), usableIcon(data),
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                  kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: ICON_PIXELS,
                  kCGImageSourceCreateThumbnailWithTransform: true,
              ] as CFDictionary),
              image.width > 0, image.height > 0
        else { return nil }
        return NSImage(cgImage: image, size: NSSize(width: image.width, height: image.height))
    }

    /** The page of a size at a time; `builtAt` when the pages were made (whether the app still reads is judged then). `preview` (the
     * widget gallery): the sample when nothing is set yet */
    public func page(_ size: HomeSize, width: Double, height: Double, at date: Date, builtAt: Date? = nil, preview: Bool = false) -> WidgetPage {
        making.lock()
        defer { making.unlock() }
        let now = (date.timeIntervalSince1970 * 1000).rounded(.down)
        let built = ((builtAt ?? date).timeIntervalSince1970 * 1000).rounded(.down)
        let tz = TimeZone.current
        let slot = iconSlot(PROVIDER_ORDER.map { p in icons[p].map { Double($0.size.width / $0.size.height) } })
        func message(_ text: String) -> WidgetPage {
            WidgetPage(content: .message(text), icons: icons)
        }
        func home(_ layout: HomeLayout) -> WidgetPage {
            WidgetPage(content: .home(layout), icons: icons)
        }
        func sample(_ name: String = DEFAULT_DEMO) -> WidgetPage {
            guard let view = sanitizeView(demoBody(now, name)) else { return message(NOT_CONNECTED) }
            let saved = demoCachedAt(name, now)
            return home(homeLayout(view, size: size, width: width, height: height, now: now, tz: tz, series: demoSeries(view, now, name),
                                   cached: saved != nil, cachedAt: saved, demo: true, iconSlot: slot))
        }
        let s: WidgetSnapshot
        switch loaded {
        case .none: return preview ? sample() : message(NOT_CONNECTED)
        case .unreadable: return preview ? sample() : message("Can't read Headroom's data. Open Headroom")
        case .snapshot(let snapshot): s = snapshot
        }
        switch s.mode {
        case .setup: return preview ? sample() : message(NOT_CONNECTED)
        case .sample: return sample(s.sample)
        case .live: break
        }
        guard let body = s.view else { return message(s.error ?? "No data yet") }
        guard let view = sanitizeView(body) else { return message("Can't read Headroom's data. Open Headroom") }
        return home(homeLayout(view, size: size, width: width, height: height, now: now, tz: tz, series: s.weekly(view, now: now),
                               cached: s.cached(at: built), cachedAt: s.readAt, iconSlot: slot))
    }
}
