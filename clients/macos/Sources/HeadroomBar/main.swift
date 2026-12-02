// Headroom for macOS: a notch on the right edge of the screen and a menu bar item, showing the usage limits the Headroom server
// has (read with a read token, every 5 minutes at most). It never touches Claude, Codex or Gemini itself.

import AppKit
import HeadroomKit

/** One app per sign-in: an exclusive lock on a file of the user's own, held until the app ends (the system lets it go then) */
private func takeTheLock() -> Bool {
    guard let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?.appendingPathComponent("Headroom")
    else { return true }
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    // Not handed to a program started from this one (the app started again after an update would hold it then)
    let fd = open(dir.appendingPathComponent("desktop.lock").path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
    if fd < 0 { return true }
    // Kept open on purpose: the lock lasts as long as the process
    return flock(fd, LOCK_EX | LOCK_NB) == 0
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    private lazy var app = AppState()
    /** The notifications (made once the app has its state) */
    private var notifier: Notifier?
    /** Clicks on them (from before the app has finished launching) */
    private let clicks = NotificationClicks()

    /** A click on the widget that started the app, opened once it has its state */
    private var widgetClicked = false

    /** The notification center's delegate first, so a click that started the app is handled */
    func applicationWillFinishLaunching(_ notification: Notification) {
        clicks.install()
    }
    private var notch: NotchController?
    private var status: StatusItemController?
    /** Headroom's window, only while it is open */
    private var window: HeadroomWindowController?
    /** The widget's snapshot */
    private var feed: WidgetFeed?
    private var updates: Updates?

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Started again by an update: the copy before ends first
        SelfUpdate.waitForTheCopyBefore()
        // One notch per sign-in, decided before anything reads or writes the settings
        if !takeTheLock() {
            NSApp.terminate(nil)
            return
        }
        installEditMenu()
        let status = StatusItemController(app: app)
        status.openSettings = { [weak self] in self?.open(.connection) }
        status.openOverview = { [weak self] in self?.open(.overview) }
        self.status = status
        // HEADROOM_DESKTOP_OPEN=1 keeps the notch open with its first card (for checking the look without the pointer)
        let notch = NotchController(app: app, pinned: ProcessInfo.processInfo.environment["HEADROOM_DESKTOP_OPEN"] != nil)
        notch.onTray = { status.set($0, left: $1) }
        self.notch = notch
        // Before reading starts
        let notifier = Notifier(app: app)
        notifier.onAuthorization = { [weak self] in self?.window?.showNotifyStatus() }
        self.notifier = notifier
        app.onViewRead = { notifier.viewRead(generation: $0, settings: $1, token: $2) }
        // The update notice (while its switch is on), offered in the menu
        let updates = Updates(app: app, notifier: notifier)
        updates.onChange = { [weak updates] in
            status.setUpdate(updates?.offered, installing: updates?.installing, failed: updates?.failed)
        }
        status.setUpdate(updates.offered, installing: nil, failed: nil)
        status.install = { [weak updates] in updates?.install($0) }
        self.updates = updates
        // The widget's snapshot (its first one now: the sample, or nothing set)
        feed = WidgetFeed()
        app.onChange = { [weak self] in
            self?.notch?.refresh()
            self?.window?.valuesChanged()
            self?.notifier?.settingsChanged()
            self?.widgetChanged()
            // Each turn of the reader (an hour at most apart): asked when a day has passed
            self?.updates?.check()
        }
        // A change in the settings' Notifications, Placement, Appearance or Behavior, or of the sample: placed and drawn again at once
        app.onPrefs = { [weak self] in
            self?.notch?.applyPrefs()
            // The sample chosen is shown at once (on the notch and in the menu bar)
            self?.notch?.refresh()
            self?.window?.prefsChanged()
            self?.notifier?.settingsChanged()
            self?.widgetChanged()
            self?.updates?.prefsChanged()
        }
        // The Overview's weekly series go to the widget too
        Weekly.onDone = { [weak self] in self?.widgetChanged() }
        widgetChanged()
        app.startReading()
        // A click on a notification opens the Overview (one that started the app, now)
        clicks.onOpen = { [weak self] in self?.open(.overview) }
        // A login item from an earlier version gets the restart after a crash (a small file, read and written before Settings can
        // change it)
        LoginItem.update()
        // Back from sleep: read again when the schedule allows it
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [app] _ in
            app.nudge()
        }
        // A click on the widget that started the app
        if widgetClicked { openFromWidget() }
        // First run with nothing set: open the window at Connection
        if app.with({ $0.mode == .setup }) { open(.connection) }
    }

    /** A click on the widget (its link): the window at the Overview, or at Connection while nothing is set. One that starts the app
     * comes before it has finished launching, and is opened then */
    func application(_ application: NSApplication, open urls: [URL]) {
        guard urls.contains(where: WidgetLink.isOverview) else { return }
        if status == nil {
            widgetClicked = true
        } else {
            openFromWidget()
        }
    }

    private func openFromWidget() {
        open(app.with({ $0.mode == .setup }) ? .connection : .overview)
    }

    /** Opens Headroom's window at a page: made now if it isn't open, let go again when it closes */
    private func open(_ page: Page) {
        if let w = window {
            w.show(page)
            return
        }
        guard let notifier else { return }
        let w = HeadroomWindowController(app: app, notifier: notifier)
        // The icons the window reads when it opens (both sets), for the notch too
        w.onIcons = { [weak self] in
            self?.notch?.setIcons($0)
            self?.feed?.iconsRead($0)
        }
        w.onClosed = { [weak self, weak w] in
            guard let self, let w, self.window === w else { return }
            self.window = nil
        }
        window = w
        w.show(page)
    }

    /** Quitting waits for the settings queue: a change shown as set is in the file when the app ends (only once the app has its state;
     * a second copy that quits at once never made one). The login item's and the notifications' writes too */
    func applicationWillTerminate(_ notification: Notification) {
        // A switch of the apps under way ends first; none starts after
        SelfUpdate.noMoreSwitches()
        if status != nil { app.finishSaving() }
        notifier?.finishSaving()
        feed?.quit()
        finishLoginItem()
        // Ending for an update, started by the login item: launchd starts the new app on this code
        if SelfUpdate.restartByLaunchd { exit(SelfUpdate.RESTART_CODE) }
    }

    /** What the app shows may have changed: the widget's snapshot is written when the widget would draw something else */
    private func widgetChanged() {
        feed?.update(app)
    }

    /** Copy, paste and select all in the settings fields (an app without a Dock icon has no menu bar of its own) */
    private func installEditMenu() {
        let main = NSMenu()
        let editItem = NSMenuItem()
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = edit
        main.addItem(editItem)
        NSApp.mainMenu = main
    }
}

// Started from a terminal: on by itself, so closing the terminal doesn't end it (before anything else, the lock included)
detachFromTerminal()

let application = NSApplication.shared
// No Dock icon: the notch and the menu bar item are the app
application.setActivationPolicy(.accessory)
let delegate = AppDelegate()
application.delegate = delegate
application.run()
