//! Keystrokes, on their way to a terminal program. What bytes they are is
//! libghostty-vt's to say ([`crate::ghostty::Vt::key`]): it knows which modes
//! the program set.

use crate::ghostty::{mods, KeyPress};

/// A keystroke, toolkit-free: GPUI's `Keystroke` maps onto this one to one.
#[derive(Debug, Clone, Copy, Default)]
pub struct Key<'a> {
    /// The key's name (`a`, `enter`, `left`, …).
    pub key: &'a str,
    /// What it types, when it types something.
    pub key_char: Option<&'a str>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// ⌘ / Super. Never sent: those are the app's shortcuts.
    pub platform: bool,
    /// Held down for a while.
    pub is_repeat: bool,
    /// The modifiers only choose the character (AltGr on Windows).
    pub is_typed: bool,
}

/// Keys that do something instead of typing something.
const NAMED: [&str; 14] = [
    "enter",
    "backspace",
    "tab",
    "escape",
    "up",
    "down",
    "right",
    "left",
    "home",
    "end",
    "pageup",
    "pagedown",
    "insert",
    "delete",
];

impl Key<'_> {
    fn is_named(&self) -> bool {
        NAMED.contains(&self.key) || self.function().is_some()
    }

    fn function(&self) -> Option<u8> {
        self.key.strip_prefix('f')?.parse().ok()
    }

    /// Whether it only types something. The system's input method gets such
    /// keys first: it may make one character of several.
    #[must_use]
    pub fn is_text(&self) -> bool {
        let has_chord = (self.control || self.alt) && !self.is_typed;
        !has_chord && !self.platform && !self.is_named() && self.key_char.is_some_and(|t| !t.is_empty() && !t.chars().any(char::is_control))
    }
}

/// The chord a keystroke is, for the keymap (`smooth-flow-client::keymap`).
#[must_use]
pub fn chord(k: Key<'_>) -> smooth_flow_client::keymap::Chord {
    smooth_flow_client::keymap::Chord {
        key: k.key.to_lowercase(),
        ctrl: k.control,
        alt: k.alt,
        shift: k.shift,
        cmd: k.platform,
    }
}

/// The chord as GPUI writes it (`ctrl-shift-n`). With Shift a symbol key is
/// known by what it types, on a US keyboard.
#[must_use]
pub fn binding(chord: &smooth_flow_client::keymap::Chord) -> String {
    const SHIFTED: [(&str, &str); 21] = [
        ("[", "{"),
        ("]", "}"),
        ("\\", "|"),
        (";", ":"),
        ("'", "\""),
        (",", "<"),
        (".", ">"),
        ("/", "?"),
        ("`", "~"),
        ("-", "_"),
        ("=", "+"),
        ("1", "!"),
        ("2", "@"),
        ("3", "#"),
        ("4", "$"),
        ("5", "%"),
        ("6", "^"),
        ("7", "&"),
        ("8", "*"),
        ("9", "("),
        ("0", ")"),
    ];
    let shifted = SHIFTED.iter().find(|(k, _)| chord.shift && *k == chord.key).map(|(_, s)| *s);
    let mods = [
        (chord.ctrl, "ctrl-"),
        (chord.alt, "alt-"),
        (chord.shift && shifted.is_none(), "shift-"),
        (chord.cmd, "cmd-"),
    ];
    let mods: String = mods.iter().filter(|(is, _)| *is).map(|(_, m)| *m).collect();
    format!("{mods}{}", shifted.unwrap_or(&chord.key))
}

