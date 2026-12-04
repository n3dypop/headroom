// Headroom's window: a sidebar with the Overview (Overview.swift: every limit and its facts) and the settings, in five sections:
// Notifications (limit alerts and time reminders), Connection (the server, the read token, to the keychain only, and the sample
// switch, saved with Save; the sample's list taken at once), Placement, Appearance and Behavior (each change, but Connection's,
// takes effect and is saved at once), with a status line at the bottom. Light or dark as the theme says; never larger than the screen's usable area (a section scrolls
// when the window is shorter than it). Made when it is opened and let go when it is closed: nothing of it is kept, and nothing of
// it runs, while it is closed.

import AppKit
import HeadroomKit
import UserNotifications

/** Laid out from the top, as the Windows client's window is */
private final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

private let SIZES: [(String, NotchSize)] = [("Small", .small), ("Normal", .normal), ("Large", .large)]
private let THEMES: [(String, Theme)] = [("System", .system), ("Dark", .dark), ("Light", .light), ("Liquid Glass", .glass)]
private let TINTS: [(String, GlassTint)] = [("Clear", .clear), ("Dark", .dark), ("Light", .light)]
private let OPENS: [(String, OpenOn)] = [("When the pointer touches it", .hover), ("When clicked", .click)]
private let FOLDS: [(String, FoldDelay)] = [("Quickly", .short), ("Normally", .normal), ("Slowly", .long)]

private let WIDTH: CGFloat = 860
private let HEIGHT: CGFloat = 600
/** The sidebar's width, and the height of its top (Headroom's ring and name) */
private let SIDE: CGFloat = 200
private let SIDE_TOP: CGFloat = 56
/** The room under the settings' sections for the status line and Close */
private let FOOT: CGFloat = 76
/** A section's own size (its controls are laid out in it) */
private let SECTION_W: CGFloat = 476
private let SECTION_H: CGFloat = 380

/** The login item is read and written on this queue, one at a time (a window opened again never shows a state older than a change) */
private let loginQueue = DispatchQueue(label: "Headroom login item")

/** Waits for the login item's writes asked for so far (when quitting: a change just made is not lost) */
func finishLoginItem() {
    loginQueue.sync {}
}

/** The window's pages: the Overview, then the settings' sections */
enum Page: Int, CaseIterable {
    case overview, notifications, connection, placement, appearance, behavior
}

/** The sidebar's rows: name and page (nil: the heading over the settings' sections) */
private let NAV: [(String, Page?)] = [
    ("Overview", .overview),
    ("Settings", nil),
    ("Notifications", .notifications),
    ("Connection", .connection),
    ("Placement", .placement),
    ("Appearance", .appearance),
    ("Behavior", .behavior),
]

/** The index of a value among the options (the first when it isn't there) */
private func optionIndex<T: Equatable>(_ options: [(String, T)], _ value: T) -> Int {
    options.firstIndex { $0.1 == value } ?? 0
}

/** Esc closes it; Control-Tab and Command-] go to the next page, with Shift or Command-[ to the one before */
private final class HeadroomWindow: NSWindow {
    var onStep: ((Int) -> Void)?

    override func cancelOperation(_ sender: Any?) {
        performClose(sender)
    }

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown {
            let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
            if event.keyCode == 48 && (mods == .control || mods == [.control, .shift]) {
                onStep?(mods.contains(.shift) ? -1 : 1)
                return
            }
            if mods == .command, let c = event.charactersIgnoringModifiers, c == "]" || c == "[" {
                onStep?(c == "]" ? 1 : -1)
                return
            }
        }
        super.sendEvent(event)
    }
}

/** The sidebar's background, with Headroom's ring, name and version at its top (the list of pages is under them) */
private final class SideView: NSView {
    private static let title = NSFont.systemFont(ofSize: 15, weight: .semibold)

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { true }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let c = WindowColors.of(effectiveAppearance)
        c.side.setFill()
        dirtyRect.fill()
        guard dirtyRect.minY < SIDE_TOP else { return }
        // The menu bar's ring, in the ink's color
        let ring = StatusItemController.icon(StatusItemController.percent(nil))
        let tinted = NSImage(size: NSSize(width: 22, height: 22), flipped: false) { r in
            ring.draw(in: r)
            c.ink.set()
            r.fill(using: .sourceAtop)
            return true
        }
        tinted.draw(in: CGRect(x: 20, y: 20, width: 22, height: 22), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        let name = NSAttributedString(string: "Headroom", attributes: [.font: Self.title, .foregroundColor: c.ink])
        let h = ceil(name.size().height)
        name.draw(with: CGRect(x: 50, y: 31 - h / 2, width: SIDE - 60, height: h), options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine])
        // A bare build has no version
        guard let current = Updates.current else { return }
        let version = NSAttributedString(string: "v\(current)", attributes: [.font: NSFont.systemFont(ofSize: 12), .foregroundColor: c.sub])
        let size = version.size()
        // In what the name leaves
        let width = min(ceil(size.width), SIDE - 16 - (50 + ceil(name.size().width) + 8))
        guard width > 0 else { return }
        version.draw(with: CGRect(x: SIDE - 16 - width, y: 31 - ceil(size.height) / 2, width: width, height: ceil(size.height)),
                     options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine])
    }
}

