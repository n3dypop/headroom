// The update notice: which tags count, how versions compare, once a day and once per version, and the page built from the version.

import Foundation
import XCTest
@testable import HeadroomKit

private func answer(_ tag: JSON, draft: JSON = .bool(false), prerelease: JSON = .bool(false)) -> JSON {
    .object(["tag_name": tag, "draft": draft, "prerelease": prerelease, "html_url": .string("https://elsewhere.example/x")])
}

final class UpdateTests: XCTestCase {
    func testOnlyAPlainTagIsAVersion() {
        XCTAssertEqual(Version(tag: "v1.2.3"), Version(1, 2, 3))
        XCTAssertEqual(Version(tag: "v0.10.0"), Version(0, 10, 0))
        for bad in ["1.2.3", "v1.2", "v1.2.3.4", "v1.2.3-beta", "v1.2.x", "V1.2.3", " v1.2.3", "v1.2.3 ", "v1..3", "v-1.2.3", "v+1.2.3",
                    "v١.2.3", "v99999999999999999999.0.0", ""] {
            XCTAssertNil(Version(tag: bad), bad)
        }
        XCTAssertEqual(Version("0.4.1"), Version(0, 4, 1))
        XCTAssertNil(Version("0.4"))
    }

    func testVersionsCompareByNumber() {
        XCTAssertLessThan(Version(1, 2, 3), Version(1, 10, 0))
        XCTAssertLessThan(Version(1, 9, 9), Version(2, 0, 0))
        XCTAssertLessThan(Version(1, 2, 3), Version(1, 2, 4))
        XCTAssertFalse(Version(1, 2, 3) < Version(1, 2, 3))
        XCTAssertEqual(Version(1, 2, 3).description, "1.2.3")
    }

    func testDraftsAndPreReleasesAreNotOffered() {
        XCTAssertEqual(releaseVersion(answer(.string("v1.2.3"))), Version(1, 2, 3))
        XCTAssertEqual(releaseVersion(.object(["tag_name": .string("v1.2.3")])), Version(1, 2, 3))
        XCTAssertNil(releaseVersion(answer(.string("v1.2.3"), draft: .bool(true))))
        XCTAssertNil(releaseVersion(answer(.string("v1.2.3"), prerelease: .bool(true))))
        XCTAssertNil(releaseVersion(answer(.number(1))))
        XCTAssertNil(releaseVersion(answer(.string("latest"))))
        XCTAssertNil(releaseVersion(.array([])))
    }

    func testThePageIsBuiltFromTheVersionOnly() {
        XCTAssertEqual(releasePage(Version(1, 2, 3)), "https://github.com/n3dypop/headroom/releases/tag/v1.2.3")
        XCTAssertEqual(LATEST_RELEASE_URL, "https://api.github.com/repos/n3dypop/headroom/releases/latest")
    }

    func testAskedOnceADay() {
        let day = UPDATE_CHECK_MS
        XCTAssertTrue(UpdateState().due(now: 0))
        let s = UpdateState(checkedAt: 1_000)
        XCTAssertFalse(s.due(now: 1_000 + day - 1))
        XCTAssertTrue(s.due(now: 1_000 + day))
        // Turned on: an hour is enough
        XCTAssertFalse(s.due(now: 1_000 + UPDATE_TURNED_ON_MS - 1, age: UPDATE_TURNED_ON_MS))
        XCTAssertTrue(s.due(now: 1_000 + UPDATE_TURNED_ON_MS, age: UPDATE_TURNED_ON_MS))
        // A time ahead of now (the clock set back) asks
        XCTAssertTrue(s.due(now: 500))
    }

    func testEachVersionIsToldOnce() {
        let current = Version(1, 2, 3)
        var s = UpdateState()
        // The same or an older one: nothing
        s.took(Version(1, 2, 3), now: 1)
        XCTAssertNil(s.available(current))
        XCTAssertNil(s.toTell(current))
        s.took(Version(1, 1, 0), now: 2)
        XCTAssertNil(s.toTell(current))
        // A newer one: offered until installed, told until its notification is shown (a refusal tells it later)
        s.took(Version(1, 3, 0), now: 3)
        XCTAssertEqual(s.available(current), Version(1, 3, 0))
        XCTAssertEqual(s.toTell(current), Version(1, 3, 0))
        XCTAssertNil(s.told, "not shown yet")
        s.didTell(Version(1, 3, 0))
        XCTAssertNil(s.toTell(current))
        s.took(Version(1, 3, 0), now: 4)
        XCTAssertNil(s.toTell(current))
        XCTAssertEqual(s.available(current), Version(1, 3, 0))
        XCTAssertNil(s.available(Version(1, 3, 0)), "installed")
        // A failure keeps what was known, and counts as the day's check
        s.took(nil, now: 5)
        XCTAssertEqual(s.checkedAt, 5)
        XCTAssertEqual(s.newest, Version(1, 3, 0))
        // A later one is told too; an older one shown never takes the mark back
        s.took(Version(2, 0, 0), now: 6)
        XCTAssertEqual(s.toTell(current), Version(2, 0, 0))
        s.didTell(Version(2, 0, 0))
        s.didTell(Version(1, 3, 0))
        XCTAssertEqual(s.told, Version(2, 0, 0))
        // Read back as written
        XCTAssertEqual(UpdateState(data: Data(s.json.text.utf8)), s)
        XCTAssertEqual(UpdateState(data: Data(#"{"checked_at":"x","newest":"v2.0.0","told":"2.0.0"}"#.utf8)), UpdateState(told: Version(2, 0, 0)))
        XCTAssertEqual(UpdateState(data: Data("not json".utf8)), UpdateState())
    }

    func testTheSwitchIsOffUnlessChosen() throws {
        XCTAssertFalse(Prefs().checkUpdates)
        var p = Prefs()
        p.checkUpdates = true
        XCTAssertEqual(Prefs(json: p.json), p)
        let s = try JSONDecoder().decode(Settings.self, from: Data(#"{"check_updates":true}"#.utf8))
        XCTAssertTrue(s.prefs.checkUpdates)
        XCTAssertFalse(try JSONDecoder().decode(Settings.self, from: Data(#"{"check_updates":"yes"}"#.utf8)).prefs.checkUpdates)
    }
}
