// The Overview in Headroom's window: each provider with every limit and its facts, as the widget's details screen shows them
// (detailModel). Laid out once per change into a short list of shapes and texts, which drawing (and scrolling) only replays; laid
// out again when the values change, every 30 seconds while it is shown (the ages and times move on), and when the look changes.
// The sizes and colors are the Windows client's (clients/windows/src/details.rs).

import AppKit
import HeadroomKit

/** The window's colors, light and dark */
struct WindowColors {
    var bg: NSColor
    var side: NSColor
    var selected: NSColor
    var card: NSColor
    var tile: NSColor
    var ink: NSColor
    var sub: NSColor
    var track: NSColor
    var warn: NSColor

    static let dark = WindowColors(bg: color("#18181b"), side: color("#111113"), selected: color("#2c2c32"), card: color("#212125"),
                                   tile: color("#2a2a2f"), ink: color("#f2f2f5"), sub: color("#9d9da6"), track: color("#36363c"),
                                   warn: color("#ffb35c"))
    static let light = WindowColors(bg: color("#f4f4f6"), side: color("#e9e9ed"), selected: color("#d9d9e1"), card: color("#ffffff"),
                                    tile: color("#f1f1f5"), ink: color("#1d1d1f"), sub: color("#6b6b72"), track: color("#e1e1e6"),
                                    warn: color("#a45f00"))

    /** As the view's look is (the window's, which the theme sets) */
    static func of(_ appearance: NSAppearance) -> WindowColors {
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
    }

    /** A color that follows the look it is drawn in */
    static func dynamic(_ pick: @escaping (WindowColors) -> NSColor) -> NSColor {
        NSColor(name: nil) { pick(of($0)) }
    }
}

private let RECENT = "#6B7280"
private let PAD: CGFloat = 28
private let CARD_PAD: CGFloat = 16
private let GAP: CGFloat = 12
private let TILE_GAP: CGFloat = 6
private let ICON: CGFloat = 18

/** The fonts, made once */
private enum Fonts {
    static let title = NSFont.systemFont(ofSize: 22, weight: .semibold)
    static let name = NSFont.systemFont(ofSize: 15, weight: .bold)
    static let body = NSFont.systemFont(ofSize: 13)
    static let strong = NSFont.systemFont(ofSize: 13, weight: .semibold)
    static let left = NSFont.monospacedDigitSystemFont(ofSize: 14, weight: .semibold)
    static let small = NSFont.systemFont(ofSize: 12)
    static let caption = NSFont.systemFont(ofSize: 11.5)
    static let value = NSFont.monospacedDigitSystemFont(ofSize: 13.5, weight: .semibold)
}

/** What is drawn: laid out once, replayed by each draw */
private enum Op {
    case fill(CGRect, CGFloat, NSColor)
    case oval(CGRect, NSColor)
    case text(NSAttributedString, CGRect)
    case image(NSImage, CGRect)
    case bar(CGRect, Pieces?, String, NSColor)

    var rect: CGRect {
        switch self {
        case .fill(let r, _, _), .oval(let r, _), .text(_, let r), .image(_, let r), .bar(let r, _, _, _): return r
        }
    }
}

/** A text of at most `width`, wrapped, and its size */
private func measure(_ s: String, _ font: NSFont, _ color: NSColor, _ width: CGFloat) -> (NSAttributedString, CGSize) {
    let a = NSAttributedString(string: s, attributes: [.font: font, .foregroundColor: color])
    let r = a.boundingRect(with: NSSize(width: max(1, width), height: 10_000), options: [.usesLineFragmentOrigin, .usesFontLeading])
    return (a, CGSize(width: ceil(r.width), height: ceil(r.height)))
}

/** A part of the Overview for VoiceOver, as laid out: a key that stays the same while it is shown ("footer", "note", a provider,
 * a provider's limit or its missing 5-hour row), where it is, what it reads, and (a card) its limits */
private struct AxItem {
    var key: String
    var rect: CGRect
    var text: String
    var group = false
    var children: [AxItem] = []
}

/** A part of the Overview as VoiceOver reads it, where it is drawn now. Kept while its part is shown, its text and place
 * updated in place */
private final class AxBox: NSAccessibilityElement {
    private weak var view: NSView?
    private var rect: CGRect
    private var text = ""
    private let group: Bool

    init(_ view: NSView, group: Bool, parent: Any) {
        self.view = view
        self.group = group
        rect = .zero
        super.init()
        setAccessibilityRole(group ? .group : .staticText)
        setAccessibilityParent(parent)
    }

