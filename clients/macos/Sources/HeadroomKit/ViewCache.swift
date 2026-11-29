// The last view read, kept for the next start: view-cache.json beside the settings file, { saved_at, origin, view } with the view as
// the server sent it. Never the token or the keychain item that holds it. Shown at start only for the same server, as the widget's
// readCache shows its own.

import Foundation

/** The file's name in the app's folder */
public let VIEW_CACHE_FILE = "view-cache.json"
/** A view is 2 MB at most (as the app reads one) */
public let MAX_VIEW_CACHE_BYTES = 3 * 1024 * 1024
/** The same view is written again once the file is this old */
public let VIEW_CACHE_REFRESH_MS = 10 * 60_000.0

/** A view saved before, checked as a read one is */
public struct CachedView {
    public let view: View
    /** As the server sent it */
    public let body: JSON
    /** When it was saved (NaN when the file doesn't say) */
    public let savedAt: Double
}

/** What the file holds for a view read from `origin` at `savedAt` (milliseconds) */
public func viewCacheJSON(savedAt: Double, origin: String, body: JSON) -> JSON {
    .object(["saved_at": .string(isoTime(savedAt)), "origin": .string(origin), "view": body])
}

/** The saved view, only when it was read from `origin` (another server's values are never shown) and passes sanitizeView */
public func readViewCache(_ data: Data, origin: String) -> CachedView? {
    guard !origin.isEmpty, data.count <= MAX_VIEW_CACHE_BYTES, let o = JSON.parse(data)?.object, o["origin"]?.string == origin,
          let body = o["view"], let view = sanitizeView(body) else { return nil }
    return CachedView(view: view, body: body, savedAt: parseTime(text(o["saved_at"], 40)))
}

/** Whether a view of data version `version` read at `now` is to be written: a new data version, or the file older than
 * VIEW_CACHE_REFRESH_MS (`last`: what was written last, nil when nothing was) */
public func viewCacheDue(_ version: UInt64, now: Double, last: (version: UInt64, at: Double)?) -> Bool {
    guard let last else { return true }
    return version != last.version || !(now - last.at <= VIEW_CACHE_REFRESH_MS)
}
