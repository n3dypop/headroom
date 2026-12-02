// The menu bar item: its ring shows what is left (the mean over the providers), its tooltip says it per provider; its menu lists
// Update to vX.Y.Z (while a newer version is offered; choosing it installs it), Open Headroom (its window, at the Overview), each
// provider, then Refresh now, Settings… (the window, at Connection) and Quit.

import AppKit
import HeadroomKit

final class StatusItemController: NSObject {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let app: AppState
    private var shown = Tray(lines: [], tooltip: "Headroom")
    /** What the icon's ring shows, in whole percents */
    private var pct = StatusItemController.percent(nil)
    /** Headroom's window at Connection ("Settings…"), and at the Overview ("Open Headroom") */
    var openSettings: (() -> Void)?
    var openOverview: (() -> Void)?
    /** A newer version, offered at the top of the menu */
    private var update: Version?
    /** The version being installed (it may no longer be the one offered) */
    private var installing: Version?
    /** Why the last try to install the version offered failed (also when notifications are off) */
    private var failed: String?
    /** Told when Update is chosen */
    var install: ((Version) -> Void)?

    init(app: AppState) {
        self.app = app
        super.init()
        item.button?.image = StatusItemController.icon(pct)
        item.button?.toolTip = shown.tooltip
        rebuild()
    }

    /** What the ring shows before anything is read: a little used (as the Windows icons) */
    private static let usual = 0.72

    /** What is left, in whole percents: the icon is drawn again only when this changes */
    static func percent(_ left: Double?) -> Int {
        let l = left.flatMap { $0.isFinite ? $0 : nil } ?? usual
        return Int((Swift.min(1, Swift.max(0, l)) * 100).rounded())
    }

    /** A hat inside a ring filled clockwise from 12 o'clock with what is left, the rest faint: a template image (it follows the
     * menu bar's light or dark look). The shapes are the Windows icons' (clients/windows/src/ringicon.rs), in a 64 box */
    static func icon(_ pct: Int) -> NSImage {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: true) { rect in
            guard let g = NSGraphicsContext.current?.cgContext else { return false }
            g.scaleBy(x: rect.width / 64, y: rect.height / 64)
            let r: CGFloat = 25, stroke: CGFloat = 7.5, left = CGFloat(Swift.min(100, Swift.max(0, pct))) / 100
            let centre = CGPoint(x: 32, y: 32)
            g.setLineWidth(stroke)
            g.setLineCap(.butt)
            // The groove (faint), then what is left; in this flipped box, clockwise on screen is an angle that grows
            if left < 1 {
                g.setStrokeColor(NSColor.black.withAlphaComponent(0.3).cgColor)
                g.addArc(center: centre, radius: r, startAngle: 0, endAngle: .pi * 2, clockwise: false)
                g.strokePath()
            }
            if left > 0 {
                g.setStrokeColor(NSColor.black.cgColor)
                let top = -CGFloat.pi / 2
                if left >= 1 {
                    g.addArc(center: centre, radius: r, startAngle: 0, endAngle: .pi * 2, clockwise: false)
                } else {
                    g.addArc(center: centre, radius: r, startAngle: top, endAngle: top + left * .pi * 2, clockwise: false)
                }
                g.strokePath()
            }
            // The hat, scaled about (32, 33)
            g.translateBy(x: 32, y: 33)
            g.scaleBy(x: 0.7, y: 0.7)
            g.translateBy(x: -32, y: -33)
            g.setFillColor(NSColor.black.cgColor)
            for shape in [hatBrim, hatCrown] {
                g.move(to: shape.start)
                for c in shape.curves {
                    g.addCurve(to: CGPoint(x: c[4], y: c[5]), control1: CGPoint(x: c[0], y: c[1]), control2: CGPoint(x: c[2], y: c[3]))
                }
                g.closePath()
            }
            g.fillPath()
            return true
        }
        image.isTemplate = true
        return image
    }

    private static let hatCrown = (
        start: CGPoint(x: 19, y: 39),
        curves: [[19, 30, 20, 23, 24, 19.5], [27, 17, 29.5, 20, 32, 20], [34.5, 20, 37, 17, 40, 19.5], [44, 23, 45, 30, 45, 39]] as [[CGFloat]]
    )
    private static let hatBrim = (
        start: CGPoint(x: 5, y: 40.5),
        curves: [[5, 36.5, 15, 37.5, 32, 37.5], [49, 37.5, 59, 36.5, 59, 40.5], [59, 45, 46, 46.5, 32, 46.5], [18, 46.5, 5, 45, 5, 40.5]] as [[CGFloat]]
    )

    /** Shows new lines, a new tooltip and what is left on the icon (only when they changed). `left`: 0 to 1, nil for the icon's
     * usual look */
    func set(_ next: Tray, left: Double?) {
        let p = StatusItemController.percent(left)
        if p != pct {
            pct = p
            item.button?.image = StatusItemController.icon(p)
        }
        if next == shown { return }
        shown = next
        item.button?.toolTip = next.tooltip
        rebuild()
    }

    /** Offers a newer version at the top of the menu, or no longer; while one is installed, says which (dimmed); after a failed try,
     * says why under it */
    func setUpdate(_ v: Version?, installing: Version?, failed: String?) {
        if v == update && installing == self.installing && failed == self.failed { return }
        update = v
        self.installing = installing
        self.failed = failed
        rebuild()
    }

    private func rebuild() {
        let menu = NSMenu()
        if let v = installing {
            let busy = NSMenuItem(title: "Updating to v\(v)…", action: nil, keyEquivalent: "")
            busy.isEnabled = false
            menu.addItem(busy)
            menu.addItem(.separator())
        } else if let v = update {
            let get = NSMenuItem(title: "Update to v\(v)", action: #selector(installUpdate), keyEquivalent: "")
            get.target = self
            menu.addItem(get)
            if let failed {
                let why = NSMenuItem(title: "Couldn't update: \(failed)", action: nil, keyEquivalent: "")
                why.isEnabled = false
                menu.addItem(why)
            }
            menu.addItem(.separator())
        }
        let open = NSMenuItem(title: "Open Headroom", action: #selector(showOverview), keyEquivalent: "")
        open.target = self
        menu.addItem(open)
        menu.addItem(.separator())
        for line in shown.lines {
            let i = NSMenuItem(title: line, action: nil, keyEquivalent: "")
            i.isEnabled = false
            menu.addItem(i)
        }
        if !shown.lines.isEmpty { menu.addItem(.separator()) }
        let refresh = NSMenuItem(title: "Refresh now", action: #selector(refreshNow), keyEquivalent: "r")
        refresh.target = self
        menu.addItem(refresh)
        let settings = NSMenuItem(title: "Settings…", action: #selector(showSettings), keyEquivalent: ",")
        settings.target = self
        menu.addItem(settings)
        menu.addItem(.separator())
        let quit = NSMenuItem(title: "Quit Headroom", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quit)
        menu.autoenablesItems = false
        item.menu = menu
    }

    @objc private func refreshNow() {
        if app.with({ $0.schedule.mayRead(monoMs()) }) { app.nudge() }
    }

    @objc private func showSettings() {
        openSettings?()
    }

    @objc private func installUpdate() {
        if let v = update, installing == nil { install?(v) }
    }

    @objc private func showOverview() {
        openOverview?()
    }
}
