// The link a click on the widget opens. Headroom.app declares its scheme (in its Info.plist) and opens its window at the
// Overview, starting first when it isn't running.

import Foundation

public enum WidgetLink {
    /** The URL scheme Headroom.app takes */
    public static let scheme = "headroom-desktop"
    /** What the widget opens */
    public static let overview = URL(string: "\(scheme)://overview")!

    /** Whether a URL the app was asked to open is the widget's (the scheme and the page, in any case) */
    public static func isOverview(_ url: URL) -> Bool {
        url.scheme?.lowercased() == scheme && url.host?.lowercased() == "overview"
    }
}