    /** Takes its place and text; whether the text changed (it is then told to VoiceOver) */
    func update(_ rect: CGRect, _ next: String) -> Bool {
        self.rect = rect
        if next == text { return false }
        text = next
        if group {
            setAccessibilityLabel(next)
        } else {
            setAccessibilityValue(next)
        }
        return true
    }

    override func isAccessibilityElement() -> Bool { true }

    override func accessibilityFrame() -> NSRect {
        guard let v = view, let w = v.window else { return .zero }
        return w.convertToScreen(v.convert(rect, to: nil))
    }
}

/** A text without the symbol it starts with (↻, ⚠, ✓, …): those aren't read well */
private func spoken(_ s: String) -> String {
    let start = s.unicodeScalars.firstIndex { CharacterSet.alphanumerics.contains($0) || $0 == "+" || $0 == "≈" } ?? s.unicodeScalars.endIndex
    return String(s.unicodeScalars[start...])
}

final class OverviewView: NSView {
    private let app: AppState
    /** The icon drawn for a provider (nil: a dot in its color) */
    var icon: (String) -> NSImage? = { _ in nil }
    private var ops: [Op] = []
    private var height: CGFloat = 0
    /** What VoiceOver reads: the line on the right of the heading, then each provider's card with its limits in it */
    private var axItems: [AxItem] = []
    /** The elements made from them by key, once accessibility has asked (nil until then: none are made), and the view's own */
    private var axBoxes: [String: AxBox]?
    private var axChildren: [Any] = []

    init(app: AppState) {
        self.app = app
        super.init(frame: NSRect(x: 0, y: 0, width: 600, height: 400))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("not used")
    }

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { true }

    override var acceptsFirstResponder: Bool { true }

    /** Scrolled with the arrows, Page Up and Down, Home and End (and the space bar, as a page) */
    override func keyDown(with event: NSEvent) {
        guard let clip = enclosingScrollView?.contentView else { return super.keyDown(with: event) }
        let y = clip.bounds.minY
        let page = clip.bounds.height * 0.9
        let to: CGFloat
        switch event.specialKey {
        case .upArrow?: to = y - 40
        case .downArrow?: to = y + 40
        case .pageUp?: to = y - page
        case .pageDown?: to = y + page
        case .home?: to = 0
        case .end?: to = frame.height
        default:
            if event.charactersIgnoringModifiers == " " {
                to = event.modifierFlags.contains(.shift) ? y - page : y + page
            } else {
                // Esc and the rest as the key bindings say (Esc is cancelOperation, which closes the window)
                return interpretKeyEvents([event])
            }
        }
        let most = max(0, frame.height - clip.bounds.height)
        clip.scroll(to: NSPoint(x: 0, y: min(most, max(0, to)).rounded()))
        enclosingScrollView?.reflectScrolledClipView(clip)
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        reload()
    }

    /** Takes the values again and lays them out (only while it is in a window) */
    func reload() {
        guard window != nil, let clip = enclosingScrollView?.contentView else { return }
        let w = clip.bounds.width
        let c = WindowColors.of(effectiveAppearance)
        let now = Double(nowMs())
        let (mode, sharedView, (footer, warn)) = app.with { s in (s.mode, s.view, s.footer(now: nowMs())) }
        let view: View?
        switch mode {
        case .demo: view = sanitizeView(demoBody(now))
        case .live: view = sharedView
        case .setup: view = nil
        }
        let details = view.map { detailModel($0, now, TimeZone.current) } ?? []
        var out: [Op] = []
        var items: [AxItem] = []
        var y: CGFloat = 22
        // The heading, and where the values come from on its right
        let (fl, fs) = measure(footer, Fonts.caption, warn ? c.warn : c.sub, w - 2 * PAD)
        out.append(.text(fl, CGRect(x: w - PAD - fs.width, y: y + 9, width: fs.width, height: fs.height)))
        if !footer.isEmpty {
            items.append(AxItem(key: "footer", rect: CGRect(x: w - PAD - fs.width, y: y + 9, width: fs.width, height: fs.height), text: spoken(footer)))
        }
        let (tl, ts) = measure("Overview", Fonts.title, c.ink, max(1, w - 2 * PAD - fs.width - 12))
        out.append(.text(tl, CGRect(origin: CGPoint(x: PAD, y: y), size: ts)))
        y += 46
        if details.isEmpty {
            let note = mode == .setup ? "Set your server and read token under Connection." : "Nothing to show yet."
            let (nl, ns) = measure(note, Fonts.body, c.sub, w - 2 * PAD)
            out.append(.text(nl, CGRect(origin: CGPoint(x: PAD, y: y), size: ns)))
            items.append(AxItem(key: "note", rect: CGRect(origin: CGPoint(x: PAD, y: y), size: ns), text: note))
            y += ns.height
        }
        for d in details {
            let cw = w - 2 * PAD
            var inner: [Op] = []
            var limits: [AxItem] = []
            let h = section(d, PAD, y, cw, c, &inner, &limits)
            out.append(.fill(CGRect(x: PAD, y: y, width: cw, height: h), 12, c.card))
            out += inner
            items.append(AxItem(key: "p:" + d.provider, rect: CGRect(x: PAD, y: y, width: cw, height: h), text: sectionLabel(d), group: true,
                                children: limits))
            y += h + GAP
        }
        ops = out
        axItems = items
        syncAccessibility()
        height = y + 16
        let fullHeight = max(height, clip.bounds.height)
        if frame.width != w || frame.height != fullHeight {
            setFrameSize(NSSize(width: w, height: fullHeight))
            // A scroller that takes room (not an overlay one) came or went with the height: laid out again for the new width
            enclosingScrollView?.tile()
            if clip.bounds.width != w && !again {
                again = true
                defer { again = false }
                reload()
                return
            }
        }
        needsDisplay = true
    }

