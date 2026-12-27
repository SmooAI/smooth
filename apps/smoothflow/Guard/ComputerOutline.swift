import Carbon.HIToolbox
import CoreGraphics
import Foundation

/// One element of an app's window, read once.
struct ComputerNode: Equatable {
    var ref: Int?
    var role: String
    var name: String
    var value: String?
    var isEnabled = true
    var isFocused = false
    var isSelected = false
    var depth: Int
}

/// What an agent reads: one line per element, indented, with a ref for what it can act on.
enum ComputerOutline {
    static let maxLines = 400
    static let maxText = 200

    static func text(_ nodes: [ComputerNode], isCutOff: Bool = false) -> String {
        var lines = nodes.prefix(maxLines).map(line)
        if isCutOff || nodes.count > maxLines { lines.append("… there is more. Take a snapshot with `find` to see only what matches.") }
        return lines.joined(separator: "\n")
    }

    static func line(_ n: ComputerNode) -> String {
        var s = String(repeating: "  ", count: n.depth)
        if let ref = n.ref { s += "[a\(ref)] " }
        s += n.role
        if !n.name.isEmpty { s += " \"\(short(n.name))\"" }
        if let v = n.value, !v.isEmpty, v != n.name { s += " value=\"\(short(v))\"" }
        if n.isFocused { s += " focused" }
        if n.isSelected { s += " selected" }
        if !n.isEnabled { s += " disabled" }
        return s
    }

    /// A row that holds one cell that holds one text is a row with that text.
    static func folded(_ nodes: [ComputerNode]) -> [ComputerNode] {
        var out: [ComputerNode] = []
        for n in nodes.reversed() {
            // `out` is backwards: what is inside `n` is at its end.
            let inside = out.reversed().prefix { $0.depth > n.depth }.prefix(2)
            guard inside.count == 1, let only = inside.first, n.name.isEmpty, n.value == nil, ["row", "cell"].contains(n.role),
                  only.role == "static text" && only.ref == nil || n.role == "row" && only.role == "cell" else { out.append(n); continue }
            out.removeLast()
            var n = n
            n.name = only.name.isEmpty ? only.value ?? "" : only.name
            n.isFocused = n.isFocused || only.isFocused
            n.isSelected = n.isSelected || only.isSelected
            out.append(n)
        }
        return out.reversed()
    }

    /// Only the lines that match, each with what it is in.
    static func matching(_ nodes: [ComputerNode], _ find: String) -> [ComputerNode] {
        let wanted = find.lowercased()
        var above: [ComputerNode] = [], out: [ComputerNode] = [], shown = Set<Int>()
        for (i, n) in nodes.enumerated() {
            above.removeAll { $0.depth >= n.depth }
            if "\(n.role) \(n.name) \(n.value ?? "")".lowercased().contains(wanted) {
                for a in above where !out.contains(a) { out.append(a) }
                if shown.insert(i).inserted { out.append(n) }
            }
            above.append(n)
        }
        return out
    }

    static func ref(_ s: String) -> Int? { s.hasPrefix("a") ? Int(s.dropFirst()) : nil }

    /// "AXButton" → "button", "AXPopUpButton" → "pop up button"
    static func role(_ ax: String) -> String {
        var out = ""
        for c in ax.hasPrefix("AX") ? ax.dropFirst(2) : ax[...] {
            if c.isUppercase, !out.isEmpty { out += " " }
            out += c.lowercased()
        }
        return out
    }

    private static func short(_ s: String) -> String {
        let one = s.split(whereSeparator: \.isNewline).joined(separator: " ⏎ ")
        return one.count > maxText ? one.prefix(maxText) + "…" : one
    }
}

/// "cmd+shift+s", "Return", "Down" → a key and its modifiers.
struct ComputerKey: Equatable {
    var code: CGKeyCode
    var flags: CGEventFlags

    init?(_ text: String) {
        var parts = text.lowercased().split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        // "cmd++" is ⌘ and the plus key.
        if parts.suffix(2) == ["", ""] { parts.removeLast(2); parts.append("=") ; parts.insert("shift", at: 0) }
        guard let last = parts.popLast(), let code = Self.codes[last] else { return nil }
        var flags: CGEventFlags = []
        for p in parts {
            guard let f = Self.modifiers[p] else { return nil }
            flags.insert(f)
        }
        self.code = code
        self.flags = flags
    }

    private static let modifiers: [String: CGEventFlags] = [
        "cmd": .maskCommand, "command": .maskCommand, "meta": .maskCommand, "shift": .maskShift,
        "alt": .maskAlternate, "option": .maskAlternate, "opt": .maskAlternate, "ctrl": .maskControl, "control": .maskControl,
    ]
    private static let codes: [String: CGKeyCode] = {
        let named: [String: Int] = [
            "return": kVK_Return, "enter": kVK_Return, "tab": kVK_Tab, "space": kVK_Space, "escape": kVK_Escape, "esc": kVK_Escape,
            "delete": kVK_Delete, "backspace": kVK_Delete, "forwarddelete": kVK_ForwardDelete, "home": kVK_Home, "end": kVK_End,
            "pageup": kVK_PageUp, "pagedown": kVK_PageDown, "up": kVK_UpArrow, "down": kVK_DownArrow, "left": kVK_LeftArrow, "right": kVK_RightArrow,
            "arrowup": kVK_UpArrow, "arrowdown": kVK_DownArrow, "arrowleft": kVK_LeftArrow, "arrowright": kVK_RightArrow,
            "f1": kVK_F1, "f2": kVK_F2, "f3": kVK_F3, "f4": kVK_F4, "f5": kVK_F5, "f6": kVK_F6,
            "f7": kVK_F7, "f8": kVK_F8, "f9": kVK_F9, "f10": kVK_F10, "f11": kVK_F11, "f12": kVK_F12,
            "a": kVK_ANSI_A, "b": kVK_ANSI_B, "c": kVK_ANSI_C, "d": kVK_ANSI_D, "e": kVK_ANSI_E, "f": kVK_ANSI_F, "g": kVK_ANSI_G,
            "h": kVK_ANSI_H, "i": kVK_ANSI_I, "j": kVK_ANSI_J, "k": kVK_ANSI_K, "l": kVK_ANSI_L, "m": kVK_ANSI_M, "n": kVK_ANSI_N,
            "o": kVK_ANSI_O, "p": kVK_ANSI_P, "q": kVK_ANSI_Q, "r": kVK_ANSI_R, "s": kVK_ANSI_S, "t": kVK_ANSI_T, "u": kVK_ANSI_U,
            "v": kVK_ANSI_V, "w": kVK_ANSI_W, "x": kVK_ANSI_X, "y": kVK_ANSI_Y, "z": kVK_ANSI_Z,
            "0": kVK_ANSI_0, "1": kVK_ANSI_1, "2": kVK_ANSI_2, "3": kVK_ANSI_3, "4": kVK_ANSI_4, "5": kVK_ANSI_5, "6": kVK_ANSI_6,
            "7": kVK_ANSI_7, "8": kVK_ANSI_8, "9": kVK_ANSI_9, "-": kVK_ANSI_Minus, "=": kVK_ANSI_Equal, "[": kVK_ANSI_LeftBracket,
            "]": kVK_ANSI_RightBracket, ",": kVK_ANSI_Comma, ".": kVK_ANSI_Period, "/": kVK_ANSI_Slash, ";": kVK_ANSI_Semicolon,
            "'": kVK_ANSI_Quote, "`": kVK_ANSI_Grave, "\\": kVK_ANSI_Backslash,
        ]
        return named.mapValues { CGKeyCode($0) }
    }()
}
