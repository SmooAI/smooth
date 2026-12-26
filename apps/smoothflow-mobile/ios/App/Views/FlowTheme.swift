import SwiftUI
import UIKit

/// Presence design tokens: warm ink in dark mode, warm alabaster in light mode,
/// matching the redesigned Mac app (`Theme.swift`).
///
/// Colour rules:
/// - Coral: ONLY for the primary affirmative action ("Allow", "Answer", "Send", "Start", "New").
/// - Amber: ONLY for "needs you" (approvals, questions, usage limits, held sessions).
/// - Online jade: live / working / connected / verified.
/// - Teal → blue: reserved exclusively for Big Smooth, never chrome.
enum FlowTheme {
    // MARK: - Dynamic colour helpers

    private static func dynamic(dark: (CGFloat, CGFloat, CGFloat, CGFloat), light: (CGFloat, CGFloat, CGFloat, CGFloat)) -> Color {
        Color(uiColor: UIColor { traits in
            let c = traits.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: c.0, green: c.1, blue: c.2, alpha: c.3)
        })
    }

    private static func rgb(_ hex: UInt32, alpha: CGFloat = 1) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
        (CGFloat((hex >> 16) & 0xFF) / 255, CGFloat((hex >> 8) & 0xFF) / 255, CGFloat(hex & 0xFF) / 255, alpha)
    }

    // MARK: - Surfaces & grounds

    /// Primary warm canvas (dark warm ink / light warm alabaster).
    static let ground = dynamic(dark: rgb(0x171513), light: rgb(0xF5F2EC))
    /// Secondary warm rail / grouped sheet ground.
    static let panelGround = dynamic(dark: rgb(0x1B1816), light: rgb(0xF8F6F1))
    /// Raised card and agent message surface.
    static let surface = dynamic(dark: rgb(0x231F1C), light: rgb(0xFFFFFF))
    /// Pill chips, secondary buttons, and elevated controls.
    static let surfaceElevated = dynamic(dark: rgb(0x2C2723), light: rgb(0xEFEBE3))
    /// Recessed text input wells and code blocks.
    static let fieldGround = dynamic(dark: rgb(0x1A1715), light: rgb(0xFFFFFF))
    /// Quiet warm highlight for selected pills and rows.
    static let selection = dynamic(dark: rgb(0xF5EFE6, alpha: 0.09), light: rgb(0x1F1B18, alpha: 0.075))

    // MARK: - Hairlines & borders

    static let border = dynamic(dark: rgb(0xF5EFE6, alpha: 0.09), light: rgb(0x1F1B18, alpha: 0.10))
    static let borderStrong = dynamic(dark: rgb(0xF5EFE6, alpha: 0.17), light: rgb(0x1F1B18, alpha: 0.18))
    static let borderFocused = dynamic(dark: rgb(0xF5EFE6, alpha: 0.34), light: rgb(0x1F1B18, alpha: 0.34))

    // MARK: - Ink hierarchy

    static let ink = dynamic(dark: rgb(0xEFEAE2), light: rgb(0x1F1B18))
    static let muted = dynamic(dark: rgb(0xA89F94), light: rgb(0x635B52))
    static let faint = dynamic(dark: rgb(0x857C72), light: rgb(0x91877D))

    // MARK: - Semantic & attention colours

    /// The one affirmative action ("Allow", "Answer", "Send", "Start"). Dark enough for white text.
    static let coral = dynamic(dark: rgb(0xCC5031), light: rgb(0xBE4424))
    static let coralPressed = dynamic(dark: rgb(0xDB5F40), light: rgb(0xAA3A1C))
    static let coralWash = dynamic(dark: rgb(0xCC5031, alpha: 0.14), light: rgb(0xBE4424, alpha: 0.10))
    static let coralBorder = dynamic(dark: rgb(0xCC5031, alpha: 0.38), light: rgb(0xBE4424, alpha: 0.30))

    /// Reserved strictly for "needs you" (approvals, questions, usage limits, held).
    static let amber = dynamic(dark: rgb(0xE8A62E), light: rgb(0xB57007))
    static let amberWash = dynamic(dark: rgb(0xE8A62E, alpha: 0.12), light: rgb(0xFEF3D6))
    static let amberBorder = dynamic(dark: rgb(0xE8A62E, alpha: 0.38), light: rgb(0xC9840F, alpha: 0.40))

    /// Awake / working / connected / verified.
    static let online = dynamic(dark: rgb(0x3EB884), light: rgb(0x1A8759))
    /// Error, dead session, destructive, diff removals.
    static let danger = dynamic(dark: rgb(0xE05A5A), light: rgb(0xC43434))
    static let dangerWash = dynamic(dark: rgb(0xE05A5A, alpha: 0.15), light: rgb(0xC43434, alpha: 0.10))
    static let dangerBorder = dynamic(dark: rgb(0xE05A5A, alpha: 0.38), light: rgb(0xC43434, alpha: 0.30))
    /// Diff additions.
    static let added = dynamic(dark: rgb(0x52C17A), light: rgb(0x1C8A4B))

    /// Big Smooth's signature teal → blue gradient. Reserved for Big Smooth alone.
    static let teal = dynamic(dark: rgb(0x00A6A6), light: rgb(0x0E8C93))
    static let blue = dynamic(dark: rgb(0x2E62E6), light: rgb(0x1E4EC7))

    // MARK: - Terminal palettes (matched to Mac Theme.swift)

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

    /// Warm dark terminal palette on dark `ground` (#171513).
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

    /// Warm light terminal palette on warm alabaster `ground` (#F5F2EC).
    static let terminalLight = TerminalPalette(
        background: "#F5F2EC",
        foreground: "#1F1B18",
        cursor: "#BE4424",
        cursorText: "#FAF8F4",
        selectionBackground: "#E4DDD0",
        selectionForeground: "#1F1B18",
        palette: [
            "#2D2824", "#B83232", "#1D7A4C", "#9A6008", "#2353B5", "#8E3B8A", "#0D7A7E", "#665E55",
            "#7A7167", "#CE4432", "#1A8A58", "#AD6E0A", "#2D62CC", "#A3489D", "#108A8F", "#1F1B18",
        ]
    )

    // MARK: - Spacing, radii & touch metrics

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
        static let sm: CGFloat = 8
        static let md: CGFloat = 12
        static let lg: CGFloat = 16
        static let xl: CGFloat = 22
    }

    /// Minimum touch target dimension per HIG (44×44 pt).
    static let touchTarget: CGFloat = 44

    // MARK: - Dynamic Type text styles

    enum TextStyle {
        static let pageTitle = Font.title2.weight(.bold)
        static let heroTitle = Font.title3.weight(.bold)
        static let sectionTitle = Font.subheadline.weight(.semibold)
        static let cardTitle = Font.subheadline.weight(.semibold)
        static let body = Font.body
        static let callout = Font.subheadline
        static let label = Font.footnote.weight(.medium)
        static let caption = Font.caption
        static let micro = Font.caption2
        static let sectionHeader = Font.caption.weight(.semibold)
    }

    static let mono = Font.system(.caption, design: .monospaced)
    static let monoBody = Font.system(.footnote, design: .monospaced)

    /// Short transition that respects Reduce Motion.
    static func transition(reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : .easeOut(duration: 0.16)
    }

    // MARK: - State encoding (shape + colour)

    enum Indicator: Int, Equatable, Sendable {
        case ask, on, quiet, done, dead
    }

    static func indicator(for state: FlowState, attention: FlowAttention? = nil) -> Indicator {
        switch state {
        case .needsYou, .limited: .ask
        case .working, .starting: .on
        case .idle: attention?.reason == "held" ? .ask : .quiet
        case .done: .done
        case .dead: .dead
        }
    }

    static func indicator(for agent: Agent) -> Indicator {
        if !agent.isLive { return .done }
        if agent.needsYou { return .ask }
        if agent.isWorking { return .on }
        return .quiet
    }

    static func indicator(for project: Project) -> Indicator {
        if project.needsYou { return .ask }
        if project.isWorking { return .on }
        if project.card.isDone { return .done }
        return .quiet
    }

    static func indicatorColor(_ kind: Indicator) -> Color {
        switch kind {
        case .ask: amber
        case .on: online
        case .quiet: faint
        case .done: muted
        case .dead: danger
        }
    }

    static func dot(for state: FlowState, attention: FlowAttention? = nil) -> Color {
        indicatorColor(indicator(for: state, attention: attention))
    }

    /// `+n` / `−n` in diffs (light + dark).
    static let addInk = added
    static let delInk = danger

    static func badge(_ status: String) -> Color {
        switch status {
        case "added": added
        case "deleted": danger
        case "renamed", "copied": ink
        case "mode_changed": muted
        default: muted
        }
    }
}

