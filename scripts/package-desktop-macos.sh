#!/usr/bin/env bash
# Builds the macOS desktop client's release package (the notch and the menu bar item, a preview; Apple silicon):
#   dist/headroom-desktop-<version>-macos-arm64.tar.gz and dist/headroom-desktop-<version>-macos-arm64.tar.gz.sha256
# The archive holds Headroom.app (a menu bar app without a Dock icon: notifications need an app bundle), the README and the
# install guide. <version> is the release's (agent/Cargo.toml). Run on a Mac with Xcode or the Xcode Command Line Tools:
#   scripts/package-desktop-macos.sh
# The app gets an ad-hoc signature only (not notarized), so download it with curl, not a browser (see docs/install.md).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/agent/Cargo.toml" | head -n 1)"
[ -n "$version" ] || { echo "version not found in agent/Cargo.toml" >&2; exit 1; }

package="$root/clients/macos"
# The oldest macOS the app runs on, as Package.swift says (.macOS(.v13) is 13.0)
minimum="$(sed -n 's/.*\.macOS(\.v\([0-9][0-9]*\)).*/\1/p' "$package/Package.swift" | head -n 1)"
[ -n "$minimum" ] || { echo "the macOS version not found in clients/macos/Package.swift" >&2; exit 1; }

swift build -c release --arch arm64 --package-path "$package"
bin="$(swift build -c release --arch arm64 --package-path "$package" --show-bin-path)/HeadroomBar"

name="headroom-desktop-$version-macos-arm64"
dist="$root/dist"
stage="$dist/$name"
rm -rf "$stage"
mkdir -p "$stage/docs"

# Headroom.app: the executable and what macOS reads of it
app="$stage/Headroom.app"
mkdir -p "$app/Contents/MacOS"
cp "$bin" "$app/Contents/MacOS/HeadroomBar"
lipo "$app/Contents/MacOS/HeadroomBar" -verify_arch arm64
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key>
	<string>dev.headroom.desktop</string>
	<key>CFBundleName</key>
	<string>Headroom</string>
	<key>CFBundleDisplayName</key>
	<string>Headroom</string>
	<key>CFBundleExecutable</key>
	<string>HeadroomBar</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>LSMinimumSystemVersion</key>
	<string>$minimum.0</string>
	<key>LSUIElement</key>
	<true/>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

cp "$root/README.md" "$stage/"
cp "$root/docs/install.md" "$stage/docs/"
if [ -f "$root/LICENSE" ]; then cp "$root/LICENSE" "$stage/"; fi

# One top-level folder named after the version
tarball="$dist/$name.tar.gz"
rm -f "$tarball"
tar -C "$dist" -czf "$tarball" "$name"
rm -rf "$stage"

(cd "$dist" && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
echo "Built $tarball"
cat "$tarball.sha256"