/** A row of the list of pages: its name (the heading's gray) */
private func navCell(_ name: String, heading: Bool) -> NSTableCellView {
    let cell = NSTableCellView()
    let text = NSTextField(labelWithString: name)
    text.font = heading ? .systemFont(ofSize: 12) : .systemFont(ofSize: 13)
    text.textColor = heading ? .secondaryLabelColor : .labelColor
    text.lineBreakMode = .byTruncatingTail
    text.translatesAutoresizingMaskIntoConstraints = false
    cell.addSubview(text)
    cell.textField = text
    NSLayoutConstraint.activate([
        text.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 6),
        text.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -4),
        heading ? text.bottomAnchor.constraint(equalTo: cell.bottomAnchor, constant: -4) : text.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
    ])
    return cell
}

final class HeadroomWindowController: NSObject, NSWindowDelegate, NSTableViewDataSource, NSTableViewDelegate {
    private let app: AppState
    private var window: HeadroomWindow?
    private let content = FlippedView(frame: NSRect(x: 0, y: 0, width: WIDTH, height: HEIGHT))
    private let side = SideView(frame: NSRect(x: 0, y: 0, width: SIDE, height: HEIGHT))
    /** The pages, a list Tab reaches and the arrows move in */
    private let nav = NSTableView()
    private var navCells: [NSTableCellView] = []
    /** The list is being set to the page shown (not a choice of the user's) */
    private var syncing = false
    /** The settings' sections, each scrolled when the window is shorter than it (the Overview is made the first time it is shown) */
    private var pages: [Page: NSScrollView] = [:]
    private var page = Page.overview
    private var scroll: NSScrollView?
    private var overview: OverviewView?
    /** Lays the Overview out again every 30 seconds while it is shown and can be seen */
    private var ticker: Timer?
    /** The icons read when the window opened (both sets) */
    private var icons = ProviderIcons()
    // Connection
    private let url = NSTextField()
    private let token = NSSecureTextField()
    private let demo = NSButton(checkboxWithTitle: "Show sample data instead of the server", target: nil, action: nil)
    /** Which sample: taken at once, like the other prefs (no Save) */
    private let samplePopup = NSPopUpButton(frame: .zero, pullsDown: false)
    private let tokenHint = NSTextField(wrappingLabelWithString: "")
    // Placement
    private let screenPopup = NSPopUpButton(frame: .zero, pullsDown: false)
    private let position = NSSlider()
    private let sizePopup = NSPopUpButton(frame: .zero, pullsDown: false)
    // Appearance
    private let themePopup = NSPopUpButton(frame: .zero, pullsDown: false)
    private let tintPopup = NSPopUpButton(frame: .zero, pullsDown: false)
    private let motion = NSButton(checkboxWithTitle: "Animations", target: nil, action: nil)
    private let iconsBox = NSBox()
    /** Told the icons read when the window opens (both sets), so the notch draws files added since */
    var onIcons: ((ProviderIcons) -> Void)?
    /** Told once the window has closed (it is let go then) */
    var onClosed: (() -> Void)?
    // Notifications
    private let alertsBox = NSButton(checkboxWithTitle: "Limit alerts", target: nil, action: nil)
    private let remindersBox = NSButton(checkboxWithTitle: "Time reminders", target: nil, action: nil)
    private let notifyNote = NSTextField(wrappingLabelWithString: "")
    private let openNotifySettings = NSButton(title: "Open Notification Settings…", target: nil, action: nil)
    // Behavior
    private let openPopup = NSPopUpButton(frame: .zero, pullsDown: false)
    private let foldPopup = NSPopUpButton(frame: .zero, pullsDown: false)
    private let hideFullscreen = NSButton(checkboxWithTitle: "Hide over full-screen apps", target: nil, action: nil)
    private let atLogin = NSButton(checkboxWithTitle: "Start Headroom when you log in", target: nil, action: nil)
    private let loginHint = NSTextField(wrappingLabelWithString: "")
    private let openLoginItems = NSButton(title: "Open Login Items…", target: nil, action: nil)
    private let checkUpdates = NSButton(checkboxWithTitle: "Check for new versions", target: nil, action: nil)
    // Under the settings' sections
    private let status = NSTextField(wrappingLabelWithString: "")
    private let close = NSButton(title: "Close", target: nil, action: nil)
    private var screensWatch: Any?

    private let notifier: Notifier

    init(app: AppState, notifier: Notifier) {
        self.app = app
        self.notifier = notifier
        super.init()
    }

    /** Opens the window at a page (or brings it to the front there) */
    func show(_ to: Page) {
        if window == nil {
            build()
            load()
            applyTheme()
            fit()
        }
        NSApp.activate(ignoringOtherApps: true)
        window?.makeKeyAndOrderFront(nil)
        showPage(to)
    }

    /** The values may have changed: the Overview is laid out again when it is shown */
    func valuesChanged() {
        if page == .overview && canBeSeen { overview?.reload() }
        readWeekly()
    }

    /** The prefs changed (here or elsewhere): the window's light or dark, and the icons chosen */
    func prefsChanged() {
        applyTheme()
        if page == .overview { overview?.reload() }
    }