// MARK: - Haptics (strictly for answering)

enum FlowHaptics {
    /// Tactile confirmation when the user answers an approval or agent question.
    @MainActor
    static func answer() {
        let generator = UIImpactFeedbackGenerator(style: .medium)
        generator.impactOccurred()
    }
}

// MARK: - State Indicator (shape + colour)

/// Encodes state by shape as well as colour:
/// diamond = needs you, filled dot = working, hollow ring = quiet/idle,
/// checkmark = done, cross = dead.
struct StateIndicator: View {
    let kind: FlowTheme.Indicator
    var size: CGFloat = 14

    var body: some View {
        let tint = FlowTheme.indicatorColor(kind)
        Group {
            switch kind {
            case .ask:
                RoundedRectangle(cornerRadius: 1.8, style: .continuous)
                    .fill(tint)
                    .frame(width: 7.5, height: 7.5)
                    .rotationEffect(.degrees(45))
            case .on:
                Circle()
                    .fill(tint)
                    .frame(width: 8, height: 8)
            case .quiet:
                Circle()
                    .strokeBorder(tint, lineWidth: 1.6)
                    .frame(width: 8, height: 8)
            case .done:
                Image(systemName: "checkmark")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(tint)
            case .dead:
                Image(systemName: "xmark")
                    .font(.system(size: 9.5, weight: .bold))
                    .foregroundStyle(tint)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct StateDot: View {
    let state: FlowState
    var attention: FlowAttention?
    var body: some View {
        StateIndicator(kind: FlowTheme.indicator(for: state, attention: attention))
    }
}

// MARK: - Hairline & Surface Card

struct FlowHairline: View {
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        Rectangle()
            .fill(FlowTheme.border)
            .frame(height: 1 / max(displayScale, 1))
            .accessibilityHidden(true)
    }
}

/// Warm raised surface with a subtle hairline border (amber wash ONLY for "needs you").
struct FlowSurfaceCard<Content: View>: View {
    enum Tone {
        case standard
        case attention
        case recessed
    }

    var tone: Tone = .standard
    var padding: CGFloat = FlowTheme.Space.md + 2
    @ViewBuilder var content: Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(fill, in: shape)
            .overlay(shape.strokeBorder(stroke, lineWidth: 1))
    }

    private var fill: Color {
        switch tone {
        case .standard: FlowTheme.surface
        case .attention: FlowTheme.amberWash
        case .recessed: FlowTheme.fieldGround
        }
    }

    private var stroke: Color {
        switch tone {
        case .standard, .recessed: FlowTheme.border
        case .attention: FlowTheme.amberBorder
        }
    }
}

// MARK: - Button Styles (44 pt touch targets, coral for main action only)

struct FlowPrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var fullWidth = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        configuration.label
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(isEnabled ? Color.white : FlowTheme.faint)
            .padding(.horizontal, FlowTheme.Space.lg)
            .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: FlowTheme.touchTarget)
            .background(fill(pressed: configuration.isPressed), in: shape)
            .overlay(shape.strokeBorder(isEnabled ? Color.clear : FlowTheme.border, lineWidth: 1))
            .contentShape(shape)
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.98 : 1)
            .animation(FlowTheme.transition(reduceMotion: reduceMotion), value: configuration.isPressed)
    }

    private func fill(pressed: Bool) -> Color {
        guard isEnabled else { return FlowTheme.fieldGround }
        return pressed ? FlowTheme.coralPressed : FlowTheme.coral
    }
}

