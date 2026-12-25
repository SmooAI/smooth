@testable import SmoothFlow
import XCTest

/// The phone's keystroke → xterm byte table (th-a33f6a). Every sequence the
/// accessory bar and a hardware keyboard can send is pinned here.
final class TerminalKeyEncoderTests: XCTestCase {
    private func bytes(_ d: Data) -> [UInt8] { Array(d) }

    func testBareSpecialKeys() {
        let table: [(TerminalKeyEncoder.Special, [UInt8])] = [
            (.escape, [0x1B]), (.tab, [0x09]), (.enter, [0x0D]), (.backspace, [0x7F]),
            (.up, [0x1B, 0x5B, 0x41]), (.down, [0x1B, 0x5B, 0x42]), (.right, [0x1B, 0x5B, 0x43]), (.left, [0x1B, 0x5B, 0x44]),
            (.home, [0x1B, 0x5B, 0x48]), (.end, [0x1B, 0x5B, 0x46]),
            (.insert, Array("\u{1B}[2~".utf8)), (.delete, Array("\u{1B}[3~".utf8)),
            (.pageUp, Array("\u{1B}[5~".utf8)), (.pageDown, Array("\u{1B}[6~".utf8)),
            (.f1, Array("\u{1B}OP".utf8)), (.f4, Array("\u{1B}OS".utf8)),
            (.f5, Array("\u{1B}[15~".utf8)), (.f10, Array("\u{1B}[21~".utf8)), (.f12, Array("\u{1B}[24~".utf8)),
        ]
        for (key, want) in table {
            XCTAssertEqual(bytes(TerminalKeyEncoder.encode(key)), want, "\(key)")
        }
    }

    func testEverySpecialKeyEncodesSomething() {
        let singleBytes: Set<TerminalKeyEncoder.Special> = [.tab, .enter, .backspace]
        for key in TerminalKeyEncoder.Special.allCases {
            let d = TerminalKeyEncoder.encode(key)
            XCTAssertFalse(d.isEmpty, "\(key)")
            if !singleBytes.contains(key) { XCTAssertEqual(d.first, 0x1B, "\(key) is an escape sequence") }
            // A shifted key is still one well-formed sequence, never the bare one again.
            if !singleBytes.contains(key), key != .escape { XCTAssertNotEqual(TerminalKeyEncoder.encode(key, mods: .shift), d, "\(key)") }
        }
    }

    func testModifiedCursorAndTildeKeysUseTheXtermParameter() {
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.up, mods: .shift)), Array("\u{1B}[1;2A".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.left, mods: .alt)), Array("\u{1B}[1;3D".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.right, mods: .ctrl)), Array("\u{1B}[1;5C".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.end, mods: [.shift, .ctrl])), Array("\u{1B}[1;6F".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.delete, mods: .ctrl)), Array("\u{1B}[3;5~".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.f2, mods: .shift)), Array("\u{1B}[1;2Q".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.f5, mods: .alt)), Array("\u{1B}[15;3~".utf8))
    }

    func testTabEnterBackspaceEscapeWithModifiers() {
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.tab, mods: .shift)), Array("\u{1B}[Z".utf8), "back-tab")
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.enter, mods: .alt)), [0x1B, 0x0D])
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.backspace, mods: .ctrl)), [0x08])
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.backspace, mods: .alt)), [0x1B, 0x7F], "alt-backspace deletes a word")
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(.escape, mods: .alt)), [0x1B, 0x1B])
    }

    func testTypedTextIsUTF8AndReturnIsCR() {
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "ls -la")), Array("ls -la".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "\n")), [0x0D], "UIKit's return key inserts LF; a terminal wants CR")
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "a\r\nb")), Array("a\rb".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "é✓")), Array("é✓".utf8))
        XCTAssertTrue(TerminalKeyEncoder.encode(text: "").isEmpty)
    }

    func testCtrlMapsToC0Controls() {
        let table: [(String, UInt8)] = [
            ("c", 0x03), ("C", 0x03), ("a", 0x01), ("z", 0x1A), ("d", 0x04), ("l", 0x0C), ("r", 0x12),
            (" ", 0x00), ("@", 0x00), ("2", 0x00), ("[", 0x1B), ("3", 0x1B), ("\\", 0x1C), ("]", 0x1D),
            ("^", 0x1E), ("6", 0x1E), ("_", 0x1F), ("-", 0x1F), ("?", 0x7F), ("8", 0x7F),
        ]
        for (ch, want) in table {
            XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: ch, mods: .ctrl)), [want], "ctrl-\(ch)")
        }
    }

    func testCtrlWithoutAMeaningSendsTheCharacter() {
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "é", mods: .ctrl)), Array("é".utf8))
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "ab", mods: .ctrl)), Array("ab".utf8), "ctrl applies to one character only")
        XCTAssertNil(TerminalKeyEncoder.controlByte(for: "!"))
    }

    func testAltPrefixesEscape() {
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "b", mods: .alt)), [0x1B, 0x62])
        XCTAssertEqual(bytes(TerminalKeyEncoder.encode(text: "x", mods: [.alt, .ctrl])), [0x1B, 0x18])
    }

    func testAccessoryBar() {
        XCTAssertEqual(TerminalAccessoryKey.allCases.map(\.rawValue), ["escape", "tab", "ctrl", "up", "down", "left", "right", "ctrlC"])
        XCTAssertEqual(TerminalAccessoryKey.ctrlC.bytes.map(bytes), [0x03])
        XCTAssertEqual(TerminalAccessoryKey.escape.bytes.map(bytes), [0x1B])
        XCTAssertEqual(TerminalAccessoryKey.tab.bytes.map(bytes), [0x09])
        XCTAssertEqual(TerminalAccessoryKey.up.bytes.map(bytes), [0x1B, 0x5B, 0x41])
        XCTAssertNil(TerminalAccessoryKey.ctrl.bytes, "ctrl is a latch, not a key")
        for key in TerminalAccessoryKey.allCases { XCTAssertFalse(key.label.isEmpty); XCTAssertFalse(key.accessibilityLabel.isEmpty) }
    }
}
