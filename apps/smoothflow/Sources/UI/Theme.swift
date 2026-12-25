import AppKit
import SwiftUI

/// Presence design tokens: warm ink in dark mode, warm alabaster in light mode.
/// Colour is spent on state and attention — coral for the primary action, amber
/// only for "needs you", online jade for live work, never teal chrome.
enum Theme {
    // MARK: - Dynamic colour helper

    private static func dynamic(dark: (CGFloat, CGFloat, CGFloat, CGFloat), light: (CGFloat, CGFloat, CGFloat, CGFloat)) -> NSColor {
        NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            let c = isDark ? dark : light
            return NSColor(srgbRed: c.0, green: c.1, blue: c.2, alpha: c.3)
        }
    }

    private static func rgb(_ hex: Int, alpha: CGFloat = 1) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
        (CGFloat((hex >> 16) & 0xff) / 255, CGFloat((hex >> 8) & 0xff) / 255, CGFloat(hex & 0xff) / 255, alpha)
    }

    /// Resolve a dynamic `NSColor` against a specific view's effective appearance
    /// for `CALayer` properties (which ignore `NSAppearance` once converted).
    @MainActor
    static func cgColor(_ color: NSColor, for view: NSView) -> CGColor {
        var resolved = color.cgColor
        view.effectiveAppearance.performAsCurrentDrawingAppearance {
            resolved = color.cgColor
        }
        return resolved
    }

    // MARK: - Surfaces & grounds

    /// Primary warm canvas (window shell, overview, new project, center surround).
    static let ground = dynamic(dark: rgb(0x171513), light: rgb(0xF5F2EC))
    /// Left sidebar warm rail — slightly lifted from `ground`, no desktop vibrancy bleed.
    static let sidebarGround = dynamic(dark: rgb(0x1C1917), light: rgb(0xEFECE5))
    /// Right inspector/chat panel ground — matches the sidebar's warmth.
    static let panelGround = dynamic(dark: rgb(0x1B1816), light: rgb(0xF8F6F1))
    /// Raised card, pane header, and agent bubble surface.
    static let surface = dynamic(dark: rgb(0x231F1C), light: rgb(0xFFFFFF))
    /// Hover surface, pill chip, secondary button, and elevated controls.
    static let surfaceElevated = dynamic(dark: rgb(0x2C2723), light: rgb(0xEFEBE3))
    /// Recessed input well (`WritingField`, `TextEditor`, code blocks).
    static let fieldGround = dynamic(dark: rgb(0x1A1715), light: rgb(0xFFFFFF))
    /// Quiet warm highlight for selected rows and active pills.
    static let selection = dynamic(dark: rgb(0xF5EFE6, alpha: 0.09), light: rgb(0x1F1B18, alpha: 0.075))
    /// Subtle hover wash on interactive rows.
    static let hover = dynamic(dark: rgb(0xF5EFE6, alpha: 0.05), light: rgb(0x1F1B18, alpha: 0.045))

    // MARK: - Hairlines & borders

    static let border = dynamic(dark: rgb(0xF5EFE6, alpha: 0.09), light: rgb(0x1F1B18, alpha: 0.10))
    static let borderStrong = dynamic(dark: rgb(0xF5EFE6, alpha: 0.17), light: rgb(0x1F1B18, alpha: 0.18))
    static let borderFocused = dynamic(dark: rgb(0xF5EFE6, alpha: 0.34), light: rgb(0x1F1B18, alpha: 0.34))

    // MARK: - Ink hierarchy

    static let ink = dynamic(dark: rgb(0xEFEAE2), light: rgb(0x1F1B18))
    static let muted = dynamic(dark: rgb(0xA89F94), light: rgb(0x635B52))
    static let faint = dynamic(dark: rgb(0x857C72), light: rgb(0x91877D))

    // MARK: - Attention & semantic colours

    /// The one affirmative action ("Answer", "Send", "Start", "Save"). Dark enough for white text.
    static let coral = dynamic(dark: rgb(0xCC5031), light: rgb(0xBE4424))
    static let coralHover = dynamic(dark: rgb(0xDB5F40), light: rgb(0xAA3A1C))
    static let coralWash = dynamic(dark: rgb(0xCC5031, alpha: 0.14), light: rgb(0xBE4424, alpha: 0.10))
    static let coralBorder = dynamic(dark: rgb(0xCC5031, alpha: 0.38), light: rgb(0xBE4424, alpha: 0.30))

    /// Reserved strictly for "needs you" (questions, approvals, limits, holds).
    static let amber = dynamic(dark: rgb(0xE8A62E), light: rgb(0xB57007))
    static let amberWash = dynamic(dark: rgb(0xE8A62E, alpha: 0.12), light: rgb(0xFEF3D6))
    static let amberBorder = dynamic(dark: rgb(0xE8A62E, alpha: 0.38), light: rgb(0xC9840F, alpha: 0.40))

    /// Awake / working / connected status.
    static let online = dynamic(dark: rgb(0x3EB884), light: rgb(0x1A8759))
    /// Error, dead session, destructive or diff removals.
    static let danger = dynamic(dark: rgb(0xE05A5A), light: rgb(0xC43434))
    static let dangerWash = dynamic(dark: rgb(0xE05A5A, alpha: 0.15), light: rgb(0xC43434, alpha: 0.10))
    /// Diff additions.
    static let added = dynamic(dark: rgb(0x52C17A), light: rgb(0x1C8A4B))

    /// Big Smooth's presence face (`th` teal → blue). Reserved for his mark, never chrome.
    static let teal = dynamic(dark: rgb(0x00A6A6), light: rgb(0x0E8C93))
    static let blue = dynamic(dark: rgb(0x2E62E6), light: rgb(0x1E4EC7))

    // MARK: - Terminal palettes

    /// The dark counterpart of `terminalLight`, on the dark `ground`.
    static let terminalDark = TerminalPalette(
        background: "#171513",
        foreground: "#EFEAE2",
        cursor: "#DB5F40",
        cursorText: "#171513",
        selectionBackground: "#3D352E",
        selectionForeground: "#EFEAE2",
        palette: [
            "#3A332D", "#E5686B", "#58C08A", "#E0B25A", "#7C9FF0", "#C98BD0", "#4FB9BC", "#CFC7BB",
            "#857C72", "#F08484", "#7AD3A3", "#F0C878", "#9DB8F6", "#DBA6E0", "#78CFD1", "#F7F3EC",
        ]
    )

    /// Light-mode terminal colours matched to the warm alabaster `ground` (#F5F2EC)
    /// and warm `ink` (#1F1B18). All 16 ANSI colours are tuned for clear contrast
    /// on the warm light background (no washed-out yellow or invisible white).
    struct TerminalPalette: Equatable, Sendable {
        let background: String
        let foreground: String
        let cursor: String
        let cursorText: String
        let selectionBackground: String
        let selectionForeground: String
        /// ANSI 0…15 (0-7 normal, 8-15 bright).
        let palette: [String]
    }

    static let terminalLight = TerminalPalette(
        background: "#F5F2EC",
        foreground: "#1F1B18",
        cursor: "#BE4424",
        cursorText: "#FAF8F4",
        selectionBackground: "#E4DDD0",
        selectionForeground: "#1F1B18",
        palette: [
            "#2D2824", // 0  black
            "#B83232", // 1  red
            "#1D7A4C", // 2  green
            "#9A6008", // 3  yellow
            "#2353B5", // 4  blue
            "#8E3B8A", // 5  magenta
            "#0D7A7E", // 6  cyan
            "#665E55", // 7  white (muted warm ink on light ground)
            "#7A7167", // 8  bright black (comments / dim)
            "#CE4432", // 9  bright red
            "#1A8A58", // 10 bright green
            "#AD6E0A", // 11 bright yellow
            "#2D62CC", // 12 bright blue
            "#A3489D", // 13 bright magenta
            "#108A8F", // 14 bright cyan
            "#1F1B18", // 15 bright white (bold ink)
        ]
    )

    // MARK: - Spacing, radii & chrome metrics

    enum Space {
        static let xxs: CGFloat = 4
        static let xs: CGFloat = 6
        static let sm: CGFloat = 8
        static let md: CGFloat = 12
        static let lg: CGFloat = 16
        static let xl: CGFloat = 24
        static let xxl: CGFloat = 32
    }

    enum Radius {
        static let sm: CGFloat = 6
        static let md: CGFloat = 8
        static let lg: CGFloat = 10
        static let xl: CGFloat = 12
    }

    enum Chrome {
        static let sidebarMinWidth: CGFloat = 256
        static let railMinWidth: CGFloat = 260
        static let boardRailMinWidth: CGFloat = 360
        static let tabBarHeight: CGFloat = 34
        static let paneHeaderHeight: CGFloat = 32
        static let pageMaxWidth: CGFloat = 920
        static let formMaxWidth: CGFloat = 760
        static let cardMinHeight: CGFloat = 122
    }

    // MARK: - Text styles

    enum TextStyle {
        static let pageTitle = Font.system(size: 26, weight: .bold)
        static let sectionTitle = Font.system(size: 16, weight: .semibold)
        static let panelTitle = Font.system(size: 15, weight: .semibold)
        static let cardTitle = Font.system(size: 13.5, weight: .semibold)
        static let body = Font.system(size: 13)
        static let callout = Font.system(size: 12.5)
        static let label = Font.system(size: 12, weight: .medium)
        static let caption = Font.system(size: 11.5)
        static let micro = Font.system(size: 10.5)
        static let sectionHeader = Font.system(size: 10.5, weight: .semibold)
    }

    enum NSFontStyle {
        static let uiBody = NSFont.systemFont(ofSize: 13, weight: .regular)
        static let uiSmall = NSFont.systemFont(ofSize: 11.5, weight: .regular)
        static let uiSmallMedium = NSFont.systemFont(ofSize: 11.5, weight: .medium)
        static let uiSmallSemibold = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        static let uiMicro = NSFont.systemFont(ofSize: 10.5, weight: .regular)
    }

    /// Short UI transition that honours Reduce Motion.
    static func transition(reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : .easeOut(duration: 0.14)
    }

    /// The app's monospace text: the bundled terminal family when it
    /// registered, so chrome and panes match (th-bcd819); else the system
    /// monospace design.
    static func mono(_ style: Font.TextStyle) -> Font {
        guard TerminalFont.registeredFamily != nil else { return .system(style, design: .monospaced) }
        return .custom(TerminalFont.bundledPostScriptRegular, size: NSFont.preferredFont(forTextStyle: style.nsTextStyle).pointSize, relativeTo: style)
    }

    /// AppKit twin of `mono` for NSTextField / NSTextView.
    static func monoNSFont(size: CGFloat) -> NSFont {
        (TerminalFont.registeredFamily != nil ? NSFont(name: TerminalFont.bundledPostScriptRegular, size: size) : nil) ?? .monospacedSystemFont(ofSize: size, weight: .regular)
    }

    // MARK: - State encoding (shape + colour)

    enum Indicator: Int {
        case ask, on, quiet, done, dead
    }

    static func indicator(for s: Session) -> Indicator {
        if s.confidence != .confirmed { return .quiet }
        return switch s.state {
        case .working, .starting: .on
        case .needsYou, .limited: .ask
        case .done: .done
        case .dead: .dead
        case .idle: s.attention?.reason == .held ? .ask : .quiet
        case .unknown: .quiet
        }
    }

    static func indicatorColor(_ kind: Indicator) -> NSColor {
        switch kind {
        case .ask: amber
        case .on: online
        case .quiet: faint
        case .done: muted
        case .dead: danger
        }
    }

    /// Sidebar dot colour: online working, amber needs you / limited / held,
    /// muted done, danger dead, faint idle.
    static func dot(for s: Session) -> Color {
        Color(indicatorColor(indicator(for: s)))
    }

    static func stateLabel(_ s: Session) -> String {
        // A state nothing has confirmed lately is what the row last was.
        s.confidence == .confirmed ? currentStateLabel(s) : currentStateLabel(s) + "?"
    }

    /// How long an ask has waited, for a view that redraws on a timer: nothing
    /// else redraws a row while it waits. Empty for an unreadable stamp.
    static func waited(_ since: String, now: Date) -> String {
        guard let d = ISO8601DateFormatter.flexible.date(from: since) else { return "" }
        let secs = Int(now.timeIntervalSince(d))
        if secs < 60 { return "waiting <1m" }
        if secs < 3600 { return "waiting \(secs / 60)m" }
        if secs < 86400 { return "waiting \(secs / 3600)h" }
        return "waiting \(secs / 86400)d"
    }

    private static func currentStateLabel(_ s: Session) -> String {
        switch s.state {
        case .starting: "starting"
        case .working: "working"
        case .idle: s.attention?.reason == .held ? "held" : "idle"
        case .needsYou:
            switch s.attention?.reason {
            case .question: "question"
            case .restorable: "resume?"
            default: "approve"
            }
        case .limited: "limit" + (s.attention?.resumeDate.map { " · \(AttentionNotifier.timeFormatter.string(from: $0))" } ?? "")
        case .done: "done"
        case .dead: "dead"
        case .unknown: "?"
        }
    }

    /// A wall-clock time for an RFC3339 stamp ("3:42 PM"), or the raw string.
    static func clock(_ iso: String) -> String {
        guard let d = ISO8601DateFormatter.flexible.date(from: iso) else { return iso }
        return AttentionNotifier.timeFormatter.string(from: d)
    }

    static func relative(_ iso: String) -> String {
        guard let d = ISO8601DateFormatter.flexible.date(from: iso) else { return "" }
        let secs = Int(-d.timeIntervalSinceNow)
        if secs < 60 { return "\(secs)s ago" }
        if secs < 3600 { return "\(secs / 60)m ago" }
        return "\(secs / 3600)h ago"
    }
}

