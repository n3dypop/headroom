// Draws the widget's pages to PNG files without a widget host, for looking at them next to the iPhone widget (CI keeps them):
//   swift run --package-path clients/macos WidgetShots <folder> [clients/windows/tests/parity.json]
// Each size, light and dark: the sample, its last values after a failed read, nothing set yet, an error, a file that can't be read,
// and the first views of the parity fixture at their first time. Not part of the app.

import AppKit
import Foundation
import HeadroomKit
import HeadroomWidgetUI
import SwiftUI

/** The sizes drawn (macOS's widget sizes) */
private let SIZES: [(HomeSize, Double, Double)] = [(.small, 170, 170), (.medium, 364, 170), (.large, 364, 382)]

@main
struct Shots {
    @MainActor
    static func main() {
        let args = CommandLine.arguments.dropFirst()
        let out = URL(fileURLWithPath: args.first ?? "widget-shots", isDirectory: true)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let now = Date()
        let nowMs = (now.timeIntervalSince1970 * 1000).rounded(.down)
        var cases: [(String, WidgetSource, Date)] = [
            ("sample", WidgetSource(snapshot: WidgetSnapshot(mode: .sample)), now),
            ("sample-offline", WidgetSource(snapshot: WidgetSnapshot(mode: .sample, sample: "offline")), now),
            ("setup", WidgetSource(snapshot: WidgetSnapshot(mode: .setup)), now),
            ("stale", WidgetSource(snapshot: WidgetSnapshot(mode: .live, view: demoBody(nowMs - 40 * 60_000), readAt: nowMs - 40 * 60_000,
                                                            stale: true)), now),
            ("error", WidgetSource(snapshot: WidgetSnapshot(mode: .live, error: "Couldn't reach the server")), now),
            ("unreadable", WidgetSource(loaded: .unreadable), now),
        ]
        if args.count >= 2, let data = try? Data(contentsOf: URL(fileURLWithPath: args[args.startIndex + 1])),
           let fixture = JSON.parse(data), let views = fixture["views"]?.array {
            let tz = fixture["time_zone"]?.string.flatMap(TimeZone.init(identifier:)) ?? TimeZone.current
            NSTimeZone.default = tz
            for (i, v) in views.prefix(16).enumerated() {
                let body = v["text"]?.string.flatMap { JSON.parse($0) } ?? v["body"]
                let ms = parseTimeForTest(v["shown"]?.array?.first?["now"]?.string, zone: tz)
                guard let body, ms.isFinite else { continue }
                cases.append((String(format: "view%02d", i), WidgetSource(snapshot: WidgetSnapshot(mode: .live, view: body)),
                              Date(timeIntervalSince1970: ms / 1000)))
            }
        }
        var written = 0
        for (name, source, date) in cases {
            for (size, w, h) in SIZES {
                for scheme in [ColorScheme.light, .dark] {
                    let page = source.page(size, width: w, height: h, at: date)
                    let view = WidgetPageView(page: page)
                        .frame(width: w, height: h)
                        .background(PageBackground())
                        .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
                        .padding(10)
                        .background(scheme == .dark ? Color.black : Color(white: 0.85))
                        .environment(\.colorScheme, scheme)
                    let renderer = ImageRenderer(content: view)
                    renderer.scale = 2
                    guard let image = renderer.cgImage,
                          let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { continue }
                    let file = out.appendingPathComponent("\(name)-\(size.rawValue)-\(scheme == .dark ? "dark" : "light").png")
                    if (try? png.write(to: file)) != nil { written += 1 }
                }
            }
        }
        print("Wrote \(written) images to \(out.path)")
        if written == 0 { exit(1) }
    }
}
