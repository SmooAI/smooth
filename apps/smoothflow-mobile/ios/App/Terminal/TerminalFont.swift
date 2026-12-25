import CoreText
import Foundation

/// The terminal font (th-a33f6a) — the iOS port of the Mac app's
/// `TerminalFont` (pearl th-bcd819), which is the rule both follow:
///
/// SmoothFlow ships **JetBrainsMono Nerd Font** (OFL, `App/Fonts`), registers
/// it for this process at launch (nothing is installed), and writes the
/// ghostty font keys itself. libghostty also compiles in JetBrains Mono plus a
/// Symbols Nerd Font fallback, so starship/Claude Code glyphs render even if
/// registration failed — but the font is named, not left to chance.
///
/// A phone has no Ghostty config file, so the precedence is shorter than the
/// Mac's: the in-app size (pinch zoom) wins, else the bundled default.
enum TerminalFont {
    /// The family name inside the bundled TTFs (CoreText `kCTFontFamilyNameAttribute`).
    static let bundledFamily = "JetBrainsMono Nerd Font"
    static let bundledFiles = ["JetBrainsMonoNerdFont-Regular", "JetBrainsMonoNerdFont-Bold", "JetBrainsMonoNerdFont-Italic", "JetBrainsMonoNerdFont-BoldItalic"]
    /// Smaller than the Mac's 13 pt: an iPhone in portrait gets ~55 columns at 11.
    static let defaultSize: Double = 11
    static let sizeRange: ClosedRange<Double> = 7 ... 28

    /// Set once `registerBundled` succeeded; nil ⇒ libghostty's built-in face.
    nonisolated(unsafe) private(set) static var registeredFamily: String?

    /// Register the bundled faces for THIS process (`.process` scope). Returns
    /// how many of the four are usable; "already registered" counts.
    @discardableResult
    static func registerBundled(bundle: Bundle = .main) -> Int {
        var usable = 0
        for file in bundledFiles {
            guard let url = bundle.url(forResource: file, withExtension: "ttf") ?? bundle.url(forResource: file, withExtension: "ttf", subdirectory: "Fonts") else { continue }
            var error: Unmanaged<CFError>?
            if CTFontManagerRegisterFontsForURL(url as CFURL, .process, &error) {
                usable += 1
            } else if let e = error?.takeRetainedValue(), CFErrorGetCode(e) == CTFontManagerError.alreadyRegistered.rawValue {
                usable += 1
            }
        }
        if usable > 0 { registeredFamily = bundledFamily }
        return usable
    }

    /// The app's warm dark or light terminal palette as ghostty config lines.
    static func colorOverrides(_ p: FlowTheme.TerminalPalette) -> String {
        let named = [
            ("background", p.background),
            ("foreground", p.foreground),
            ("cursor-color", p.cursor),
            ("cursor-text", p.cursorText),
            ("selection-background", p.selectionBackground),
            ("selection-foreground", p.selectionForeground),
        ]
        return (named.map { "\($0) = \($1)" } + p.palette.enumerated().map { "palette = \($0.offset)=\($0.element)" }).joined(separator: "\n") + "\n"
    }

    /// The ghostty config lines for the font. Pure over its input.
    static func overrides(settings: TerminalSettings) -> String {
        var lines: [String] = []
        // `font-family` is a LIST in Ghostty (repeat = fallback), so clear each
        // key before setting it, or we would only append a fallback.
        for key in ["font-family", "font-family-bold", "font-family-italic", "font-family-bold-italic"] {
            lines.append("\(key) = ")
            lines.append("\(key) = \(bundledFamily)")
        }
        lines.append("font-size = \(format(settings.size ?? defaultSize))")
        return lines.joined(separator: "\n") + "\n"
    }

    static func clamp(_ size: Double) -> Double { min(max(size, sizeRange.lowerBound), sizeRange.upperBound) }

    private static func format(_ size: Double) -> String {
        size == size.rounded() ? String(Int(size)) : String(size)
    }
}

/// The phone's terminal settings. `nil` size = the bundled default. Pinch zoom
/// writes it back so the next session opens at the size you left.
struct TerminalSettings: Equatable, Sendable {
    var size: Double?

    static let sizeKey = "terminal.fontSize"

    static func load(_ d: UserDefaults = .standard) -> TerminalSettings {
        var s = TerminalSettings()
        if d.object(forKey: sizeKey) != nil, TerminalFont.sizeRange.contains(d.double(forKey: sizeKey)) { s.size = d.double(forKey: sizeKey) }
        return s
    }

    func save(_ d: UserDefaults = .standard) {
        if let size { d.set(size, forKey: Self.sizeKey) } else { d.removeObject(forKey: Self.sizeKey) }
    }
}