/// Vector indicator encoding state by shape as well as colour:
/// diamond = needs you, filled dot = working, hollow ring = quiet/idle,
/// checkmark = done, cross = dead.
struct StateIndicator: View {
    let kind: Theme.Indicator
    var size: CGFloat = 12

    var body: some View {
        let tint = Color(Theme.indicatorColor(kind))
        Group {
            switch kind {
            case .ask:
                RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                    .fill(tint)
                    .frame(width: 6.5, height: 6.5)
                    .rotationEffect(.degrees(45))
            case .on:
                Circle()
                    .fill(tint)
                    .frame(width: 7.5, height: 7.5)
            case .quiet:
                Circle()
                    .strokeBorder(tint, lineWidth: 1.5)
                    .frame(width: 7.5, height: 7.5)
            case .done:
                Image(systemName: "checkmark")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(tint)
            case .dead:
                Image(systemName: "xmark")
                    .font(.system(size: 8.5, weight: .bold))
                    .foregroundStyle(tint)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct StateDot: View {
    let session: Session
    var body: some View {
        StateIndicator(kind: Theme.indicator(for: session))
    }
}

struct UnreadBadge: View {
    var body: some View {
        Circle().fill(Color(Theme.amber)).frame(width: 6.5, height: 6.5)
    }
}

/// 1px hairline in `Theme.border`, replacing cold system dividers.
struct PresenceDivider: View {
    var body: some View {
        Rectangle().fill(Color(Theme.border)).frame(height: 1)
    }
}

/// Coral primary action button. Softly recessed when disabled instead of muddy coral.
struct PresencePrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isHovered = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        configuration.label
            .font(font)
            .foregroundStyle(isEnabled ? Color.white : Color(Theme.faint))
            .padding(.horizontal, horizontalPadding)
            .padding(.vertical, verticalPadding)
            .background(fill(pressed: configuration.isPressed), in: shape)
            .overlay(shape.strokeBorder(isEnabled ? Color.clear : Color(Theme.border), lineWidth: 1))
            .contentShape(shape)
            .onHover { isHovered = $0 }
            .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
    }

    private func fill(pressed: Bool) -> Color {
        guard isEnabled else { return Color(Theme.surfaceElevated) }
        if pressed { return Color(Theme.coral).opacity(0.86) }
        return Color(isHovered ? Theme.coralHover : Theme.coral)
    }

    private var font: Font {
        switch controlSize {
        case .large: .system(size: 13, weight: .semibold)
        case .small, .mini: .system(size: 11.5, weight: .semibold)
        default: .system(size: 12.5, weight: .semibold)
        }
    }

    private var horizontalPadding: CGFloat {
        switch controlSize {
        case .large: Theme.Space.lg
        case .small, .mini: Theme.Space.md
        default: Theme.Space.md + 2
        }
    }

    private var verticalPadding: CGFloat {
        switch controlSize {
        case .large: Theme.Space.sm
        case .small, .mini: Theme.Space.xxs + 1
        default: Theme.Space.xs + 1
        }
    }
}

/// Quiet warm secondary button for non-primary actions ("Open", "Cancel", "Choose…").
struct PresenceSecondaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isHovered = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        configuration.label
            .font(controlSize == .small || controlSize == .mini ? Theme.TextStyle.caption.weight(.medium) : Theme.TextStyle.label)
            .foregroundStyle(isEnabled ? Color(Theme.ink) : Color(Theme.faint))
            .padding(.horizontal, controlSize == .small || controlSize == .mini ? Theme.Space.sm + 2 : Theme.Space.md)
            .padding(.vertical, controlSize == .small || controlSize == .mini ? Theme.Space.xxs + 1 : Theme.Space.xs + 1)
            .background(Color(configuration.isPressed || (isHovered && isEnabled) ? Theme.surfaceElevated : Theme.surface), in: shape)
            .overlay(shape.strokeBorder(Color(isHovered && isEnabled ? Theme.borderStrong : Theme.border), lineWidth: 1))
            .contentShape(shape)
            .onHover { isHovered = $0 }
            .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
    }
}

