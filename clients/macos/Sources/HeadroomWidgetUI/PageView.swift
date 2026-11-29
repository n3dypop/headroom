// The widget's pages drawn as the iPhone widget draws its home screen sizes (packages/scriptable/Headroom.js: drawWidget,
// addHeader, addRow, drawCombinedTrend, combinedTrendImage): the same rows, words, marks, colors and sizes, laid out by
// HeadroomKit's homeLayout. Light and dark follow the system.

import AppKit
import HeadroomKit
import SwiftUI

/** The widget's colors: its text, the gray of everything else, its background */
public struct Palette {
    public var text: Color
    public var sub: Color
    public var background: Color

    public static func of(_ scheme: ColorScheme) -> Palette {
        scheme == .dark
            ? Palette(text: hex("#f2f2f7"), sub: hex("#a1a1a6"), background: hex("#1c1c1e"))
            : Palette(text: hex("#1c1c1e"), sub: hex("#6e6e73"), background: hex("#ffffff"))
    }
}

/** A "#rrggbb" color */
public func hex(_ s: String, _ alpha: Double = 1) -> Color {
    let digits = s.hasPrefix("#") ? String(s.dropFirst()) : s
    let v = UInt32(digits, radix: 16) ?? 0x8e8e93
    return Color(.sRGB, red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255, blue: Double(v & 0xFF) / 255, opacity: alpha)
}

/** The page's background (the widget's, light or dark) */
public struct PageBackground: View {
    @Environment(\.colorScheme) private var scheme

    public init() {}

    public var body: some View {
        Palette.of(scheme).background
    }
}

/** A path made of HeadroomKit's steps */
private struct Steps: Shape {
    let steps: [ShapeStep]

    func path(in rect: CGRect) -> Path {
        var p = Path()
        for s in steps {
            switch s {
            case .move(let x, let y): p.move(to: CGPoint(x: x, y: y))
            case .line(let x, let y): p.addLine(to: CGPoint(x: x, y: y))
            case .quad(let x, let y, let cx, let cy): p.addQuadCurve(to: CGPoint(x: x, y: y), control: CGPoint(x: cx, y: cy))
            case .close: p.closeSubpath()
            }
        }
        return p
    }
}

/** A line through points */
private struct Polyline: Shape {
    let points: [CGPoint]

    func path(in rect: CGRect) -> Path {
        var p = Path()
        guard let first = points.first else { return p }
        p.move(to: first)
        for q in points.dropFirst() { p.addLine(to: q) }
        return p
    }
}

private func gap(_ h: Double) -> some View {
    Color.clear.frame(width: 0, height: max(0, h))
}

private func space(_ w: Double) -> some View {
    Color.clear.frame(width: max(0, w), height: 0)
}

/** The SF Symbol leading a time line */
private func symbol(_ mark: HomeMark) -> String {
    switch mark {
    case .reset: return "arrow.clockwise"
    case .warn: return "exclamationmark.triangle"
    case .none: return "xmark"
    case .start: return "hourglass"
    case .unknown: return "questionmark"
    }
}

/** The letters drawn for a provider without an icon (the app's own) */
private func letters(_ provider: String) -> String {
    switch provider {
    case "claude": return "Cl"
    case "codex": return "Cx"
    default: return "Ge"
    }
}

public struct WidgetPageView: View {
    let page: WidgetPage
    @Environment(\.colorScheme) private var scheme

    public init(page: WidgetPage) {
        self.page = page
    }

    public var body: some View {
        let c = Palette.of(scheme)
        switch page.content {
        case .message(let text):
            Text(text)
                .font(.system(size: 12))
                .foregroundColor(c.sub)
                .multilineTextAlignment(.center)
                .lineLimit(3)
                .minimumScaleFactor(0.8)
                .padding(13)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .home(let l):
            VStack(spacing: 0) {
                Spacer(minLength: 0)
                HomeBody(l: l, icons: page.icons, c: c)
                    .frame(width: l.inner, alignment: .topLeading)
                    .fixedSize(horizontal: false, vertical: true)
                if l.lift > 0 { gap(l.lift) }
                Spacer(minLength: 0)
            }
            .padding(l.pad)
            .frame(width: l.width, height: l.height)
        }
    }
}