    /** Laying out a second time, for the width a scroller left */
    private var again = false

    /** A provider's card: its header, then why it shows nothing or what went wrong, then each limit. Its height */
    private func section(_ d: DetailProvider, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ c: WindowColors, _ out: inout [Op],
                         _ ax: inout [AxItem]) -> CGFloat {
        let key = "p:" + d.provider
        let (ix, iw) = (x + CARD_PAD, w - 2 * CARD_PAD)
        var y = top + CARD_PAD
        // Header: the icon, the name in the provider's color, the plan; on the right which PC fetched, how long ago, and the dot
        let cy = y + 10
        if let image = icon(d.provider) {
            let size = iconBox(image.size.height > 0 ? image.size.width / image.size.height : 1, ICON)
            out.append(.image(image, CGRect(x: ix + (ICON - size.width) / 2, y: cy - size.height / 2, width: size.width, height: size.height)))
        } else {
            out.append(.oval(CGRect(x: ix + ICON / 2 - 6, y: cy - 6, width: 12, height: 12), color(d.color)))
        }
        let (nl, ns) = measure(d.name, Fonts.name, color(d.color), iw)
        out.append(.text(nl, CGRect(origin: CGPoint(x: ix + ICON + 8, y: y), size: ns)))
        if let plan = d.plan {
            let (pl, ps) = measure(plan, Fonts.small, c.sub, iw / 2)
            out.append(.text(pl, CGRect(origin: CGPoint(x: ix + ICON + 14 + ns.width, y: y + 3), size: ps)))
        }
        let from = [d.collector ?? "", d.age].filter { !$0.isEmpty }.joined(separator: " · ")
        let dotX = ix + iw - 4
        out.append(.oval(CGRect(x: dotX - 4, y: cy - 4, width: 8, height: 8), color(d.fresh.color)))
        if !from.isEmpty {
            let (fl, fs) = measure(from, Fonts.caption, c.sub, iw / 2)
            out.append(.text(fl, CGRect(origin: CGPoint(x: dotX - 12 - fs.width, y: y + 3), size: fs)))
        }
        y += 30
        if let m = d.message {
            let (ml, ms) = measure(m.text, Fonts.strong, c.ink, iw)
            out.append(.text(ml, CGRect(origin: CGPoint(x: ix, y: y), size: ms)))
            y += ms.height
            if !m.hint.isEmpty {
                let (hl, hs) = measure(m.hint, Fonts.small, c.sub, iw)
                out.append(.text(hl, CGRect(origin: CGPoint(x: ix, y: y + 2), size: hs)))
                y += 2 + hs.height
            }
            y += 10
        }
        if d.missingFiveHour {
            let (ll, ls) = measure("5h limit", Fonts.body, c.ink, iw)
            out.append(.text(ll, CGRect(origin: CGPoint(x: ix, y: y), size: ls)))
            let (dl, ds) = measure("—", Fonts.left, c.sub, iw)
            out.append(.text(dl, CGRect(origin: CGPoint(x: ix + iw - ds.width, y: y - 1), size: ds)))
            out.append(.bar(CGRect(x: ix, y: y + 22, width: iw, height: 6), nil, d.color, c.track))
            let (al, avs) = measure("Not available", Fonts.small, c.sub, iw)
            out.append(.text(al, CGRect(origin: CGPoint(x: ix, y: y + 32), size: avs)))
            ax.append(AxItem(key: key + "/missing", rect: CGRect(x: ix, y: y, width: iw, height: 48), text: "5h limit, Not available"))
            y += 56
        }
        for (n, l) in d.limits.enumerated() {
            if n > 0 || d.missingFiveHour { y += 8 }
            let h = limit(l, d.color, ix, y, iw, c, &out)
            ax.append(AxItem(key: key + "/l:" + l.id, rect: CGRect(x: ix, y: y, width: iw, height: h), text: limitLabel(l)))
            y += h
        }
        return y - top + CARD_PAD - 4
    }

