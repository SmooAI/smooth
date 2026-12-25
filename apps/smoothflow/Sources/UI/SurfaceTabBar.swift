import AppKit

/// The tab strip above the pane area. Quiet by design — Presence spends color
/// on state, so an active tab lifts softly on the warm ground instead of wearing
/// accent chrome. Hidden entirely while there is a single tab.
@MainActor
final class SurfaceTabBar: NSView {
    var onSelect: ((Int) -> Void)?
    var onClose: ((Int) -> Void)?
    var onNew: (() -> Void)?

    private let row = NSStackView()
    private let hairline = NSView()

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        row.orientation = .horizontal
        row.spacing = Theme.Space.xs
        row.alignment = .centerY
        row.setClippingResistancePriority(.defaultLow, for: .horizontal)
        row.edgeInsets = NSEdgeInsets(top: 0, left: Theme.Space.md, bottom: 0, right: Theme.Space.md)
        row.translatesAutoresizingMaskIntoConstraints = false
        hairline.wantsLayer = true
        hairline.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        addSubview(hairline)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor), row.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: topAnchor), row.bottomAnchor.constraint(equalTo: bottomAnchor),
            hairline.leadingAnchor.constraint(equalTo: leadingAnchor), hairline.trailingAnchor.constraint(equalTo: trailingAnchor),
            hairline.bottomAnchor.constraint(equalTo: bottomAnchor), hairline.heightAnchor.constraint(equalToConstant: 1),
            heightAnchor.constraint(equalToConstant: Theme.Chrome.tabBarHeight),
        ])
        applyAppearance()
        // A plain NSView is not an accessibility element by default, so without
        // this the strip has an identifier nothing can look up.
        setAccessibilityElement(true)
        setAccessibilityIdentifier("center.tabbar")
        setAccessibilityRole(.tabGroup)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyAppearance()
    }

    /// One tab's views, kept so an update can restyle instead of rebuild.
    private struct Cell {
        let view: NSView
        let button: NSButton
        let close: NSButton
    }

    private var cells: [Cell] = []
    private var shown: (titles: [String], active: Int) = ([], -1)

    /// How an update reaches the strip (SMOODEV-4127): nothing when nothing
    /// changed (every render calls this), in place when only titles or the
    /// active tab did, a rebuild only when tabs came or went.
    enum Change: Equatable { case none, restyle, rebuild }

    static func change(from old: (titles: [String], active: Int), to new: (titles: [String], active: Int)) -> Change {
        if old.titles == new.titles, old.active == new.active { return .none }
        return old.titles.count == new.titles.count ? .restyle : .rebuild
    }

    func update(titles: [String], active: Int) {
        let change = Self.change(from: shown, to: (titles, active))
        shown = (titles, active)
        switch change {
        case .none:
            return
        case .restyle where cells.count == titles.count:
            for (i, title) in titles.enumerated() { style(cells[i], title: title, active: i == active) }
            return
        case .restyle where titles.count < 2:
            return // a lone tab has no strip to restyle
        case .restyle, .rebuild:
            break
        }
        row.arrangedSubviews.forEach { $0.removeFromSuperview() }
        cells = []
        isHidden = titles.count < 2
        guard titles.count > 1 else { return }
        for (i, title) in titles.enumerated() {
            let c = tab(title, index: i, active: i == active)
            cells.append(c)
            row.addArrangedSubview(c.view)
        }
        let plus = NSButton(title: "+", target: self, action: #selector(newTab))
        if let sym = NSImage(systemSymbolName: "plus", accessibilityDescription: "New Tab") {
            plus.image = sym
            plus.imagePosition = .imageOnly
        }
        plus.isBordered = false
        plus.contentTintColor = Theme.muted
        plus.setAccessibilityIdentifier("center.tab.new")
        plus.toolTip = "New Tab"
        plus.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            plus.widthAnchor.constraint(equalToConstant: 24),
            plus.heightAnchor.constraint(equalToConstant: 24),
        ])
        row.addArrangedSubview(plus)
    }

    /// Tab `index`'s cell, while the strip shows — where ⌘⇧R's popover points.
    func cell(at index: Int) -> NSView? {
        guard !isHidden, cells.indices.contains(index) else { return nil }
        return cells[index].view
    }

    private func applyAppearance() {
        layer?.backgroundColor = Theme.cgColor(Theme.ground, for: self)
        hairline.layer?.backgroundColor = Theme.cgColor(Theme.border, for: self)
        for (i, c) in cells.enumerated() {
            style(c, title: c.button.title, active: i == shown.active)
        }
    }

    private func style(_ c: Cell, title: String, active: Bool) {
        if c.button.title != title { c.button.title = title }
        c.button.font = active ? Theme.NSFontStyle.uiSmallSemibold : Theme.NSFontStyle.uiSmall
        c.button.contentTintColor = active ? Theme.ink : Theme.muted
        c.close.contentTintColor = active ? Theme.muted : Theme.faint
        c.view.layer?.backgroundColor = active ? Theme.cgColor(Theme.surface, for: self) : NSColor.clear.cgColor
        c.view.layer?.borderColor = active ? Theme.cgColor(Theme.borderStrong, for: self) : NSColor.clear.cgColor
    }

    private func tab(_ title: String, index: Int, active: Bool) -> Cell {
        let button = NSButton(title: title, target: self, action: #selector(select(_:)))
        button.tag = index
        button.isBordered = false
        button.controlSize = .small
        button.setAccessibilityIdentifier("center.tab.\(index)")
        // Many tabs share the strip; they never widen the window.
        button.lineBreakMode = .byTruncatingTail
        button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let close = NSButton(title: "×", target: self, action: #selector(close(_:)))
        close.tag = index
        close.isBordered = false
        close.controlSize = .small
        close.font = Theme.NSFontStyle.uiSmall
        close.setAccessibilityIdentifier("center.tab.close.\(index)")
        close.toolTip = "Close Tab"

        let labels = NSStackView(views: [button, close])
        labels.orientation = .horizontal
        labels.alignment = .centerY
        labels.spacing = Theme.Space.xxs
        labels.translatesAutoresizingMaskIntoConstraints = false

        let pill = NSView()
        pill.wantsLayer = true
        pill.layer?.cornerRadius = Theme.Radius.sm
        pill.layer?.borderWidth = 1
        pill.translatesAutoresizingMaskIntoConstraints = false
        pill.addSubview(labels)
        NSLayoutConstraint.activate([
            labels.leadingAnchor.constraint(equalTo: pill.leadingAnchor, constant: Theme.Space.sm + 2),
            labels.trailingAnchor.constraint(equalTo: pill.trailingAnchor, constant: -Theme.Space.xs),
            labels.topAnchor.constraint(equalTo: pill.topAnchor, constant: Theme.Space.xxs),
            labels.bottomAnchor.constraint(equalTo: pill.bottomAnchor, constant: -Theme.Space.xxs),
        ])
        let c = Cell(view: pill, button: button, close: close)
        style(c, title: title, active: active)
        return c
    }

    /// Which tab a point in the strip falls on: the cell whose span covers
    /// `x`, so the gap between two tabs closes neither.
    static func tabIndex(atX x: CGFloat, spans: [ClosedRange<CGFloat>]) -> Int? {
        spans.firstIndex { $0.contains(x) }
    }

    /// Middle-click closes a tab, as in every browser and terminal. The
    /// buttons do not take the other mouse button, so it reaches the strip.
    override func otherMouseUp(with event: NSEvent) {
        guard event.buttonNumber == 2, !isHidden else { return super.otherMouseUp(with: event) }
        let x = convert(event.locationInWindow, from: nil).x
        let spans = cells.map { c -> ClosedRange<CGFloat> in
            let f = c.view.convert(c.view.bounds, to: self)
            return f.minX...f.maxX
        }
        if let i = Self.tabIndex(atX: x, spans: spans) { onClose?(i) }
    }

    @objc private func select(_ sender: NSButton) { onSelect?(sender.tag) }
    @objc private func close(_ sender: NSButton) { onClose?(sender.tag) }
    @objc private func newTab() { onNew?() }
}