struct FlowSecondaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var fullWidth = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        configuration.label
            .font(.subheadline.weight(.medium))
            .foregroundStyle(isEnabled ? FlowTheme.ink : FlowTheme.faint)
            .padding(.horizontal, FlowTheme.Space.md + 2)
            .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: FlowTheme.touchTarget)
            .background(configuration.isPressed ? FlowTheme.selection : FlowTheme.surfaceElevated, in: shape)
            .overlay(shape.strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
            .contentShape(shape)
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.98 : 1)
            .animation(FlowTheme.transition(reduceMotion: reduceMotion), value: configuration.isPressed)
    }
}

struct FlowDestructiveButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var fullWidth = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        configuration.label
            .font(.subheadline.weight(.medium))
            .foregroundStyle(isEnabled ? FlowTheme.danger : FlowTheme.faint)
            .padding(.horizontal, FlowTheme.Space.md + 2)
            .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: FlowTheme.touchTarget)
            .background(configuration.isPressed ? FlowTheme.dangerWash : FlowTheme.surface, in: shape)
            .overlay(shape.strokeBorder(isEnabled ? FlowTheme.dangerBorder : FlowTheme.border, lineWidth: 1))
            .contentShape(shape)
            .animation(FlowTheme.transition(reduceMotion: reduceMotion), value: configuration.isPressed)
    }
}