    /** One limit: its name and what is left, the bar, then its facts as tiles (Reset, Forecast, Confidence; Pace, Recent) */
    private func limit(_ l: DetailLimit, _ hex: String, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let a: CGFloat = l.old ? 0.6 : 1
        var y = top
        let (lt, ls) = measure(l.left, Fonts.left, c.ink.withAlphaComponent(a), w)
        out.append(.text(lt, CGRect(origin: CGPoint(x: x + w - ls.width, y: y - 1), size: ls)))
        let (nt, ns) = measure(l.label, Fonts.body, c.ink.withAlphaComponent(a), max(1, w - ls.width - 12))
        out.append(.text(nt, CGRect(origin: CGPoint(x: x, y: y), size: ns)))
        out.append(.bar(CGRect(x: x, y: y + 22, width: w, height: 6), l.pieces, hex, c.track))
        y += 36
        // Three columns: the first three tiles on a row, then Pace two columns wide and Recent
        let col = (w - 2 * TILE_GAP) / 3
        var rows: [[(Tile, CGFloat)]] = [[]]
        var used = 0
        for t in l.tiles {
            let span = t.wide ? 2 : 1
            if used + span > 3 {
                rows.append([])
                used = 0
            }
            rows[rows.count - 1].append((t, col * CGFloat(span) + TILE_GAP * CGFloat(span - 1)))
            used += span
        }
        for row in rows {
            var drawn: [(CGFloat, [Op])] = []
            var h: CGFloat = 0
            var tx = x
            for (t, tw) in row {
                var inner: [Op] = []
                h = max(h, tile(t, tx, y, tw, a, c, &inner))
                drawn.append((tw, inner))
                tx += tw + TILE_GAP
            }
            tx = x
            for (tw, inner) in drawn {
                out.append(.fill(CGRect(x: tx, y: y, width: tw, height: h), 8, c.tile))
                out += inner
                tx += tw + TILE_GAP
            }
            y += h + TILE_GAP
        }
        return y - top - TILE_GAP
    }

    /** A tile: its caption, value and gray line. Its height */
    private func tile(_ t: Tile, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ a: CGFloat, _ c: WindowColors, _ out: inout [Op]) -> CGFloat {
        let inner = max(1, w - 20)
        var y = top + 8
        let (cl, cs) = measure(t.caption, Fonts.caption, c.sub.withAlphaComponent(a), inner)
        out.append(.text(cl, CGRect(origin: CGPoint(x: x + 10, y: y), size: cs)))
        y += cs.height + 1
        let (vl, vs) = measure(t.main, Fonts.value, (t.warn ? c.warn : c.ink).withAlphaComponent(a), inner)
        out.append(.text(vl, CGRect(origin: CGPoint(x: x + 10, y: y), size: vs)))
        y += vs.height
        if !t.sub.isEmpty {
            let (sl, ss) = measure(t.sub, Fonts.caption, c.sub.withAlphaComponent(a), inner)
            out.append(.text(sl, CGRect(origin: CGPoint(x: x + 10, y: y), size: ss)))
            y += ss.height
        }
        return y - top + 8
    }

    // MARK: Accessibility

    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { .group }
    override func accessibilityLabel() -> String? { "Overview" }

    override func accessibilityChildren() -> [Any]? {
        if axBoxes == nil {
            // Asked for the first time: made now, and kept up to date with each layout from here on
            axBoxes = [:]
            syncAccessibility(tell: false)
        }
        return axChildren
    }

