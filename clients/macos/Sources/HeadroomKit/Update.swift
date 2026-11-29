// The update notice (off unless chosen): once a day at most, GitHub's latest release of Headroom is read and its version compared
// with the app's own; a newer one is told once (a notification) and offered in the menu bar's menu until it is installed. What it
// remembers is update.json beside the settings. The release page opened is built from the version alone.

import Foundation

/** The file's name in the app's folder */
public let UPDATE_FILE = "update.json"
/** Where the latest release is asked (nothing else is sent) */
public let LATEST_RELEASE_URL = "https://api.github.com/repos/n3dypop/headroom/releases/latest"
/** The answer is a few kilobytes: anything past this is not read */
public let MAX_RELEASE_BYTES = 64 * 1024
/** Asked once a day at most; turning the switch on asks at once when the last time is older than an hour */
public let UPDATE_CHECK_MS = 24 * 3_600_000.0
public let UPDATE_TURNED_ON_MS = 3_600_000.0

/** A version as releases are numbered: major.minor.patch */
public struct Version: Comparable, Equatable, CustomStringConvertible {
    public let major: Int, minor: Int, patch: Int

    public init(_ major: Int, _ minor: Int, _ patch: Int) {
        (self.major, self.minor, self.patch) = (major, minor, patch)
    }

    /** "1.2.3" (the app's own version); nil for anything else */
    public init?(_ text: String) {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3, text.utf8.count <= 32 else { return nil }
        var n: [Int] = []
        for p in parts {
            guard !p.isEmpty, p.utf8.allSatisfy({ $0 >= 0x30 && $0 <= 0x39 }), let v = Int(p) else { return nil }
            n.append(v)
        }
        self.init(n[0], n[1], n[2])
    }

    /** A release's tag: "v1.2.3" only */
    public init?(tag: String) {
        guard tag.hasPrefix("v") else { return nil }
        self.init(String(tag.dropFirst()))
    }

    public var description: String { "\(major).\(minor).\(patch)" }

    public static func < (a: Version, b: Version) -> Bool {
        (a.major, a.minor, a.patch) < (b.major, b.minor, b.patch)
    }
}

/** The version of GitHub's latest release, from its answer: nil for a draft, a pre-release or a tag that isn't "vX.Y.Z" */
public func releaseVersion(_ body: JSON) -> Version? {
    guard let o = body.object, o["draft"]?.bool != true, o["prerelease"]?.bool != true, let tag = o["tag_name"]?.string else { return nil }
    return Version(tag: tag)
}

/** The release page of a version (never an address from the answer) */
public func releasePage(_ v: Version) -> String {
    "https://github.com/n3dypop/headroom/releases/tag/v\(v)"
}

/** What update.json keeps: when GitHub was last asked, the newest version it gave, the one already told */
public struct UpdateState: Equatable {
    public var checkedAt: Double?
    public var newest: Version?
    public var told: Version?

    public init(checkedAt: Double? = nil, newest: Version? = nil, told: Version? = nil) {
        self.checkedAt = checkedAt
        self.newest = newest
        self.told = told
    }

    /** Whether to ask now (milliseconds): never asked, or last asked `age` ago or more (a time ahead of now counts as long ago) */
    public func due(now: Double, age: Double = UPDATE_CHECK_MS) -> Bool {
        guard let t = checkedAt, t.isFinite, t <= now else { return true }
        return now - t >= age
    }

    /** The version to offer, newer than the app's `current` */
    public func available(_ current: Version) -> Version? {
        newest.flatMap { $0 > current ? $0 : nil }
    }

    /** Takes an answer read at `now` (nil when it failed or wasn't a release: only the time counts then, and the next try is the next
     * day's) */
    public mutating func took(_ version: Version?, now: Double) {
        checkedAt = now
        if let version { newest = version }
    }

    /** The version to tell of: newer than `current` and not told before */
    public func toTell(_ current: Version) -> Version? {
        guard let v = available(current), told.map({ v > $0 }) ?? true else { return nil }
        return v
    }

    /** A version's notification was shown: it isn't told again */
    public mutating func didTell(_ v: Version) {
        if told.map({ v > $0 }) ?? true { told = v }
    }

    public var json: JSON {
        var o: [String: JSON] = [:]
        if let checkedAt { o["checked_at"] = .number(checkedAt) }
        if let newest { o["newest"] = .string(newest.description) }
        if let told { o["told"] = .string(told.description) }
        return .object(o)
    }

    /** From the file's bytes: each key on its own (one that isn't right is missing) */
    public init(data: Data) {
        let o = data.count <= 4096 ? JSON.parse(data)?.object ?? [:] : [:]
        checkedAt = o["checked_at"]?.number.flatMap { $0.isFinite ? $0 : nil }
        newest = o["newest"]?.string.flatMap { Version($0) }
        told = o["told"]?.string.flatMap { Version($0) }
    }
}
