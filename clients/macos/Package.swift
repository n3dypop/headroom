// swift-tools-version:5.10
// Headroom for macOS: a notch on the right edge of the screen and a menu bar item, showing the usage limits the Headroom server
// has (read with a read token), and a widget of the same. HeadroomKit holds what can be tested anywhere (the widget's display rules,
// the schedule, the settings); HeadroomBar is the app; HeadroomWidget the widget's extension (scripts/package-desktop-macos.sh
// puts it in the app), drawn by HeadroomWidgetUI; WidgetShots draws its pages to files, for looking at them.
import PackageDescription

let package = Package(
    name: "HeadroomBar",
    platforms: [.macOS(.v13)],
    products: [
        .executable(name: "HeadroomBar", targets: ["HeadroomBar"]),
        .executable(name: "HeadroomWidget", targets: ["HeadroomWidget"]),
    ],
    targets: [
        .target(name: "HeadroomKit"),
        .executableTarget(name: "HeadroomBar", dependencies: ["HeadroomKit"]),
        .target(name: "HeadroomWidgetUI", dependencies: ["HeadroomKit"]),
        // An app extension starts in Foundation's NSExtensionMain, as Xcode links one: it tells ExtensionFoundation what kind of
        // extension runs (macOS stops one that starts in its own main with "Unrecognized extension type"), then calls the main
        // WidgetKit's @main makes, which stays exported for it
        .executableTarget(
            name: "HeadroomWidget", dependencies: ["HeadroomKit", "HeadroomWidgetUI"],
            linkerSettings: [
                .unsafeFlags(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain", "-Xlinker", "-exported_symbol", "-Xlinker", "_main"]),
            ]
        ),
        .executableTarget(name: "WidgetShots", dependencies: ["HeadroomKit", "HeadroomWidgetUI"]),
        .testTarget(name: "HeadroomKitTests", dependencies: ["HeadroomKit"]),
    ]
)