/// Destructive action button ("Kill and resume here", "Force close", "Close Out").
/// Never coral: stays quiet until hovered so destructive actions never read as recommended.
struct PresenceDestructiveButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isHovered = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        configuration.label
            .font(controlSize == .small || controlSize == .mini ? Theme.TextStyle.caption.weight(.medium) : Theme.TextStyle.label)
            .foregroundStyle(isEnabled ? Color(Theme.danger) : Color(Theme.faint))
            .padding(.horizontal, controlSize == .small || controlSize == .mini ? Theme.Space.sm + 2 : Theme.Space.md)
            .padding(.vertical, controlSize == .small || controlSize == .mini ? Theme.Space.xxs + 1 : Theme.Space.xs + 1)
            .background {
                ZStack {
                    shape.fill(Color(Theme.surface))
                    if isEnabled && (isHovered || configuration.isPressed) {
                        shape.fill(Color(Theme.dangerWash))
                    }
                }
            }
            .overlay(shape.strokeBorder(isEnabled ? Color(Theme.danger).opacity(isHovered ? 0.55 : 0.32) : Color(Theme.border), lineWidth: 1))
            .contentShape(shape)
            .onHover { isHovered = $0 }
            .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
    }
}

/// Neutral warm checkbox toggle style — no system blue selection.
struct PresenceCheckboxToggleStyle: ToggleStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: 4, style: .continuous)
        HStack(alignment: .top, spacing: Theme.Space.sm) {
            ZStack {
                shape
                    .fill(configuration.isOn ? Color(Theme.ink) : Color(Theme.fieldGround))
                    .frame(width: 15, height: 15)
                shape
                    .strokeBorder(configuration.isOn ? Color(Theme.ink) : Color(Theme.borderStrong), lineWidth: 1)
                    .frame(width: 15, height: 15)
                if configuration.isOn {
                    Image(systemName: "checkmark")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundStyle(Color(Theme.ground))
                }
            }
            .padding(.top, 1)
            .opacity(isEnabled ? 1 : 0.45)
            configuration.label
        }
        .contentShape(Rectangle())
        .onTapGesture {
            guard isEnabled else { return }
            configuration.isOn.toggle()
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(configuration.isOn ? "1" : "0")
        .accessibilityAction {
            guard isEnabled else { return }
            configuration.isOn.toggle()
        }
    }
}