private struct HomeBody: View {
    let l: HomeLayout
    let icons: [String: NSImage]
    let c: Palette

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let m = l.message {
                Text(m).font(.system(size: 12)).foregroundColor(c.sub).lineLimit(1).minimumScaleFactor(0.8)
            } else {
                switch l.arrangement {
                case .columns:
                    HStack(alignment: .top, spacing: l.gap) {
                        ForEach(Array(l.groups.enumerated()), id: \.offset) { _, g in
                            GroupView(g: g, l: l, width: l.colWidth, icon: icons[g.provider], c: c)
                        }
                    }
                case .single:
                    if let g = l.groups.first { GroupView(g: g, l: l, width: l.inner, icon: icons[g.provider], c: c) }
                case .stacked:
                    ForEach(Array(l.groups.enumerated()), id: \.offset) { i, g in
                        if i > 0 { gap(l.between) }
                        GroupView(g: g, l: l, width: l.inner, icon: icons[g.provider], c: c)
                    }
                }
                if let chart = l.chart {
                    gap(8)
                    ChartView(chart: chart, l: l, c: c)
                }
            }
            if let note = l.note {
                gap(4)
                HStack(spacing: 0) {
                    Spacer(minLength: 0)
                    Text(note).font(.system(size: 9)).foregroundColor(c.sub).lineLimit(1).minimumScaleFactor(0.8)
                }
                .frame(width: l.inner)
            }
        }
    }
}

private struct GroupView: View {
    let g: HomeGroup
    let l: HomeLayout
    let width: Double
    let icon: NSImage?
    let c: Palette

    var body: some View {
        let s = l.scale
        VStack(alignment: .leading, spacing: 0) {
            header
            gap(s.gapHeader)
            if let m = g.message {
                Text(m).font(.system(size: s.label)).foregroundColor(c.sub).lineLimit(1).minimumScaleFactor(0.8)
            }
            ForEach(Array(g.rows.enumerated()), id: \.offset) { i, r in
                if i > 0 { gap(s.gapRow) }
                RowView(r: r, l: l, width: width, color: g.color, c: c)
            }
        }
        .frame(width: width, alignment: .topLeading)
    }

    /** Icon, the provider's name in its color, Demo, and the freshness dot at the right */
    private var header: some View {
        let s = l.scale
        let slot = s.icon * l.iconSlot
        return HStack(spacing: 0) {
            Group {
                if let icon {
                    let box = iconFit(Double(icon.size.width / icon.size.height), s.icon)
                    Image(nsImage: icon).resizable().interpolation(.high).frame(width: box.w, height: box.h)
                } else {
                    Text(letters(g.provider))
                        .font(.system(size: s.icon * 0.72, weight: .bold))
                        .foregroundColor(hex(g.color))
                        .lineLimit(1)
                        .minimumScaleFactor(0.5)
                }
            }
            .frame(width: slot, height: s.icon)
            space(5)
            HStack(alignment: .lastTextBaseline, spacing: 0) {
                Text(g.name).font(.system(size: s.name, weight: .semibold)).foregroundColor(hex(g.color)).lineLimit(1).fixedSize()
                ForEach(g.extras, id: \.self) { t in
                    space(5)
                    Text(t).font(.system(size: s.headerSmall)).foregroundColor(c.sub).lineLimit(1).minimumScaleFactor(0.8)
                }
            }
            Spacer(minLength: 0)
            if let f = g.fresh {
                if !g.freshText.isEmpty {
                    Text(g.freshText).font(.system(size: s.headerSmall)).foregroundColor(c.sub).lineLimit(1)
                    space(3)
                }
                Circle().fill(hex(f.color)).frame(width: 6, height: 6)
            }
        }
        .frame(width: width, height: s.header)
    }
}

private struct RowView: View {
    let r: HomeRow
    let l: HomeLayout
    let width: Double
    let color: String
    let c: Palette

