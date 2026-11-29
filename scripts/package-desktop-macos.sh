#!/usr/bin/env bash
# Builds the macOS desktop client's release package (the notch, the menu bar item and the widget, a preview; Apple silicon):
#   dist/headroom-desktop-<version>-macos-arm64.tar.gz and dist/headroom-desktop-<version>-macos-arm64.tar.gz.sha256
# The archive holds Headroom.app (a menu bar app without a Dock icon: notifications need an app bundle; its widget's extension in
# Contents/PlugIns), the README and the install guide. <version> is the release's (agent/Cargo.toml). Run on a Mac with Xcode or
# the Xcode Command Line Tools:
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
bindir="$(swift build -c release --arch arm64 --package-path "$package" --show-bin-path)"
bin="$bindir/HeadroomBar"
widget="$bindir/HeadroomWidget"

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
	<key>CFBundleURLTypes</key>
	<array>
		<dict>
			<key>CFBundleURLName</key>
			<string>dev.headroom.desktop</string>
			<key>CFBundleURLSchemes</key>
			<array>
				<string>headroom-desktop</string>
			</array>
		</dict>
	</array>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist"

# The widget's extension (WidgetKit's @main is its entry point): sandboxed, and allowed to read two things only: the widget.json the
# app leaves for it and the user's icons folder (no network; not the settings or the notifications' files beside them)
appex="$app/Contents/PlugIns/HeadroomWidget.appex"
mkdir -p "$appex/Contents/MacOS"
cp "$widget" "$appex/Contents/MacOS/HeadroomWidget"
lipo "$appex/Contents/MacOS/HeadroomWidget" -verify_arch arm64
cat > "$appex/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key>
	<string>dev.headroom.desktop.widget</string>
	<key>CFBundleName</key>
	<string>HeadroomWidget</string>
	<key>CFBundleDisplayName</key>
	<string>Headroom</string>
	<key>CFBundleExecutable</key>
	<string>HeadroomWidget</string>
	<key>CFBundlePackageType</key>
	<string>XPC!</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>CFBundleSupportedPlatforms</key>
	<array>
		<string>MacOSX</string>
	</array>
	<key>LSMinimumSystemVersion</key>
	<string>$minimum.0</string>
	<key>NSExtension</key>
	<dict>
		<key>NSExtensionPointIdentifier</key>
		<string>com.apple.widgetkit-extension</string>
	</dict>
</dict>
</plist>
EOF
plutil -lint "$appex/Contents/Info.plist"
entitlements="$dist/HeadroomWidget.entitlements"
cat > "$entitlements" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>com.apple.security.app-sandbox</key>
	<true/>
	<key>com.apple.security.temporary-exception.files.home-relative-path.read-only</key>
	<array>
		<string>/Library/Application Support/Headroom/widget.json</string>
		<string>/Library/Application Support/Headroom/icons/</string>
	</array>
</dict>
</plist>
EOF
plutil -lint "$entitlements"

# The extension first, with its entitlements; then the app, whose signature seals it (no --deep: it would sign the extension again
# without them)
codesign --force --sign - --entitlements "$entitlements" "$appex"
rm -f "$entitlements"
codesign --force --sign - "$app"
codesign --verify --strict "$appex"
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