    /** Light or dark as the theme says: Dark and Light their own, System and Liquid Glass (the notch's only) as macOS is */
    private func applyTheme() {
        let theme = app.with { $0.settings.prefs.theme }
        let look: NSAppearance?
        switch theme {
        case .dark: look = NSAppearance(named: .darkAqua)
        case .light: look = NSAppearance(named: .aqua)
        case .system, .glass: look = nil
        }
        if window?.appearance?.name != look?.name { window?.appearance = look }
    }

    /** Within the usable area of its screen (beside the Dock and under the menu bar): its own size at most, moved inside it */
    private func fit() {
        guard let w = window, let screen = w.screen ?? NSScreen.main else { return }
        let area = screen.visibleFrame
        let full = w.frameRect(forContentRect: NSRect(x: 0, y: 0, width: WIDTH, height: HEIGHT)).size
        var f = w.frame
        let top = f.maxY
        f.size = NSSize(width: min(full.width, area.width), height: min(full.height, area.height))
        f.origin.y = top - f.height
        f.origin.x = min(max(f.minX, area.minX), area.maxX - f.width)
        f.origin.y = min(max(f.minY, area.minY), area.maxY - f.height)
        if f == w.frame { return }
        w.setFrame(f, display: true)
        if page == .overview { overview?.reload() }
    }

    /** Shows one page: the Overview, or a section with the status line and Close under it. `focus`: the keyboard goes to it (not
     * when it was chosen in the list, which keeps the keyboard) */
    private func showPage(_ to: Page, focus: Bool = true) {
        page = to
        if let row = NAV.firstIndex(where: { $0.1 == to }), nav.selectedRow != row {
            syncing = true
            nav.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
            syncing = false
        }
        for (p, v) in pages { v.isHidden = p != to }
        status.isHidden = to == .overview
        close.isHidden = to == .overview
        if to == .overview {
            let (s, o) = overviewPage()
            s.isHidden = false
            o.reload()
            if focus { window?.makeFirstResponder(o) }
        } else {
            scroll?.isHidden = true
            if focus && to == .connection { window?.makeFirstResponder(url) }
        }
        if to == .notifications { showNotifyStatus() }
        setTicker()
        readWeekly()
    }

    /** The next page or the one before (Control-Tab, Command-] and Command-[); the keyboard stays in the list when it is there */
    private func step(_ by: Int) {
        let all = Page.allCases
        showPage(all[(page.rawValue + by + all.count) % all.count], focus: window?.firstResponder !== nav)
    }

    /** The Overview, made the first time it is shown */
    private func overviewPage() -> (NSScrollView, OverviewView) {
        if let s = scroll, let o = overview { return (s, o) }
        let s = NSScrollView(frame: NSRect(x: SIDE, y: 0, width: content.bounds.width - SIDE, height: content.bounds.height))
        s.autoresizingMask = [.width, .height]
        s.hasVerticalScroller = true
        s.autohidesScrollers = true
        s.borderType = .noBorder
        s.drawsBackground = true
        s.backgroundColor = WindowColors.dynamic { $0.bg }
        s.verticalLineScroll = 40
        s.verticalPageScroll = 40
        let o = OverviewView(app: app)
        Weekly.onRead = { [weak self] in
            guard let self, self.page == .overview, self.canBeSeen else { return }
            self.overview?.reload()
        }
        o.icon = { [weak self] p in
            guard let self else { return nil }
            return self.icons.icon(p, prefs: self.app.with { $0.settings.prefs })
        }
        s.documentView = o
        content.addSubview(s)
        scroll = s
        overview = o
        return (s, o)
    }

    /** Whether the window can be seen now (open, not in the Dock, not wholly covered) */
    private var canBeSeen: Bool {
        guard let w = window else { return false }
        return w.isVisible && !w.isMiniaturized && w.occlusionState.contains(.visible)
    }

    /** Every 30 seconds while the Overview is shown and can be seen; nothing otherwise */
    private func setTicker() {
        let wanted = page == .overview && canBeSeen
        // A read of the Overview's series and events stops before its next request while it isn't
        Weekly.setSeen(wanted)
        if wanted == (ticker != nil) { return }
        ticker?.invalidate()
        ticker = nil
        if wanted {
            let t = Timer(timeInterval: 30, repeats: true) { [weak self] _ in
                self?.overview?.reload()
                self?.readWeekly()
            }
            t.tolerance = 3
            RunLoop.main.add(t, forMode: .common)
            ticker = t
        }
    }

    /** The Overview's weekly series and events, read when due while it is shown and can be seen */
    private func readWeekly() {
        if page == .overview && canBeSeen { Weekly.want(app) }
    }

    // MARK: The list of pages

