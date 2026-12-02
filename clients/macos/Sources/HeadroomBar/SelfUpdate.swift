// Installing a newer version when Update to vX.Y.Z is chosen in the menu bar's menu (never on its own). The version's package, its
// checksum record and the release's signature over that record are downloaded (https only, their addresses built from the version);
// the package is used only when the signature verifies with the key built in (see UpdatePackage.swift). It is unpacked beside the
// app, in a folder of this user's only (no access list, so none inherited lets anyone else write in it); the Headroom.app in it must
// be this app (its identifier), of that version, with a valid signature. Then the two apps are swapped in one step (rename with
// RENAME_SWAP: the app's path is never empty), the one before goes to the Trash with that folder (so it can be put back by hand),
// and the app starts again from the new one. Started by the login item, it ends with a code that has launchd start it again (so
// launchd still starts it again after a crash); started otherwise, it starts the new one in a session of its own, which waits for
// this one to end. Nothing about the user, their server or their token is sent.

import AppKit
import Darwin
import Foundation
import HeadroomKit

/** Takes one answer up to `max` bytes, following redirects to https only */
private final class Download: NSObject, URLSessionDataDelegate {
    private let max: Int
    private var body = Data()
    private var refused = false
    private let done: (Data?) -> Void

    init(max: Int, done: @escaping (Data?) -> Void) {
        self.max = max
        self.done = done
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(request.url?.scheme == "https" ? request : nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let http = response as? HTTPURLResponse, http.statusCode == 200, http.expectedContentLength <= Int64(max) else {
            refused = true
            return completionHandler(.cancel)
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        body.append(data)
        if body.count > max {
            refused = true
            body = Data()
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let ok = !refused && error == nil && (task.response as? HTTPURLResponse)?.statusCode == 200
        done(ok ? body : nil)
    }
}

/** One GET, waited for (off the main thread only) */
private func fetch(_ address: String, max: Int) -> Data? {
    guard let url = URL(string: address), url.scheme == "https" else { return nil }
    var request = URLRequest(url: url)
    request.setValue("headroom-desktop", forHTTPHeaderField: "User-Agent")
    let config = URLSessionConfiguration.ephemeral
    config.timeoutIntervalForRequest = 60
    config.timeoutIntervalForResource = 300
    config.httpCookieStorage = nil
    config.httpShouldSetCookies = false
    config.urlCache = nil
    config.urlCredentialStorage = nil
    let wait = DispatchSemaphore(value: 0)
    var result: Data?
    let session = URLSession(configuration: config, delegate: Download(max: max) { data in
        result = data
        wait.signal()
    }, delegateQueue: nil)
    session.dataTask(with: request).resume()
    session.finishTasksAndInvalidate()
    wait.wait()
    return result
}

/** Runs a tool of the system's, waited for: whether it ended well */
private func run(_ tool: String, _ args: [String]) -> Bool {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: tool)
    p.arguments = args
    p.standardInput = FileHandle.nullDevice
    p.standardOutput = FileHandle.nullDevice
    p.standardError = FileHandle.nullDevice
    do {
        try p.run()
    } catch {
        return false
    }
    p.waitUntilExit()
    return p.terminationReason == .exit && p.terminationStatus == 0
}

/** Whether a folder just made is this user's alone: no access list entries (one inherited from the folder above could let others
 * write in it: it is cleared first), this user's, a folder with mode 0700, and empty */
private func keptToOneself(_ dir: URL) -> Bool {
    let path = dir.path
    if let none = acl_init(0) {
        _ = acl_set_file(path, ACL_TYPE_EXTENDED, none)
        acl_free(UnsafeMutableRawPointer(none))
    }
    // A list without entries, or none at all as the call says (none set, or the volume has none); a failure to read it isn't
    // known to be safe
    errno = 0
    if let acl = acl_get_file(path, ACL_TYPE_EXTENDED) {
        defer { acl_free(UnsafeMutableRawPointer(acl)) }
        var entry: acl_entry_t?
        if acl_get_entry(acl, Int32(ACL_FIRST_ENTRY.rawValue), &entry) == 0 { return false }
    } else if ![ENOENT, ENOTSUP, EOPNOTSUPP].contains(errno) {
        return false
    }
    var st = stat()
    guard lstat(path, &st) == 0, st.st_uid == getuid(), st.st_mode & 0o170000 == 0o040000, st.st_mode & 0o7777 == 0o700
    else { return false }
    return (try? FileManager.default.contentsOfDirectory(atPath: path))?.isEmpty == true
}

/** Why an update couldn't be installed, said in the notification */
enum UpdateFailure: Error {
    case download, signature, package, folder, ending

    var says: String {
        switch self {
        case .download: return "It couldn't be downloaded."
        case .signature: return "The download didn't carry the release's signature, so it wasn't used."
        case .package: return "The package didn't hold this app."
        case .folder: return "The folder Headroom.app is in can't be written to."
        case .ending: return "Headroom was quitting."
        }
    }
}

enum SelfUpdate {
    /** The switch of the two apps, and whether the app is quitting (then none starts) */
    private static let switching = NSLock()
    private static var ending = false
    /** The code launchd starts the login item again after (any but 0 does; this one says why) */
    static let RESTART_CODE: Int32 = 75
    /** Set when the app ends for launchd to start the new one: it then ends with RESTART_CODE */
    private(set) static var restartByLaunchd = false

    /** Started by the login item (launchd's agent of that label, which starts it again when it ends with a code other than 0) */
    private static var startedByLoginItem: Bool {
        getppid() == 1 && ProcessInfo.processInfo.environment["XPC_SERVICE_NAME"] == LoginItem.label
    }

    /** The app is quitting: waits for a switch under way, and starts none after */
    static func noMoreSwitches() {
        switching.lock()
        ending = true
        switching.unlock()
    }

    /** Downloads version `v`, checks it, and puts it in this app's place (off the main thread). Returns the app's path */
    static func install(_ v: Version) -> Result<URL, UpdateFailure> {
        let name = packageName(v)
        guard let package = fetch(releaseDownload(v, name), max: MAX_PACKAGE_BYTES),
              let record = fetch(releaseDownload(v, name + ".sha256"), max: MAX_RECORD_BYTES),
              let signature = fetch(releaseDownload(v, name + ".sha256.sig"), max: MAX_RECORD_BYTES)
        else { return .failure(.download) }
        guard genuinePackage(v, package: package, record: record, signature: signature) else { return .failure(.signature) }

        let app = Bundle.main.bundleURL.resolvingSymlinksInPath()
        guard app.pathExtension == "app", let id = Bundle.main.bundleIdentifier else { return .failure(.folder) }
        // Beside the app (the same volume), this user's only
        let staging = app.deletingLastPathComponent().appendingPathComponent(stagingName(UInt64(nowMs())), isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: false,
                                                    attributes: [.posixPermissions: 0o700])
        } catch {
            return .failure(.folder)
        }
        var swapped = false
        defer {
            // Unused, or now holding the app before: out of the way (the Trash keeps the app before)
            if swapped {
                if (try? FileManager.default.trashItem(at: staging, resultingItemURL: nil)) == nil {
                    try? FileManager.default.removeItem(at: staging)
                }
            } else {
                try? FileManager.default.removeItem(at: staging)
            }
        }
        guard keptToOneself(staging) else { return .failure(.folder) }
        let tarball = staging.appendingPathComponent(name)
        guard (try? package.write(to: tarball, options: .withoutOverwriting)) != nil else { return .failure(.folder) }
        guard run("/usr/bin/tar", ["-xzf", tarball.path, "-C", staging.path]) else { return .failure(.package) }
        let new = staging.appendingPathComponent("headroom-desktop-\(v)-macos-arm64", isDirectory: true)
            .appendingPathComponent("Headroom.app", isDirectory: true)
        // This app, that version, its signature whole
        guard let info = Bundle(url: new)?.infoDictionary,
              info["CFBundleIdentifier"] as? String == id,
              (info["CFBundleShortVersionString"] as? String).flatMap({ Version($0) }) == v,
              run("/usr/bin/codesign", ["--verify", "--deep", "--strict", new.path])
        else { return .failure(.package) }
        // Not from the internet as far as Gatekeeper is concerned: checked here instead (there is no mark when nothing set one)
        _ = run("/usr/bin/xattr", ["-dr", "com.apple.quarantine", new.path])

        switching.lock()
        defer { switching.unlock() }
        if ending { return .failure(.ending) }
        guard renamex_np(new.path, app.path, UInt32(RENAME_SWAP)) == 0 else { return .failure(.folder) }
        swapped = true
        return .success(app)
    }

    /** Has the app at `app` start once this one ends: started by the login item, launchd starts it when this one ends with
     * RESTART_CODE; otherwise it is started now in a session of its own (so it outlives this one), with none of this one's open files,
     * waiting for this process to end. Whether it will start */
    static func startAgain(_ app: URL) -> Bool {
        if startedByLoginItem {
            restartByLaunchd = true
            return true
        }
        let path = app.appendingPathComponent("Contents/MacOS/HeadroomBar").path
        var attr: posix_spawnattr_t?
        var files: posix_spawn_file_actions_t?
        guard posix_spawnattr_init(&attr) == 0 else { return false }
        defer { posix_spawnattr_destroy(&attr) }
        guard posix_spawn_file_actions_init(&files) == 0 else { return false }
        defer { posix_spawn_file_actions_destroy(&files) }
        guard posix_spawnattr_setflags(&attr, Int16(POSIX_SPAWN_SETSID | POSIX_SPAWN_CLOEXEC_DEFAULT)) == 0 else { return false }
        for fd in [STDIN_FILENO, STDOUT_FILENO, STDERR_FILENO] {
            let flags = fd == STDIN_FILENO ? O_RDONLY : O_WRONLY
            guard posix_spawn_file_actions_addopen(&files, fd, "/dev/null", flags, 0) == 0 else { return false }
        }
        let args = [path, AFTER_FLAG, String(getpid())]
        let argv: [UnsafeMutablePointer<CChar>?] = args.map { strdup($0) } + [nil]
        defer { argv.forEach { free($0) } }
        if argv.dropLast().contains(where: { $0 == nil }) { return false }
        var pid: pid_t = 0
        return posix_spawn(&pid, path, &files, &attr, argv, environ) == 0
    }

    /** Started again by an update: waits for the copy before to end, so this one can take the one-per-sign-in lock. However long
     * that takes (its quitting may wait on the keychain asking the user, over a sleep of the Mac): it started this one, so it has
     * ended once it is no longer this one's parent (also when what started it never collects it, and whatever gets its number) */
    static func waitForTheCopyBefore() {
        let args = CommandLine.arguments
        guard let i = args.firstIndex(of: AFTER_FLAG), i + 1 < args.count, let pid = pid_t(args[i + 1]), pid > 1 else { return }
        while getppid() == pid {
            usleep(100_000)
        }
    }
}

/** The argument an app started again by an update gets, before the process id to wait for */
private let AFTER_FLAG = "--after-update"