// MARK: - Error Banner

/// The engine's last `flow.error`, shown in danger tone (never amber) until dismissed.
struct FlowErrorBanner: View {
    let store: FlowStore

    var body: some View {
        if let error = store.lastError {
            FlowInlineError(message: error, identifier: "flow.error", dismissIdentifier: "flow.error.dismiss") {
                store.dismissError()
            }
            .padding(.horizontal, FlowTheme.Space.lg)
            .padding(.bottom, FlowTheme.Space.sm)
        }
    }
}

struct FlowInlineError: View {
    let message: String
    var identifier: String?
    var dismissIdentifier: String?
    var onDismiss: (() -> Void)?

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        HStack(alignment: .center, spacing: FlowTheme.Space.sm) {
            Image(systemName: "exclamationmark.circle.fill")
                .foregroundStyle(FlowTheme.danger)
                .accessibilityHidden(true)
            Text(message)
                .font(.footnote)
                .foregroundStyle(FlowTheme.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier(identifier ?? "")
            if let onDismiss {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(FlowTheme.muted)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss")
                .accessibilityIdentifier(dismissIdentifier ?? "")
            }
        }
        .padding(.leading, FlowTheme.Space.md)
        .padding(.trailing, onDismiss == nil ? FlowTheme.Space.md : FlowTheme.Space.xxs)
        .padding(.vertical, onDismiss == nil ? FlowTheme.Space.sm + 2 : FlowTheme.Space.xxs)
        .background(FlowTheme.dangerWash, in: shape)
        .overlay(shape.strokeBorder(FlowTheme.dangerBorder, lineWidth: 1))
    }
}

// MARK: - Session Name Formatting

extension FlowSession {
    func displayName(home: String) -> String { FlowClientRules.tabTitle(self, home: home) }
    func referenceTag(home: String) -> String? { FlowClientRules.reference(self, home: home) }
}

// MARK: - Utilities

extension Color {
    init(hex: UInt32) {
        self.init(red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}

extension Date {
    /// "4:00pm" for a usage-limit resume time.
    var clockLabel: String {
        formatted(date: .omitted, time: .shortened).lowercased().replacingOccurrences(of: " ", with: "")
    }
}