    func numberOfRows(in tableView: NSTableView) -> Int {
        NAV.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        navCells.indices.contains(row) ? navCells[row] : nil
    }

    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        NAV[row].1 == nil ? 40 : 30
    }

    func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
        NAV[row].1 == nil
    }

    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
        NAV[row].1 != nil
    }

    /** The heading is passed over: an arrow onto it goes on to the row beyond; a click on it keeps the page shown */
    func tableView(_ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet) -> IndexSet {
        guard let row = proposed.first, NAV[row].1 == nil else { return proposed }
        let current = IndexSet(integer: tableView.selectedRow)
        if abs(row - tableView.selectedRow) != 1 || NSApp.currentEvent?.type != .keyDown { return current }
        let down = row > tableView.selectedRow
        let next = down ? (row + 1..<NAV.count).first(where: { NAV[$0].1 != nil }) : (0..<row).last(where: { NAV[$0].1 != nil })
        return next.map { IndexSet(integer: $0) } ?? current
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        guard !syncing, nav.selectedRow >= 0, let to = NAV[nav.selectedRow].1, to != page else { return }
        showPage(to, focus: false)
    }

    private func label(_ s: String, size: CGFloat = 13, bold: Bool = false, gray: Bool = false) -> NSTextField {
        let l = NSTextField(wrappingLabelWithString: s)
        l.font = bold ? .boldSystemFont(ofSize: size) : .systemFont(ofSize: size)
        if gray { l.textColor = .secondaryLabelColor }
        return l
    }

    private func hint(_ s: String) -> NSTextField {
        label(s, size: 11, gray: true)
    }

    private func fill<T>(_ popup: NSPopUpButton, _ options: [(String, T)], _ action: Selector) {
        popup.removeAllItems()
        popup.addItems(withTitles: options.map { $0.0 })
        popup.target = self
        popup.action = action
    }

    /** A section's page, right of the sidebar, in a scroll view of its own over the status line (it scrolls when the window is
     * shorter or narrower than it) */
    private func newPage(_ p: Page) -> FlippedView {
        let s = NSScrollView(frame: NSRect(x: SIDE, y: 0, width: WIDTH - SIDE, height: HEIGHT - FOOT))
        s.autoresizingMask = [.width, .height]
        s.hasVerticalScroller = true
        s.hasHorizontalScroller = true
        s.autohidesScrollers = true
        s.borderType = .noBorder
        s.drawsBackground = false
        s.isHidden = true
        let doc = FlippedView(frame: NSRect(x: 0, y: 0, width: WIDTH - SIDE, height: SECTION_H + 20))
        let v = FlippedView(frame: NSRect(x: 24, y: 20, width: SECTION_W, height: SECTION_H))
        doc.addSubview(v)
        s.documentView = doc
        pages[p] = s
        content.addSubview(s)
        return v
    }

    private func put(_ page: NSView, _ view: NSView, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) {
        view.frame = NSRect(x: x, y: y, width: w, height: h)
        page.addSubview(view)
    }

    /** The sidebar: Headroom's ring and name, then the list of pages */
    private func buildSidebar() {
        side.autoresizingMask = [.height]
        content.addSubview(side)
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("page"))
        column.width = SIDE - 20
        nav.addTableColumn(column)
        nav.headerView = nil
        nav.style = .sourceList
        nav.backgroundColor = .clear
        nav.floatsGroupRows = false
        nav.allowsEmptySelection = false
        nav.columnAutoresizingStyle = .firstColumnOnlyAutoresizingStyle
        nav.setAccessibilityLabel("Pages")
        navCells = NAV.map { navCell($0.0, heading: $0.1 == nil) }
        nav.dataSource = self
        nav.delegate = self
        let list = NSScrollView(frame: NSRect(x: 0, y: SIDE_TOP, width: SIDE, height: HEIGHT - SIDE_TOP))
        list.autoresizingMask = [.height]
        list.drawsBackground = false
        list.borderType = .noBorder
        list.hasVerticalScroller = false
        list.documentView = nav
        side.addSubview(list)
        nav.sizeLastColumnToFit()
    }

    private func build() {
        let w = HeadroomWindow(contentRect: NSRect(x: 0, y: 0, width: WIDTH, height: HEIGHT), styleMask: [.titled, .closable, .miniaturizable],
                               backing: .buffered, defer: true)
        w.title = "Headroom"
        w.isReleasedWhenClosed = false
        w.delegate = self
        w.backgroundColor = WindowColors.dynamic { $0.bg }
        w.autorecalculatesKeyViewLoop = true
        w.onStep = { [weak self] in self?.step($0) }
        content.autoresizingMask = [.width, .height]
        buildSidebar()
        let x: CGFloat = 20, cw: CGFloat = 430

        // Connection: saved with Save only
        url.placeholderString = "https://headroom.example.workers.dev"
        tokenHint.font = .systemFont(ofSize: 11)
        tokenHint.textColor = .secondaryLabelColor
        let save = NSButton(title: "Save", target: self, action: #selector(saveClicked))
        save.keyEquivalent = "\r"
        let remove = NSButton(title: "Remove token", target: self, action: #selector(removeClicked))
        let connection = newPage(.connection)
        let about = "Shows the usage limits your Headroom server has. It reads the server every 5 minutes at most, and never touches Claude, "
            + "Codex or Gemini itself."
        put(connection, label(about), x, 12, cw, 40)
        put(connection, label("Server"), x, 62, cw, 18)
        put(connection, url, x, 82, cw, 24)
        put(connection, hint("The https:// address of your Worker, with the host name only."), x, 110, cw, 18)
        put(connection, label("Read token"), x, 138, cw, 18)
        put(connection, token, x, 158, cw, 24)
        put(connection, tokenHint, x, 186, cw, 34)
        demo.target = self
        demo.action = #selector(demoToggled)
        fill(samplePopup, DEMO_SCENARIOS.map { ($0.title, $0.name) }, #selector(sampleChosen))
        put(connection, demo, x, 226, cw, 22)
        put(connection, label("Sample"), x + 20, 256, cw - 20, 18)
        put(connection, samplePopup, x + 20, 276, 300, 26)
        put(connection, save, x, 318, 96, 28)
        put(connection, remove, x + 104, 318, 130, 28)

        // Placement
        screenPopup.target = self
        screenPopup.action = #selector(screenChosen)
        // Its items have no action of their own: never disabled for it, so every screen can be chosen
        screenPopup.autoenablesItems = false
        position.minValue = 0
        position.maxValue = 100
        position.numberOfTickMarks = 3
        position.isContinuous = true
        position.target = self
        position.action = #selector(positionMoved)
        fill(sizePopup, SIZES, #selector(sizeChosen))
        let top = hint("Top")
        let middle = hint("Middle")
        middle.alignment = .center
        let bottom = hint("Bottom")
        bottom.alignment = .right
        let placement = newPage(.placement)
        put(placement, label("Screen"), x, 16, cw, 18)
        put(placement, screenPopup, x, 38, cw, 26)
        let automatic = "Automatic puts the notch on the screen furthest right, where the pointer stops at the edge. A chosen screen that "
            + "isn't connected counts as automatic."
        put(placement, hint(automatic), x, 70, cw, 30)
        put(placement, label("Position along the edge"), x, 116, cw, 18)
        put(placement, position, x, 138, cw, 24)
        put(placement, top, x, 166, 120, 16)
        put(placement, middle, x + cw / 2 - 60, 166, 120, 16)
        put(placement, bottom, x + cw - 120, 166, 120, 16)
        put(placement, label("Size"), x, 198, cw, 18)
        put(placement, sizePopup, x, 220, 180, 26)

        // Appearance
        fill(themePopup, THEMES, #selector(themeChosen))
        fill(tintPopup, TINTS, #selector(tintChosen))
        motion.target = self
        motion.action = #selector(motionToggled)
        let glassNote = liquidGlassAvailable()
            ? "Liquid Glass shows the screen behind the notch through it."
            : "Liquid Glass needs macOS 26: here the glass is a blurred background."
        let appearance = newPage(.appearance)
        put(appearance, label("Theme"), x, 16, cw, 18)
        put(appearance, themePopup, x, 38, 220, 26)
        put(appearance, hint("System follows the light or dark look of macOS."), x, 68, cw, 16)
        put(appearance, label("Glass tint"), x, 96, cw, 18)
        put(appearance, tintPopup, x, 118, 220, 26)
        put(appearance, hint(glassNote + " The tint applies to Liquid Glass only; Light has dark text."), x, 148, cw, 30)
        put(appearance, motion, x, 192, cw, 22)
        put(appearance, hint("Opening, folding and moving the card. Off, they happen at once."), x, 216, cw, 16)
        iconsBox.title = "Icons"
        iconsBox.contentView = FlippedView(frame: NSRect(x: 0, y: 0, width: cw - 20, height: 84))
        put(appearance, iconsBox, x, 244, cw, 112)

        // Notifications: each switch takes effect and is saved at once
        alertsBox.target = self
        alertsBox.action = #selector(alertsToggled)
        remindersBox.target = self
        remindersBox.action = #selector(remindersToggled)
        openNotifySettings.target = self
        openNotifySettings.action = #selector(openNotifySettingsClicked)
        openNotifySettings.isHidden = true
        notifyNote.font = .systemFont(ofSize: 11)
        notifyNote.textColor = .secondaryLabelColor
        let notifications = newPage(.notifications)
        let alertsText = "A limit reached, usable again after it, 80% of a weekly or monthly limit, the PCs' values stopping or updating "
            + "again, and a sign-in or safety stop on a PC. Read with the view, so up to 5 minutes late."
        let remindersText = "About 15 minutes before a limit is forecast to run out, and when a used-up limit resets. While they are off, "
            + "limit alerts also tell when a limit is about to run out."
        put(notifications, alertsBox, x, 16, cw, 22)
        put(notifications, hint(alertsText), x, 40, cw, 44)
        put(notifications, remindersBox, x, 96, cw, 22)
        put(notifications, hint(remindersText), x, 120, cw, 44)
        put(notifications, notifyNote, x, 176, cw, 46)
        put(notifications, openNotifySettings, x, 228, 230, 28)

        // Behavior
        fill(openPopup, OPENS, #selector(openChosen))
        fill(foldPopup, FOLDS, #selector(foldChosen))
        hideFullscreen.target = self
        hideFullscreen.action = #selector(hideToggled)
        atLogin.target = self
        atLogin.action = #selector(loginToggled)
        openLoginItems.target = self
        openLoginItems.action = #selector(openLoginItemsClicked)
        openLoginItems.isHidden = true
        checkUpdates.target = self
        checkUpdates.action = #selector(updatesToggled)
        let behavior = newPage(.behavior)
        put(behavior, label("Open the notch"), x, 16, cw, 18)
        put(behavior, openPopup, x, 38, 280, 26)
        put(behavior, hint("Once it is open, the card follows the pointer either way."), x, 68, cw, 16)
        put(behavior, label("Fold after the pointer leaves"), x, 96, cw, 18)
        put(behavior, foldPopup, x, 118, 180, 26)
        put(behavior, hideFullscreen, x, 160, cw, 22)
        put(behavior, hint("While another app is full screen (a game or a video), its space shows no notch."), x, 184, cw, 16)
        put(behavior, atLogin, x, 214, cw, 22)
        put(behavior, loginHint, x, 238, cw, 34)
        put(behavior, openLoginItems, x, 276, 170, 28)
        put(behavior, checkUpdates, x, 314, cw, 22)
        let updatesText = Updates.current == nil
            ? "Only in Headroom.app: this build has no version to compare."
            : "Asks GitHub once a day which version is the newest; nothing else is sent."
        put(behavior, hint(updatesText), x, 338, cw, 30)
        loginHint.font = .systemFont(ofSize: 11)
        loginHint.textColor = .secondaryLabelColor

        // Kept at the bottom whatever the window's height (the sections scroll above them)
        status.frame = NSRect(x: SIDE + 44, y: HEIGHT - 64, width: WIDTH - SIDE - 44 - 140, height: 40)
        status.autoresizingMask = [.width, .minYMargin]
        content.addSubview(status)
        close.target = self
        close.action = #selector(closeClicked)
        close.keyEquivalent = "\u{1b}"
        close.frame = NSRect(x: WIDTH - 28 - 96, y: HEIGHT - 60, width: 96, height: 28)
        close.autoresizingMask = [.minXMargin, .minYMargin]
        content.addSubview(close)
        w.contentView = content
        w.center()
        window = w
        // Screens come and go: the list follows, and the window stays within its screen
        screensWatch = NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil,
                                                              queue: .main) { [weak self] _ in
            self?.fillScreens()
            self?.fit()
        }
    }

    /** Fills the fields from the settings (the token itself is never shown, only whether one is kept) */
    private func load() {
        let (u, has, d, prefs) = app.with { ($0.settings.url, $0.hasToken, $0.settings.demo, $0.settings.prefs) }
        url.stringValue = u
        token.stringValue = ""
        token.placeholderString = has ? "Saved (leave empty to keep it)" : ""
        demo.state = d ? .on : .off
        samplePopup.selectItem(at: max(0, DEMO_SCENARIOS.firstIndex { $0.name == prefs.demoScenario } ?? 0))
        samplePopup.isEnabled = d
        tokenHint.stringValue = "A read token for this Mac (not a PC's write token). Kept in the keychain. Time zone: \(TimeZone.current.identifier)."
        fillScreens()
        position.doubleValue = Double(prefs.position)
        sizePopup.selectItem(at: optionIndex(SIZES, prefs.size))
        themePopup.selectItem(at: optionIndex(THEMES, prefs.theme))
        tintPopup.selectItem(at: optionIndex(TINTS, prefs.glassTint))
        tintPopup.isEnabled = prefs.theme == .glass
        motion.state = prefs.motion ? .on : .off
        openPopup.selectItem(at: optionIndex(OPENS, prefs.openOn))
        foldPopup.selectItem(at: optionIndex(FOLDS, prefs.foldDelay))
        hideFullscreen.state = prefs.hideFullscreen ? .on : .off
        checkUpdates.state = prefs.checkUpdates ? .on : .off
        checkUpdates.isEnabled = Updates.current != nil
        alertsBox.state = prefs.notifyAlerts ? .on : .off
        remindersBox.state = prefs.notifyReminders ? .on : .off
        alertsBox.isEnabled = Notifier.available
        remindersBox.isEnabled = Notifier.available
        showNotifyStatus()
        icons = ProviderIcons.load()
        fillIcons(icons, prefs)
        onIcons?(icons)
        overview?.reload()
        readLoginItem()
    }

    /** A checkbox for each provider that has a second icon; where to put the second set when none has */
    private func fillIcons(_ icons: ProviderIcons, _ prefs: Prefs) {
        guard let inner = iconsBox.contentView else { return }
        for v in inner.subviews { v.removeFromSuperview() }
        let width = iconsBox.frame.width - 28
        let choosable = icons.withSecond
        if choosable.isEmpty {
            let note = hint("Put a second set of icons in ~/Library/Application Support/Headroom/icons/alt/ to choose between them.")
            note.frame = NSRect(x: 6, y: 6, width: width, height: 32)
            inner.addSubview(note)
            return
        }
        for (i, p) in choosable.enumerated() {
            let box = NSButton(checkboxWithTitle: "\(providerName(p)): use the second icon", target: self, action: #selector(altIconToggled(_:)))
            box.identifier = NSUserInterfaceItemIdentifier(p)
            box.state = prefs.usesAltIcon(p) ? .on : .off
            box.frame = NSRect(x: 6, y: 6 + CGFloat(i) * 24, width: width, height: 22)
            inner.addSubview(box)
        }
    }

    @objc private func altIconToggled(_ sender: NSButton) {
        guard let p = sender.identifier?.rawValue else { return }
        let on = sender.state == .on
        change { $0.setAltIcon(p, on) }
    }

    /** The screens, by name and size (the menu bar's marked), after Automatic; a chosen screen that isn't connected stays listed */
    private func fillScreens() {
        let chosen = app.with { $0.settings.prefs.display }
        screenPopup.removeAllItems()
        // Items added to the menu itself (the button would merge items of the same title, as two alike screens have)
        func add(_ title: String, _ key: String) {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.representedObject = key
            item.isEnabled = true
            screenPopup.menu?.addItem(item)
        }
        add("Automatic (furthest right)", "")
        var keys: [String] = []
        for (i, screen) in NSScreen.screens.enumerated() {
            guard let key = screenKey(of: screen) else { continue }
            keys.append(key)
            let size = screen.frame.size
            add("\(screen.localizedName) (\(Int(size.width)) × \(Int(size.height))\(i == 0 ? ", main" : ""))", key)
        }
        if !chosen.isEmpty && !keys.contains(chosen) { add("A screen that isn't connected (automatic until it is)", chosen) }
        let at = screenPopup.itemArray.firstIndex { ($0.representedObject as? String) == chosen } ?? 0
        screenPopup.selectItem(at: at)
    }

    /** The login item as the system has it */
    private func readLoginItem() {
        loginQueue.async { [weak self] in
            let now = LoginItem.status()
            DispatchQueue.main.async { self?.showLogin(now) }
        }
    }

    /** On only when the system has the login item enabled for this copy; the hint says why not otherwise */
    private func showLogin(_ now: LoginItem.Status) {
        atLogin.state = now == .on ? .on : .off
        openLoginItems.isHidden = now != .needsApproval
        switch now {
        case .off, .on:
            loginHint.stringValue = "A login item in ~/Library/LaunchAgents that starts this copy of Headroom."
        case .other(let path):
            loginHint.stringValue = "The login item starts another copy\(path.isEmpty ? "" : " (\(path))"). Turn this on to start this one."
        case .needsApproval:
            loginHint.stringValue = "macOS has the login item turned off. Allow Headroom in System Settings > General > Login Items."
        case .notRegistered:
            loginHint.stringValue = "The login item is written, but macOS hasn't taken it up yet. Turn this on again, or log out and in."
        }
    }

    @objc private func openLoginItemsClicked() {
        LoginItem.openSettings()
    }

    /** A change of the notch's prefs: shown at once, written in the background */
    private func change(_ f: (inout Prefs) -> Void) {
        app.setPrefs(f) { [weak self] error in
            self?.status.stringValue = error?.text ?? "Saved."
        }
    }

    /** The sample list is for the sample only (the choice itself is saved with Save) */
    @objc private func demoToggled() {
        samplePopup.isEnabled = demo.state == .on
    }

    @objc private func sampleChosen() {
        guard DEMO_SCENARIOS.indices.contains(samplePopup.indexOfSelectedItem) else { return }
        let name = DEMO_SCENARIOS[samplePopup.indexOfSelectedItem].name
        change { $0.demoScenario = name }
    }

    @objc private func screenChosen() {
        let key = screenPopup.selectedItem?.representedObject as? String ?? ""
        change { $0.display = key }
    }

    @objc private func positionMoved() {
        let v = Int(position.doubleValue.rounded())
        change { $0.position = min(100, max(0, v)) }
    }

    @objc private func sizeChosen() {
        guard SIZES.indices.contains(sizePopup.indexOfSelectedItem) else { return }
        let v = SIZES[sizePopup.indexOfSelectedItem].1
        change { $0.size = v }
    }

    @objc private func themeChosen() {
        guard THEMES.indices.contains(themePopup.indexOfSelectedItem) else { return }
        let v = THEMES[themePopup.indexOfSelectedItem].1
        tintPopup.isEnabled = v == .glass
        change { $0.theme = v }
    }

    @objc private func tintChosen() {
        guard TINTS.indices.contains(tintPopup.indexOfSelectedItem) else { return }
        let v = TINTS[tintPopup.indexOfSelectedItem].1
        change { $0.glassTint = v }
    }

    @objc private func motionToggled() {
        let on = motion.state == .on
        change { $0.motion = on }
    }

    @objc private func openChosen() {
        guard OPENS.indices.contains(openPopup.indexOfSelectedItem) else { return }
        let v = OPENS[openPopup.indexOfSelectedItem].1
        change { $0.openOn = v }
    }

    @objc private func foldChosen() {
        guard FOLDS.indices.contains(foldPopup.indexOfSelectedItem) else { return }
        let v = FOLDS[foldPopup.indexOfSelectedItem].1
        change { $0.foldDelay = v }
    }

    @objc private func alertsToggled() {
        let on = alertsBox.state == .on
        change { $0.notifyAlerts = on }
        if on { notifier.askOnce() }
    }

    @objc private func remindersToggled() {
        let on = remindersBox.state == .on
        change { $0.notifyReminders = on }
        if on { notifier.askOnce() }
    }

    /** What the system lets Headroom do: a note under the switches, and the button to System Settings when it doesn't */
    func showNotifyStatus() {
        guard Notifier.available else {
            notifyNote.stringValue = "Notifications need Headroom.app: this copy runs without it (built with swift build), so it sends none."
            openNotifySettings.isHidden = true
            return
        }
        Notifier.authorization { [weak self] status in
            guard let self else { return }
            let live = self.app.with { $0.mode == .live }
            let note: String
            switch status {
            case .denied?:
                note = "macOS has notifications from Headroom turned off. Allow them in System Settings > Notifications > Headroom."
            case .notDetermined?:
                note = "macOS asks whether Headroom may send notifications once it reads a server with a switch on."
            default:
                note = "Shown as macOS shows Headroom's notifications (System Settings > Notifications > Headroom), grouped by provider. "
                    + "A click opens the Overview."
            }
            self.notifyNote.stringValue = live ? note : note + " Only while Headroom reads a server (not with the sample)."
            self.openNotifySettings.isHidden = status != .denied
        }
    }

    @objc private func openNotifySettingsClicked() {
        Notifier.openSystemSettings()
    }

    @objc private func updatesToggled() {
        let on = checkUpdates.state == .on
        change { $0.checkUpdates = on }
    }

    @objc private func hideToggled() {
        let on = hideFullscreen.state == .on
        change { $0.hideFullscreen = on }
    }

    /** Writes or removes the login item off the main thread, then shows what the system has */
    @objc private func loginToggled() {
        let on = atLogin.state == .on
        atLogin.isEnabled = false
        loginQueue.async { [weak self] in
            let outcome: SaveError?
            do {
                try LoginItem.set(on)
                outcome = nil
            } catch let e as SaveError {
                outcome = e
            } catch {
                outcome = SaveError("Couldn't change the login item")
            }
            let now = LoginItem.status()
            DispatchQueue.main.async {
                guard let self else { return }
                self.atLogin.isEnabled = true
                self.showLogin(now)
                let said: String
                switch now {
                case .on: said = "Headroom starts when you log in."
                case .off: said = "Headroom no longer starts when you log in."
                case .needsApproval: said = "Allow Headroom in System Settings > Login Items to start it when you log in."
                case .other, .notRegistered: said = on ? "The login item is written; macOS doesn't list it as enabled yet." : "Login item changed."
                }
                self.status.stringValue = outcome?.text ?? said
            }
        }
    }

    @objc private func saveClicked() {
        // Out of the field at once: it never stays in the window, whether the save works or not
        let typed = token.stringValue
        token.stringValue = ""
        status.stringValue = "Saving…"
        app.save(url: url.stringValue, token: typed.isEmpty ? nil : typed, demo: demo.state == .on) { [weak self] error in
            guard let self else { return }
            if let error {
                self.status.stringValue = error.text + (typed.isEmpty ? "" : ". Enter the token again.")
            } else {
                // Only the token's note: what is being typed in the other fields stays
                let has = self.app.with { $0.hasToken }
                self.token.placeholderString = has ? "Saved (leave empty to keep it)" : ""
                self.status.stringValue = "Saved."
            }
        }
    }

    @objc private func removeClicked() {
        app.removeToken { [weak self] error, removal in
            guard let self else { return }
            if let error {
                self.status.stringValue = error.text
            } else {
                self.load()
                switch removal {
                case .nothing: self.status.stringValue = "There is no token to remove."
                case .kept:
                    self.status.stringValue = "Token removed. Its item couldn't be deleted (it is never read): remove the headroom-desktop one in Keychain Access."
                case .gone: self.status.stringValue = "Token removed."
                }
            }
        }
    }

    @objc private func closeClicked() {
        window?.close()
    }

    /** Covered, in the Dock, or seen again: the timer stops or starts, and the Overview is brought up to date once when it is seen
     * again (its ages and times moved on meanwhile) */
    private func visibilityChanged() {
        let was = ticker != nil
        setTicker()
        if page == .overview && !was && ticker != nil { overview?.reload() }
        readWeekly()
    }

    func windowDidChangeOcclusionState(_ notification: Notification) {
        visibilityChanged()
    }

    func windowDidMiniaturize(_ notification: Notification) {
        visibilityChanged()
    }

    func windowDidDeminiaturize(_ notification: Notification) {
        visibilityChanged()
    }

    /** Back to the window: the system's answer may have changed meanwhile (System Settings) */
    func windowDidBecomeKey(_ notification: Notification) {
        if page == .notifications { showNotifyStatus() }
    }

    /** Moved to another screen: kept within it */
    func windowDidChangeScreen(_ notification: Notification) {
        fit()
    }

    /** Closed: nothing is kept running, and the window and its views are let go (once AppKit is done with them) */
    func windowWillClose(_ notification: Notification) {
        token.stringValue = ""
        ticker?.invalidate()
        ticker = nil
        // A read of the Overview's series and events under way stops before its next request
        Weekly.close()
        if let w = screensWatch { NotificationCenter.default.removeObserver(w) }
        screensWatch = nil
        DispatchQueue.main.async { [weak self] in
            self?.window?.delegate = nil
            self?.onClosed?()
        }
    }
}