/// Neutral warm switch toggle style — no system blue track.
struct PresenceSwitchToggleStyle: ToggleStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: Theme.Space.sm) {
            configuration.label
            ZStack(alignment: configuration.isOn ? .trailing : .leading) {
                Capsule()
                    .fill(configuration.isOn ? Color(Theme.ink) : Color(Theme.surfaceElevated))
                    .overlay(Capsule().strokeBorder(configuration.isOn ? Color(Theme.ink) : Color(Theme.borderStrong), lineWidth: 1))
                Circle()
                    .fill(configuration.isOn ? Color(Theme.ground) : Color(Theme.muted))
                    .frame(width: 14, height: 14)
                    .padding(2)
            }
            .frame(width: 32, height: 18)
            .opacity(isEnabled ? 1 : 0.45)
            .animation(Theme.transition(reduceMotion: reduceMotion), value: configuration.isOn)
        }
        .contentShape(Rectangle())
        .onTapGesture {
            guard isEnabled else { return }
            configuration.isOn.toggle()
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(configuration.isOn ? "1" : "0")
        .accessibilityAction {
            guard isEnabled else { return }
            configuration.isOn.toggle()
        }
    }
}

/// Neutral warm segmented control for AppKit bars — replaces system-blue `NSSegmentedControl`.
@MainActor
final class PresenceSegmentedControl: NSView {
    var selectedSegment: Int = 0 { didSet { applyAppearance() } }
    var onSelect: ((Int) -> Void)?

