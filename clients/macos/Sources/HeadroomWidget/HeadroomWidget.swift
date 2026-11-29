// Headroom's widget (small, medium and large, as the iPhone widget's home screen sizes): what the app last read, from the snapshot
// it leaves in ~/Library/Application Support/Headroom/. The widget reads that file and the icons beside it, nothing else: no network,
// no token. Its timeline moves the ages and countdowns on every 5 minutes for an hour; the app has it drawn again when its values
// change.

import HeadroomKit
import HeadroomWidgetUI
import SwiftUI
import WidgetKit

struct Entry: TimelineEntry {
    let date: Date
    let page: WidgetPage
}

/** The size drawn for a family (an extra large one is drawn as large) */
private func homeSize(_ family: WidgetFamily) -> HomeSize {
    switch family {
    case .systemSmall: return .small
    case .systemMedium: return .medium
    default: return .large
    }
}

/** The widget's size in points (macOS's own when the context doesn't say) */
private func points(_ context: TimelineProviderContext) -> (Double, Double) {
    let size = context.displaySize
    if size.width > 0 && size.height > 0 { return (Double(size.width), Double(size.height)) }
    switch homeSize(context.family) {
    case .small: return (170, 170)
    case .medium: return (364, 170)
    case .large: return (364, 382)
    }
}

/** A new timeline at least this often (the ages and countdowns move on), entries this far apart */
private let SPAN_S = 3600.0
private let STEP_S = 300.0

struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry {
        entry(WidgetSource(snapshot: WidgetSnapshot(mode: .sample)), context, Date())
    }

    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
        completion(entry(WidgetSource.load(), context, Date()))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        let source = WidgetSource.load()
        let now = Date()
        let first = entry(source, context, now)
        var dates = stride(from: STEP_S, through: SPAN_S, by: STEP_S).map { now.addingTimeInterval($0) }
        // Also when the drawing changes on its own within the hour (a countdown ends, a run-out time comes), never sooner than a minute
        let from = now.timeIntervalSince1970 * 1000 + 60_000
        let to = now.timeIntervalSince1970 * 1000 + SPAN_S * 1000
        for ms in first.page.outs where ms >= from && ms < to {
            dates.append(Date(timeIntervalSince1970: ms / 1000))
        }
        let later = Set(dates).sorted().map { entry(source, context, $0, builtAt: now) }
        completion(Timeline(entries: [first] + later, policy: .atEnd))
    }

    /** `builtAt`: when the timeline was made (whether the app still reads is judged then, for all of its entries) */
    private func entry(_ source: WidgetSource, _ context: Context, _ date: Date, builtAt: Date? = nil) -> Entry {
        let (w, h) = points(context)
        return Entry(date: date, page: source.page(homeSize(context.family), width: w, height: h, at: date, builtAt: builtAt,
                                                   preview: context.isPreview))
    }
}

struct EntryView: SwiftUI.View {
    let entry: Entry

    var body: some SwiftUI.View {
        // A click opens Headroom's window at the Overview (the app starts first when it isn't running)
        WidgetPageView(page: entry.page).widgetBackground().widgetURL(WidgetLink.overview)
    }
}

extension SwiftUI.View {
    /** The widget's own background, light or dark (macOS 14: the container's, so the system can tint it) */
    @ViewBuilder func widgetBackground() -> some SwiftUI.View {
        if #available(macOS 14.0, *) {
            containerBackground(for: .widget) { PageBackground() }
        } else {
            background(PageBackground())
        }
    }
}

extension WidgetConfiguration {
    /** The page's own padding, as the iPhone widget's (macOS 14 adds margins of its own otherwise) */
    func ownMargins() -> some WidgetConfiguration {
        if #available(macOS 14.0, *) {
            return contentMarginsDisabled()
        } else {
            return self
        }
    }
}

@main
struct UsageWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "Headroom", provider: Provider()) { entry in
            EntryView(entry: entry)
        }
        .configurationDisplayName("Headroom")
        .description("What is left of your Claude, Codex and Gemini limits, as Headroom last read them.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
        .ownMargins()
    }
}
