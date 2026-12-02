import CryptoKit
import Foundation
import XCTest
@testable import HeadroomKit

final class UpdatePackageTests: XCTestCase {
    private func hex(_ s: String) -> Data {
        var d = Data()
        var i = s.startIndex
        while i < s.endIndex {
            let j = s.index(i, offsetBy: 2)
            d.append(UInt8(s[i..<j], radix: 16)!)
            i = j
        }
        return d
    }

    /** A key made for these tests only (its private half was thrown away), and a signature OpenSSL made with it
     * (`openssl dgst -sha256 -sign`) over a record: the same as the Windows client's tests */
    private var testKey: [UInt8] {
        [UInt8](hex("96838cceec0685c1d71662080707c3b7afa89eaee8c3baeadffecc43e0bb430c7f6da345f289cba2c2d0cbf6d2f459e25ac3578d894d0fc74280b312a6a1ce08"))
    }
    private var testSig: Data {
        hex("3046022100ac5110323c68f6298178385fa071a60887be07a85a38cf392a94c7be87ebbe23022100cd1c94028d9e615de6dd4ed5549a2554ac8309108b2e723d5618b8797aef1010")
    }
    private let testRecord = Data("2af5a3454debc7ecbe934ba0ac5ab116a15f6573e292b8e671938b63b08489fc  headroom-desktop-9.9.9-windows-x64.exe".utf8)

    func testASignatureByOpenSSLVerifiesOnlyForItsRecord() {
        XCTAssertTrue(signedBy(testKey, message: testRecord, der: testSig))
        XCTAssertFalse(signedBy(testKey, message: testRecord + Data("\n".utf8), der: testSig))
        var changed = testSig
        changed[10] ^= 1
        XCTAssertFalse(signedBy(testKey, message: testRecord, der: changed))
        XCTAssertFalse(signedBy(testKey, message: testRecord, der: testSig + Data([0])))
        var otherKey = testKey
        otherKey[63] ^= 1
        XCTAssertFalse(signedBy(otherKey, message: testRecord, der: testSig))
        XCTAssertNotEqual(RELEASE_SIGNING_KEY, testKey)
    }

    func testTheRecordMustBeThePackagesExactly() {
        let package = Data("test exe".utf8)
        let name = "headroom-desktop-9.9.9-windows-x64.exe"
        XCTAssertTrue(recordMatches(testRecord, package: package, name: name))
        XCTAssertTrue(recordMatches(testRecord + Data("\n".utf8), package: package, name: name), "as shasum writes it")
        XCTAssertFalse(recordMatches(testRecord + Data("\n\n".utf8), package: package, name: name))
        XCTAssertFalse(recordMatches(testRecord, package: Data("test exf".utf8), name: name))
        XCTAssertFalse(recordMatches(testRecord, package: package, name: "headroom-desktop-9.9.8-windows-x64.exe"))
        XCTAssertFalse(recordMatches(Data(String(decoding: testRecord, as: UTF8.self).uppercased().utf8), package: package, name: name))
    }

    func testAPackageIsGenuineOnlyWithItsSignedRecord() {
        // A key of this test's own, signing a record as the Release workflow does (shasum's final newline included)
        let key = P256.Signing.PrivateKey()
        let v = Version(1, 2, 3)
        let package = Data("a package".utf8)
        let record = Data("\(sha256Hex(package))  \(packageName(v))\n".utf8)
        let sig = try! key.signature(for: record).derRepresentation
        let pub = [UInt8](key.publicKey.rawRepresentation)
        XCTAssertTrue(genuinePackage(v, package: package, record: record, signature: sig, key: pub))
        // Another version's name, another package, the built-in key: refused
        XCTAssertFalse(genuinePackage(Version(1, 2, 2), package: package, record: record, signature: sig, key: pub))
        XCTAssertFalse(genuinePackage(v, package: Data("another".utf8), record: record, signature: sig, key: pub))
        XCTAssertFalse(genuinePackage(v, package: package, record: record, signature: sig))
    }

    func testNamesAndAddressesComeFromTheVersion() {
        XCTAssertEqual(packageName(Version(0, 3, 2)), "headroom-desktop-0.3.2-macos-arm64.tar.gz")
        XCTAssertEqual(releaseDownload(Version(0, 3, 2), "x.sig"),
                       "https://github.com/n3dypop/headroom/releases/download/v0.3.2/x.sig")
        XCTAssertEqual(stagingName(12), ".headroom-update-12")
    }

    /** The key built in is the one in release-signing.pub.pem, which the Release workflow checks every signature with */
    func testTheKeyBuiltInIsTheReleases() throws {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let pem = try String(contentsOf: root.appendingPathComponent("release-signing.pub.pem"), encoding: .utf8)
        let key = try P256.Signing.PublicKey(pemRepresentation: pem)
        XCTAssertEqual([UInt8](key.rawRepresentation), RELEASE_SIGNING_KEY)
    }
}