    var body: some View {
        let s = l.scale
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .bottom, spacing: 0) {
                label
                Spacer(minLength: 0)
                Text(r.pct)
                    .font(.system(size: s.pct, weight: .semibold))
                    .foregroundColor(r.dim ? c.sub : c.text)
                    .lineLimit(1)
                    .fixedSize()
            }
            .frame(width: width, height: s.lineHeight)
            gap(s.gapBar)
            bar(s.bar)
            if s.sub {
                gap(s.gapSub)
                timeLine(s)
            }
        }
    }

    @ViewBuilder private var label: some View {
        let t = Text(r.label).font(.system(size: l.labelSize)).foregroundColor(r.missing ? c.sub : c.text).lineLimit(1)
        if let room = r.labelRoom {
            t.truncationMode(.tail).frame(width: room, alignment: .leading)
        } else {
            t.fixedSize()
        }
    }

    /** The track, and over it what is left, what is likely used before the reset and the recent consumption */
    private func bar(_ h: Double) -> some View {
        ZStack(alignment: .topLeading) {
            Steps(steps: trackShape(width, h)).fill(hex(TRACK_COLOR, r.missing ? 0.12 : 0.25))
            ForEach(Array(r.barPieces(width: width, height: h, color: color).enumerated()), id: \.offset) { _, p in
                Steps(steps: barShape(p.x, p.w, h, leftCap: p.leftCap, rightCap: p.rightCap, concaveLeft: p.concaveLeft))
                    .fill(hex(p.color, p.alpha))
            }
        }
        .frame(width: width, height: h)
    }

    /** The reset or run-out time (a countdown within a day), or what the limit is waiting for */
    private func timeLine(_ s: HomeScale) -> some View {
        let size = l.smallSize
        return HStack(spacing: 0) {
            if r.missing {
                mark(.none, size)
                Text(r.missingText).font(.system(size: size)).foregroundColor(c.sub).lineLimit(1)
            } else if let t = r.time {
                mark(t.mark, size)
                if let at = t.timer {
                    // A running countdown, in a box as wide as its digits (the text would take the whole line)
                    Text(Date(timeIntervalSince1970: at / 1000), style: .timer)
                        .font(.system(size: size))
                        .foregroundColor(c.sub)
                        .lineLimit(1)
                        .multilineTextAlignment(.leading)
                        .frame(width: timerWidth(at, l.now, size), alignment: .leading)
                } else {
                    Text(t.text).font(.system(size: size)).foregroundColor(c.sub).lineLimit(1)
                }
            }
            Spacer(minLength: 0)
        }
        .frame(width: width, height: s.subHeight)
    }

    private func mark(_ m: HomeMark, _ size: Double) -> some View {
        HStack(spacing: 0) {
            Image(systemName: symbol(m)).resizable().scaledToFit().frame(width: size - 1, height: size - 1).foregroundColor(c.sub)
            space(2)
        }
    }
}

/** The large size's chart: its heading and the providers, this week's weekly usage overlaid, and the days under it */
private struct ChartView: View {
    let chart: Chart
    let l: HomeLayout
    let c: Palette