/// What the terminal is told, or `None` when it gets nothing (an app shortcut,
/// or a lone modifier).
#[must_use]
pub fn press(k: Key<'_>) -> Option<KeyPress<'_>> {
    if k.platform {
        return None;
    }
    let base = KeyPress {
        name: k.key,
        is_repeat: k.is_repeat,
        ..KeyPress::default()
    };
    if k.is_text() {
        let text = k.key_char.unwrap_or_default();
        let shift = if k.shift { mods::SHIFT } else { 0 };
        return Some(KeyPress {
            mods: shift,
            consumed: shift,
            text,
            ..base
        });
    }
    let mods = [(k.shift, mods::SHIFT), (k.control, mods::CTRL), (k.alt, mods::ALT)];
    let mods = mods.iter().filter(|(is, _)| *is).map(|(_, m)| m).sum();
    if k.is_named() {
        return Some(KeyPress { mods, ..base });
    }
    let text = match k.key {
        "space" => " ",
        // Option makes another character on a Mac; the program wants the key.
        key if key.chars().count() == 1 => k.key_char.filter(|t| k.alt && !k.control && t.is_ascii() && !t.is_empty()).unwrap_or(key),
        _ => return None,
    };
    Some(KeyPress { mods, text, ..base })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_are_written_for_gpui() {
        let of = |s: &str| binding(&smooth_flow_client::keymap::Chord::parse(s).expect("a chord"));
        assert_eq!(of("ctrl+shift+n"), "ctrl-shift-n");
        assert_eq!(of("cmd+opt+="), "alt-cmd-=");
        assert_eq!(of("cmd+shift+["), "cmd-{");
        assert_eq!(of("ctrl+shift+pageup"), "ctrl-shift-pageup");
        assert_eq!(of("ctrl+-"), "ctrl--");
    }

    fn k(key: &str) -> Key<'_> {
        Key { key, ..Key::default() }
    }

    /// What a program gets, after it was sent `modes`.
    fn sent(modes: &str, key: Key<'_>) -> String {
        let mut t = crate::terminal::TerminalModel::new(20, 5, &crate::theme::DARK.terminal);
        t.feed(modes.as_bytes());
        press(key).map_or_else(String::new, |p| String::from_utf8(t.key(p)).expect("text"))
    }

    fn ctrl(key: &str) -> Key<'_> {
        Key { control: true, ..k(key) }
    }

    fn typed<'a>(key: &'a str, text: &'a str) -> Key<'a> {
        Key {
            key_char: Some(text),
            ..k(key)
        }
    }

    #[test]
    fn keys_are_sent_like_xterm() {
        assert_eq!(sent("", typed("a", "a")), "a");
        assert_eq!(sent("", typed("e", "é")), "é");
        assert_eq!(
            sent(
                "",
                Key {
                    shift: true,
                    ..typed("a", "A")
                }
            ),
            "A"
        );
        assert_eq!(sent("", k("enter")), "\r");
        assert_eq!(sent("", k("backspace")), "\x7f");
        assert_eq!(sent("", k("escape")), "\x1b");
        assert_eq!(sent("", k("up")), "\x1b[A");
        assert_eq!(sent("", k("home")), "\x1b[H");
        assert_eq!(sent("", k("delete")), "\x1b[3~");
        assert_eq!(sent("", Key { shift: true, ..k("tab") }), "\x1b[Z");
        assert_eq!(sent("", ctrl("c")), "\x03");
        assert_eq!(sent("", ctrl("d")), "\x04");
        assert_eq!(sent("", ctrl("[")), "\x1b");
        assert_eq!(sent("", ctrl("i")), "\t");
        assert_eq!(sent("", ctrl("m")), "\r");
        assert_eq!(sent("", ctrl("\\")), "\x1c");
        assert_eq!(sent("", ctrl("space")), "\0");
        assert_eq!(sent("", typed("space", " ")), " ");
        assert_eq!(sent("", Key { alt: true, ..typed("b", "b") }), "\x1bb");
        assert_eq!(
            sent(
                "",
                Key {
                    alt: true, ..typed("b", "∫")
                }
            ),
            "\x1bb",
            "Option on a Mac"
        );
        assert_eq!(
            sent(
                "",
                Key {
                    platform: true,
                    ..typed("c", "c")
                }
            ),
            "",
            "⌘C is the app's"
        );
        assert_eq!(sent("", k("shift")), "");
    }

    #[test]
    fn modifiers_and_modes_change_what_a_key_sends() {
        assert_eq!(sent("\x1b[?1h", k("up")), "\x1bOA", "application cursor keys");
        assert_eq!(sent("", ctrl("left")), "\x1b[1;5D");
        assert_eq!(sent("", Key { shift: true, ..k("up") }), "\x1b[1;2A");
        assert_eq!(sent("", k("f1")), "\x1bOP");
        assert_eq!(sent("", k("f12")), "\x1b[24~");
        assert_eq!(sent("\x1b[>1u", Key { shift: true, ..k("enter") }), "\x1b[13;2u", "the Kitty keyboard protocol");
        assert_eq!(sent("\x1b[>1u", ctrl("c")), "\x1b[99;5u");
        assert_eq!(sent("\x1b[>1u", ctrl("[")), "\x1b[91;5u");
        assert_eq!(sent("\x1b[>1u", typed("a", "a")), "a");
    }

    #[test]
    fn altgr_types_and_ctrl_alt_does_not() {
        let at = Key {
            control: true,
            alt: true,
            ..typed("q", "@")
        };
        assert!(!at.is_text());
        let at = Key { is_typed: true, ..at };
        assert!(at.is_text());
        assert_eq!(sent("", at), "@");
        assert!(!k("enter").is_text() && !typed("enter", "\n").is_text() && !k("f5").is_text());
        assert!(typed("f", "f").is_text() && typed("space", " ").is_text());
        assert!(!ctrl("a").is_text());
    }

    #[test]
    fn keystrokes_become_keymap_chords() {
        use smooth_flow_client::keymap::{Action, Chord, Keymap, Platform};
        let c = chord(Key {
            control: true,
            shift: true,
            ..k("N")
        });
        assert_eq!(Some(c.clone()), Chord::parse("ctrl+shift+n"));
        assert_eq!(Keymap::defaults(Platform::Other).action_for(&c), Some(Action::NewSession));
        let c = chord(Key {
            control: true,
            alt: true,
            ..k("left")
        });
        assert_eq!(Keymap::defaults(Platform::Other).action_for(&c), Some(Action::FocusPaneLeft));
        assert_eq!(
            Keymap::defaults(Platform::Other).action_for(&chord(Key { control: true, ..k("c") })),
            None,
            "Ctrl+C is the program's"
        );
    }
}
