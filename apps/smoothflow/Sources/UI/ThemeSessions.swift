import SwiftUI

/// How a session and terminal text look. Apart from `Theme`, which SmoothFlow Guard uses too and which knows neither.
extension Theme {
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

struct StateDot: View {
    let session: Session
    var body: some View {
        StateIndicator(kind: Theme.indicator(for: session))
    }
}
