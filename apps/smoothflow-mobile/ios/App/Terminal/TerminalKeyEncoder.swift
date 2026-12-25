import Foundation

/// Phone keystrokes → the bytes a terminal sends (xterm encodings), for
/// `flow.input` (th-a33f6a).
///
/// Why not libghostty's `ghostty_surface_key`: it takes a platform keycode plus
/// modifier state, which a soft keyboard (`UIKeyInput.insertText`) and the
/// accessory bar don't have. cmux's iOS client, on the same libghostty, encodes
/// phone keys itself for the same reason. Pastes DO go through libghostty
/// (`ghostty_surface_text`), so bracketed paste follows the terminal's mode.
///
/// Cursor keys use normal mode (`ESC [ A`), never application mode: the
/// session's real terminal is the daemon's `tmux attach` client, and tmux
/// re-encodes keys for the pane's own mode, so the phone never needs to know it.
/// Pure — `TerminalKeyEncoderTests` pins every sequence.
enum TerminalKeyEncoder {
    enum Special: String, CaseIterable, Sendable {
        case escape, tab, enter, backspace
        case up, down, left, right
        case home, end, pageUp, pageDown, insert, delete
        case f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12
    }

    struct Mods: OptionSet, Sendable, Hashable {
        let rawValue: Int
        static let shift = Mods(rawValue: 1)
        static let alt = Mods(rawValue: 2)
        static let ctrl = Mods(rawValue: 4)

        /// The xterm modifier parameter: 1 + shift(1) + alt(2) + ctrl(4).
        var xtermParam: Int { 1 + rawValue }
    }

    private static let esc: UInt8 = 0x1B

    static func encode(_ key: Special, mods: Mods = []) -> Data {
        switch key {
        case .escape:
            return Data(mods.contains(.alt) ? [esc, esc] : [esc])
        case .tab:
            return mods.contains(.shift) ? csi("Z") : prefixAlt([0x09], mods)
        case .enter:
            return prefixAlt([0x0D], mods)
        case .backspace:
            return prefixAlt([mods.contains(.ctrl) ? 0x08 : 0x7F], mods)
        case .up: return cursor("A", mods)
        case .down: return cursor("B", mods)
        case .right: return cursor("C", mods)
        case .left: return cursor("D", mods)
        case .home: return cursor("H", mods)
        case .end: return cursor("F", mods)
        case .insert: return tilde(2, mods)
        case .delete: return tilde(3, mods)
        case .pageUp: return tilde(5, mods)
        case .pageDown: return tilde(6, mods)
        case .f1: return ss3("P", mods)
        case .f2: return ss3("Q", mods)
        case .f3: return ss3("R", mods)
        case .f4: return ss3("S", mods)
        case .f5: return tilde(15, mods)
        case .f6: return tilde(17, mods)
        case .f7: return tilde(18, mods)
        case .f8: return tilde(19, mods)
        case .f9: return tilde(20, mods)
        case .f10: return tilde(21, mods)
        case .f11: return tilde(23, mods)
        case .f12: return tilde(24, mods)
        }
    }

    /// Typed text. UIKit's return key inserts "\n"; a terminal wants CR. Ctrl
    /// maps a single character to its C0 control; Alt prefixes ESC (meta).
    static func encode(text: String, mods: Mods = []) -> Data {
        guard !text.isEmpty else { return Data() }
        var body: [UInt8]
        if mods.contains(.ctrl), text.count == 1, let ch = text.first, let control = controlByte(for: ch) {
            body = [control]
        } else {
            body = Array(text.replacingOccurrences(of: "\r\n", with: "\r").replacingOccurrences(of: "\n", with: "\r").utf8)
        }
        if mods.contains(.alt) { body.insert(esc, at: 0) }
        return Data(body)
    }

    /// The C0 byte Ctrl+`ch` sends, xterm's table: letters → 1…26, and the
    /// punctuation/digit aliases terminals agree on. nil when Ctrl has no
    /// meaning for `ch` (the caller sends the character as-is).
    static func controlByte(for ch: Character) -> UInt8? {
        guard let scalar = ch.unicodeScalars.first, ch.unicodeScalars.count == 1, scalar.isASCII else { return nil }
        let v = UInt8(scalar.value)
        switch v {
        case 0x61 ... 0x7A: return v - 0x60 // a–z
        case 0x41 ... 0x5A: return v - 0x40 // A–Z
        case 0x40, 0x20, 0x32: return 0x00 // @ space 2
        case 0x5B, 0x33: return 0x1B // [ 3
        case 0x5C, 0x34: return 0x1C // \ 4
        case 0x5D, 0x35: return 0x1D // ] 5
        case 0x5E, 0x36: return 0x1E // ^ 6
        case 0x5F, 0x2D, 0x37: return 0x1F // _ - 7
        case 0x3F, 0x38: return 0x7F // ? 8
        default: return nil
        }
    }

    // MARK: sequences

    private static func prefixAlt(_ bytes: [UInt8], _ mods: Mods) -> Data {
        Data(mods.contains(.alt) ? [esc] + bytes : bytes)
    }

    private static func csi(_ final: String) -> Data { Data([esc, 0x5B] + Array(final.utf8)) }

    /// `ESC [ X`, or `ESC [ 1 ; m X` with modifiers.
    private static func cursor(_ final: String, _ mods: Mods) -> Data {
        mods.isEmpty ? csi(final) : csi("1;\(mods.xtermParam)\(final)")
    }

    /// `ESC [ n ~`, or `ESC [ n ; m ~` with modifiers.
    private static func tilde(_ n: Int, _ mods: Mods) -> Data {
        mods.isEmpty ? csi("\(n)~") : csi("\(n);\(mods.xtermParam)~")
    }

    /// F1–F4: `ESC O X`, or `ESC [ 1 ; m X` with modifiers.
    private static func ss3(_ final: String, _ mods: Mods) -> Data {
        mods.isEmpty ? Data([esc, 0x4F] + Array(final.utf8)) : csi("1;\(mods.xtermParam)\(final)")
    }
}

/// The phone's accessory bar: the keys a soft keyboard lacks (Client Spec §9:
/// "phones have no shortcut layer, so every action must have a visible
/// equivalent"). `ctrl` is a latch, applied to the next typed character.
enum TerminalAccessoryKey: String, CaseIterable, Identifiable, Sendable {
    case escape, tab, ctrl, up, down, left, right, ctrlC

    var id: String { rawValue }

    var label: String {
        switch self {
        case .escape: "esc"
        case .tab: "⇥"
        case .ctrl: "ctrl"
        case .up: "↑"
        case .down: "↓"
        case .left: "←"
        case .right: "→"
        case .ctrlC: "^C"
        }
    }

    var accessibilityLabel: String {
        switch self {
        case .escape: "Escape"
        case .tab: "Tab"
        case .ctrl: "Control"
        case .up: "Up arrow"
        case .down: "Down arrow"
        case .left: "Left arrow"
        case .right: "Right arrow"
        case .ctrlC: "Control C"
        }
    }

    /// The bytes this key sends; nil for the `ctrl` latch, which sends nothing itself.
    var bytes: Data? {
        switch self {
        case .escape: TerminalKeyEncoder.encode(.escape)
        case .tab: TerminalKeyEncoder.encode(.tab)
        case .ctrl: nil
        case .up: TerminalKeyEncoder.encode(.up)
        case .down: TerminalKeyEncoder.encode(.down)
        case .left: TerminalKeyEncoder.encode(.left)
        case .right: TerminalKeyEncoder.encode(.right)
        case .ctrlC: TerminalKeyEncoder.encode(text: "c", mods: .ctrl)
        }
    }
}