    /** The elements brought to the layout just made (once accessibility has asked for them): each part keeps its element while it is
     * shown, its text and place updated (a changed text is told); parts that came or went change the list, which is told too */
    private func syncAccessibility(tell: Bool = true) {
        guard let old = axBoxes else { return }
        var kept: [String: AxBox] = [:]
        var changed: [AxBox] = []
        var added = false
        func box(_ item: AxItem, parent: Any) -> AxBox {
            let b: AxBox
            if let found = old[item.key] {
                b = found
                if b.update(item.rect, item.text) { changed.append(b) }
            } else {
                b = AxBox(self, group: item.group, parent: parent)
                _ = b.update(item.rect, item.text)
                added = true
            }
            kept[item.key] = b
            if item.group {
                let children = item.children.map { box($0, parent: b) }
                let before = (b.accessibilityChildren() ?? []).compactMap { $0 as? AxBox }
                if before.count != children.count || zip(before, children).contains(where: { $0 !== $1 }) {
                    b.setAccessibilityChildren(children)
                    added = true
                }
            }
            return b
        }
        let before = axChildren.compactMap { $0 as? AxBox }
        let after = axItems.map { box($0, parent: self) }
        // A part gone, or the cards in another order
        let moved = before.count != after.count || zip(before, after).contains(where: { $0 !== $1 })
        axChildren = after
        axBoxes = kept
        guard tell else { return }
        for b in changed {
            NSAccessibility.post(element: b, notification: b.accessibilityRole() == .group ? .titleChanged : .valueChanged)
        }
        if added || moved { NSAccessibility.post(element: self, notification: .layoutChanged) }
    }

    /** A card as read: "Claude, Max, laptop 3m ago", then what went wrong and what to do */
    private func sectionLabel(_ d: DetailProvider) -> String {
        var parts = [d.name]
        if let plan = d.plan { parts.append(plan) }
        let age = d.age.isEmpty ? "" : d.age == "now" ? "just now" : "\(d.age) ago"
        let from = [d.collector ?? "", age].filter { !$0.isEmpty }.joined(separator: " ")
        if !from.isEmpty { parts.append(from) }
        if let m = d.message {
            parts.append(spoken(m.text))
            if !m.hint.isEmpty { parts.append(m.hint) }
        }
        return parts.joined(separator: ", ")
    }

    /** A limit as read: "5h limit, 65% left, Reset 10:31 in 3h, Forecast +12% by the reset, ..." */
    private func limitLabel(_ l: DetailLimit) -> String {
        var parts = [l.label, "\(spoken(l.left)) left"]
        if l.old { parts.append("an old value") }
        for t in l.tiles {
            parts.append([spoken(t.caption), t.main, t.sub].filter { !$0.isEmpty }.joined(separator: " "))
        }
        return parts.joined(separator: ", ")
    }

    override func draw(_ dirtyRect: NSRect) {
        WindowColors.of(effectiveAppearance).bg.setFill()
        dirtyRect.fill()
        for op in ops where op.rect.intersects(dirtyRect) {
            switch op {
            case let .fill(r, radius, c):
                c.setFill()
                NSBezierPath(roundedRect: r, xRadius: radius, yRadius: radius).fill()
            case let .oval(r, c):
                c.setFill()
                NSBezierPath(ovalIn: r).fill()
            case let .text(s, r):
                s.draw(with: r, options: [.usesLineFragmentOrigin, .usesFontLeading])
            case let .image(i, r):
                i.draw(in: r, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
            case let .bar(r, p, hex, track):
                bar(r, p, hex, track)
            }
        }
    }

    /** A limit's bar: the track, then what is likely left after the reset, what is likely used before it, and the recent use */
    private func bar(_ r: CGRect, _ p: Pieces?, _ hex: String, _ track: NSColor) {
        let shape = NSBezierPath(roundedRect: r, xRadius: r.height / 2, yRadius: r.height / 2)
        track.setFill()
        shape.fill()
        guard let p else { return }
        NSGraphicsContext.saveGraphicsState()
        shape.addClip()
        let fade: CGFloat = p.faded ? 0.45 : 1
        var bx = r.minX
        for (frac, c, a) in [(p.solid, hex, fade), (p.projected, hex, 0.35 * fade), (p.recent, RECENT, fade)] {
            let bw = CGFloat(frac) * r.width
            if frac > 0.0005 {
                color(c, a).setFill()
                NSBezierPath(rect: CGRect(x: bx, y: r.minY, width: bw, height: r.height)).fill()
            }
            bx += bw
        }
        NSGraphicsContext.restoreGraphicsState()
    }
}
