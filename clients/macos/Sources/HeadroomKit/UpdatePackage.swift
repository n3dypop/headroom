// Checking a newer version's package before it is installed (Update to vX.Y.Z in the menu bar's menu): the release signs each
// package's checksum record ("<sha256>  headroom-desktop-<version>-macos-arm64.tar.gz", as shasum writes it) with its signing key,
// and the package is used only when that signature verifies with the public key built in here and the record is the downloaded
// package's. The addresses are built from the checked version alone.

import CryptoKit
import Foundation

/** The release signing key's public half (P-256: X, then Y), as in release-signing.pub.pem at the repository's root */
public let RELEASE_SIGNING_KEY: [UInt8] = [
    0x58, 0x46, 0x7c, 0xca, 0xb7, 0x51, 0xf7, 0x11, 0x3c, 0xfb, 0xaf, 0xfb, 0xe8, 0x2f, 0x8e, 0x4d,
    0x53, 0x66, 0x72, 0x71, 0xc3, 0x3d, 0xdb, 0x21, 0x98, 0xb7, 0x15, 0x68, 0x95, 0x7b, 0xdb, 0xc3,
    0x26, 0xd7, 0x49, 0x9f, 0x14, 0x06, 0x2b, 0xd6, 0x5b, 0x55, 0x27, 0x57, 0xd5, 0x95, 0xb3, 0xaf,
    0x83, 0xb3, 0xcc, 0xca, 0x5b, 0x5b, 0x58, 0x3b, 0xa4, 0x97, 0x14, 0xa9, 0xec, 0x07, 0x20, 0x85,
]
/** The package is a few megabytes */
public let MAX_PACKAGE_BYTES = 64 * 1024 * 1024
/** The record and its signature are a few dozen bytes */
public let MAX_RECORD_BYTES = 1024

/** The macOS desktop client's package of a version */
public func packageName(_ v: Version) -> String {
    "headroom-desktop-\(v)-macos-arm64.tar.gz"
}

/** Where a file of a version's release is downloaded from (built from the version alone) */
public func releaseDownload(_ v: Version, _ file: String) -> String {
    "https://github.com/n3dypop/headroom/releases/download/v\(v)/\(file)"
}

/** SHA-256 in lowercase hex */
public func sha256Hex(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

/** Whether `record` (the .sha256 file's bytes) is exactly the record of `package` named `name`: "<sha256>  <name>", with or without
 * one final newline */
public func recordMatches(_ record: Data, package: Data, name: String) -> Bool {
    let line = "\(sha256Hex(package))  \(name)"
    return record == Data(line.utf8) || record == Data((line + "\n").utf8)
}

/** Whether `der` (an ECDSA signature in DER, as OpenSSL writes it) is `key`'s (P-256, X then Y) over `message`, with SHA-256 */
public func signedBy(_ key: [UInt8], message: Data, der: Data) -> Bool {
    guard let k = try? P256.Signing.PublicKey(rawRepresentation: key),
          let s = try? P256.Signing.ECDSASignature(derRepresentation: der)
    else { return false }
    return k.isValidSignature(s, for: message)
}

/** Whether a download is version `v`'s package: its record is the package's, and the release's signature over the record verifies
 * with `key` */
public func genuinePackage(_ v: Version, package: Data, record: Data, signature: Data,
                           key: [UInt8] = RELEASE_SIGNING_KEY) -> Bool {
    recordMatches(record, package: package, name: packageName(v)) && signedBy(key, message: record, der: signature)
}

/** The folder beside the app where an update is unpacked (on the same volume, so the two apps can be swapped); afterwards it holds
 * the app before, and goes to the Trash, so it can be put back by hand */
public func stagingName(_ ms: UInt64) -> String {
    ".headroom-update-\(ms)"
}