    private struct Segment {
        let pill: NSView
        let button: NSButton
    }

    private let stack = NSStackView()
    private var segments: [Segment] = []

    init(labels: [String]) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = Theme.Radius.md
        layer?.borderWidth = 1

        stack.orientation = .horizontal
        stack.spacing = 2
        stack.alignment = .centerY
        stack.edgeInsets = NSEdgeInsets(top: 2, left: 2, bottom: 2, right: 2)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])

        for (i, title) in labels.enumerated() {
            let button = NSButton(title: title, target: self, action: #selector(picked(_:)))
            button.tag = i
            button.isBordered = false
            button.setAccessibilityRole(.radioButton)
            button.translatesAutoresizingMaskIntoConstraints = false

            let pill = NSView()
            pill.wantsLayer = true
            pill.layer?.cornerRadius = Theme.Radius.sm
            pill.layer?.borderWidth = 1
            pill.translatesAutoresizingMaskIntoConstraints = false
            pill.addSubview(button)
            NSLayoutConstraint.activate([
                button.leadingAnchor.constraint(equalTo: pill.leadingAnchor, constant: Theme.Space.sm + 2),
                button.trailingAnchor.constraint(equalTo: pill.trailingAnchor, constant: -(Theme.Space.sm + 2)),
                button.centerYAnchor.constraint(equalTo: pill.centerYAnchor),
                pill.heightAnchor.constraint(equalToConstant: 22),
            ])
            segments.append(Segment(pill: pill, button: button))
            stack.addArrangedSubview(pill)
        }
        setAccessibilityElement(true)
        setAccessibilityRole(.radioGroup)
        applyAppearance()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyAppearance()
    }

    func setEnabled(_ enabled: Bool, forSegment index: Int) {
        guard segments.indices.contains(index) else { return }
        segments[index].button.isEnabled = enabled
        applyAppearance()
    }

    func setToolTip(_ tip: String?, forSegment index: Int) {
        guard segments.indices.contains(index) else { return }
        segments[index].button.toolTip = tip
        segments[index].pill.toolTip = tip
    }

    func setLabel(_ label: String, forSegment index: Int) {
        guard segments.indices.contains(index) else { return }
        segments[index].button.title = label
    }

    @objc private func picked(_ sender: NSButton) {
        let i = sender.tag
        guard segments.indices.contains(i), segments[i].button.isEnabled else { return }
        selectedSegment = i
        onSelect?(i)
    }

    private func applyAppearance() {
        layer?.backgroundColor = Theme.cgColor(Theme.fieldGround, for: self)
        layer?.borderColor = Theme.cgColor(Theme.border, for: self)
        for (i, seg) in segments.enumerated() {
            let active = i == selectedSegment
            let enabled = seg.button.isEnabled
            seg.pill.layer?.backgroundColor = active ? Theme.cgColor(Theme.surface, for: self) : NSColor.clear.cgColor
            seg.pill.layer?.borderColor = active ? Theme.cgColor(Theme.borderStrong, for: self) : NSColor.clear.cgColor
            seg.button.font = active ? Theme.NSFontStyle.uiSmallSemibold : Theme.NSFontStyle.uiSmall
            seg.button.contentTintColor = !enabled ? Theme.faint : (active ? Theme.ink : Theme.muted)
        }
    }
}

/// AppKit container painted with a dynamic `Theme` ground that tracks appearance switches.
@MainActor
final class ThemedView: NSView {
    var fillColor: NSColor { didSet { applyAppearance() } }

    init(fill: NSColor) {
        fillColor = fill
        super.init(frame: .zero)
        wantsLayer = true
        applyAppearance()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyAppearance()
    }

    private func applyAppearance() {
        layer?.backgroundColor = Theme.cgColor(fillColor, for: self)
    }
}

extension Font.TextStyle {
    /// The AppKit text style with the same default point size.
    var nsTextStyle: NSFont.TextStyle {
        switch self {
        case .largeTitle: .largeTitle
        case .title: .title1
        case .title2: .title2
        case .title3: .title3
        case .headline: .headline
        case .subheadline: .subheadline
        case .callout: .callout
        case .footnote: .footnote
        case .caption: .caption1
        case .caption2: .caption2
        default: .body
        }
    }
}