    var body: some View {
        let s = l.scale
        let w = l.inner
        let h = l.chartHeight
        let edges = [0] + chart.days + [w]
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Text("Weekly usage").font(.system(size: s.name, weight: .semibold)).foregroundColor(c.text).lineLimit(1)
                Spacer(minLength: 0)
                if let legend = chart.legend {
                    ForEach(Array(legend.enumerated()), id: \.offset) { i, item in
                        if i > 0 { space(10) }
                        Circle().fill(hex(item.color)).frame(width: 7, height: 7)
                        space(4)
                        Text(item.name).font(.system(size: s.small)).foregroundColor(c.sub).lineLimit(1)
                    }
                } else {
                    Text("No weekly data yet").font(.system(size: s.small)).foregroundColor(c.sub).lineLimit(1).minimumScaleFactor(0.8)
                }
            }
            .frame(width: w)
            gap(4)
            plot(w, h)
            gap(TREND_LABEL_GAP)
            HStack(spacing: 0) {
                ForEach(Array(chart.labels.enumerated()), id: \.offset) { i, label in
                    Text(label.text)
                        .font(.system(size: s.small, weight: label.today ? .semibold : .regular))
                        .foregroundColor(label.today ? c.text : c.sub)
                        .lineLimit(1)
                        .frame(width: max(0, edges[i + 1] - edges[i]))
                }
            }
            .frame(width: w, alignment: .leading)
        }
    }

    private func plot(_ w: Double, _ h: Double) -> some View {
        let track = hex(TRACK_COLOR)
        return ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 8).fill(track.opacity(0.1))
            // The lines between days
            ForEach(Array(chart.days.enumerated()), id: \.offset) { _, x in
                Polyline(points: [CGPoint(x: x, y: 0), CGPoint(x: x, y: h)]).stroke(track.opacity(0.15), lineWidth: 0.5)
            }
            // Each provider's weekly resets (dashed) and its even pace through the cycle, under the usage
            ForEach(Array(chart.resets.enumerated()), id: \.offset) { _, m in
                Polyline(points: [CGPoint(x: m.x, y: 0), CGPoint(x: m.x, y: h)])
                    .stroke(hex(m.color, 0.8), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
            }
            ForEach(Array(chart.guides.enumerated()), id: \.offset) { _, g in
                Polyline(points: [CGPoint(x: g.from.x, y: g.from.y), CGPoint(x: g.to.x, y: g.to.y)]).stroke(hex(g.color, 0.45), lineWidth: 1)
            }
            // The scale: 0%, 50% and 100% stronger, 25% and 75% fainter
            ForEach([0.0, 25, 50, 75, 100], id: \.self) { level in
                let y = chartY(level, height: h)
                Polyline(points: [CGPoint(x: 0, y: y), CGPoint(x: w, y: y)])
                    .stroke(track.opacity(level == 25 || level == 75 ? 0.15 : 0.3), lineWidth: 0.5)
            }
            Text("100%").font(.system(size: 8)).foregroundColor(track.opacity(0.9)).fixedSize()
                .offset(x: 4, y: chartY(100, height: h) + 1)
            Text("0%").font(.system(size: 8)).foregroundColor(track.opacity(0.9)).fixedSize()
                .offset(x: 4, y: chartY(0, height: h) - 12)
            // Each line lightly filled under it, then the lines, a dot at each one's latest value
            ForEach(Array(chart.lines.enumerated()), id: \.offset) { _, series in
                ForEach(Array(series.lines.enumerated()), id: \.offset) { _, line in
                    if line.count >= 2 {
                        Steps(steps: area(line, h)).fill(hex(series.color, 0.12))
                    }
                }
            }
            ForEach(Array(chart.lines.enumerated()), id: \.offset) { _, series in
                ForEach(Array(series.lines.enumerated()), id: \.offset) { _, line in
                    if line.count == 1 {
                        dot(line[0], series.color)
                    } else {
                        Polyline(points: line.map { CGPoint(x: $0.x, y: $0.y) }).stroke(hex(series.color), lineWidth: 2.5)
                    }
                }
                if let last = series.lines.last?.last { dot(last, series.color) }
            }
            // The forecasts on top (dotted), a ring where the limit would be reached before the reset
            ForEach(Array(chart.forecasts.enumerated()), id: \.offset) { _, f in
                Polyline(points: [CGPoint(x: f.from.x, y: f.from.y), CGPoint(x: f.to.x, y: f.to.y)])
                    .stroke(hex(f.color, 0.9), style: StrokeStyle(lineWidth: 1.5, dash: [2, 2.5]))
                if f.runsOut {
                    Circle().stroke(hex(f.color), lineWidth: 1.5).frame(width: 6, height: 6).offset(x: f.to.x - 3, y: f.to.y - 3)
                }
            }
        }
        .frame(width: w, height: h, alignment: .topLeading)
    }

    private func dot(_ p: XY, _ color: String) -> some View {
        Circle().fill(hex(color)).frame(width: 5, height: 5).offset(x: p.x - 2.5, y: p.y - 2.5)
    }

    private func area(_ line: [XY], _ h: Double) -> [ShapeStep] {
        var steps: [ShapeStep] = [.move(line[0].x, h)]
        steps += line.map { .line($0.x, $0.y) }
        steps += [.line(line[line.count - 1].x, h), .close]
        return steps
    }
}
