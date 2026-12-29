//! The window's colours, light and dark: the Mac app's `Theme.swift`, value
//! for value. Warm neutrals; coral for the one main action, amber only for
//! "needs you", teal and blue only for Big Smooth.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::terminal::Rgb;

/// A colour and how much of it covers what is below.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub rgb: Rgb,
    pub alpha: f32,
}

const fn ink(rgb: Rgb) -> Ink {
    Ink { rgb, alpha: 1.0 }
}

const fn tint(rgb: Rgb, alpha: f32) -> Ink {
    Ink { rgb, alpha }
}

/// A terminal's own colours.
#[derive(Debug, PartialEq, Eq)]
pub struct Terminal {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub cursor_text: Rgb,
    pub selection: Rgb,
    /// Behind a match of Find, and behind the chosen one.
    pub found: Rgb,
    pub chosen: Rgb,
    /// The text of the chosen one.
    pub found_text: Rgb,
    /// ANSI 0–15.
    pub ansi: [Rgb; 16],
}

#[derive(Debug)]
pub struct Theme {
    pub is_dark: bool,
    pub ground: Ink,
    pub sidebar_ground: Ink,
    pub panel_ground: Ink,
    pub surface: Ink,
    pub surface_elevated: Ink,
    pub field_ground: Ink,
    pub selection: Ink,
    pub hover: Ink,
    pub border: Ink,
    pub border_strong: Ink,
    pub border_focused: Ink,
    pub ink: Ink,
    pub muted: Ink,
    pub faint: Ink,
    pub coral: Ink,
    pub coral_hover: Ink,
    pub coral_wash: Ink,
    pub coral_border: Ink,
    pub amber: Ink,
    pub amber_wash: Ink,
    pub amber_border: Ink,
    pub online: Ink,
    pub danger: Ink,
    pub danger_wash: Ink,
    pub added: Ink,
    pub teal: Ink,
    pub blue: Ink,
    pub terminal: Terminal,
}

pub static DARK: Theme = Theme {
    is_dark: true,
    ground: ink(0x0017_1513),
    sidebar_ground: ink(0x001c_1917),
    panel_ground: ink(0x001b_1816),
    surface: ink(0x0023_1f1c),
    surface_elevated: ink(0x002c_2723),
    field_ground: ink(0x001a_1715),
    selection: tint(0x00f5_efe6, 0.09),
    hover: tint(0x00f5_efe6, 0.05),
    border: tint(0x00f5_efe6, 0.09),
    border_strong: tint(0x00f5_efe6, 0.17),
    border_focused: tint(0x00f5_efe6, 0.34),
    ink: ink(0x00ef_eae2),
    muted: ink(0x00a8_9f94),
    faint: ink(0x0085_7c72),
    coral: ink(0x00cc_5031),
    coral_hover: ink(0x00db_5f40),
    coral_wash: tint(0x00cc_5031, 0.14),
    coral_border: tint(0x00cc_5031, 0.38),
    amber: ink(0x00e8_a62e),
    amber_wash: tint(0x00e8_a62e, 0.12),
    amber_border: tint(0x00e8_a62e, 0.38),
    online: ink(0x003e_b884),
    danger: ink(0x00e0_5a5a),
    danger_wash: tint(0x00e0_5a5a, 0.15),
    added: ink(0x0052_c17a),
    teal: ink(0x0000_a6a6),
    blue: ink(0x002e_62e6),
    terminal: Terminal {
        foreground: 0x00ef_eae2,
        background: 0x0017_1513,
        cursor: 0x00db_5f40,
        cursor_text: 0x0017_1513,
        selection: 0x003d_352e,
        found: 0x0057_4a3c,
        chosen: 0x00cc_5031,
        found_text: 0x00ff_ffff,
        ansi: [
            0x003a_332d,
            0x00e5_686b,
            0x0058_c08a,
            0x00e0_b25a,
            0x007c_9ff0,
            0x00c9_8bd0,
            0x004f_b9bc,
            0x00cf_c7bb,
            0x0085_7c72,
            0x00f0_8484,
            0x007a_d3a3,
            0x00f0_c878,
            0x009d_b8f6,
            0x00db_a6e0,
            0x0078_cfd1,
            0x00f7_f3ec,
        ],
    },
};

pub static LIGHT: Theme = Theme {
    is_dark: false,
    ground: ink(0x00f5_f2ec),
    sidebar_ground: ink(0x00ef_ece5),
    panel_ground: ink(0x00f8_f6f1),
    surface: ink(0x00ff_ffff),
    surface_elevated: ink(0x00ef_ebe3),
    field_ground: ink(0x00ff_ffff),
    selection: tint(0x001f_1b18, 0.075),
    hover: tint(0x001f_1b18, 0.045),
    border: tint(0x001f_1b18, 0.10),
    border_strong: tint(0x001f_1b18, 0.18),
    border_focused: tint(0x001f_1b18, 0.34),
    ink: ink(0x001f_1b18),
    muted: ink(0x0063_5b52),
    // Darker than the Mac's 91877D, which is under 3:1 on the sidebar.
    faint: ink(0x0085_7b71),
    coral: ink(0x00be_4424),
    coral_hover: ink(0x00aa_3a1c),
    coral_wash: tint(0x00be_4424, 0.10),
    coral_border: tint(0x00be_4424, 0.30),
    amber: ink(0x00b5_7007),
    amber_wash: ink(0x00fe_f3d6),
    amber_border: tint(0x00c9_840f, 0.40),
    online: ink(0x001a_8759),
    danger: ink(0x00c4_3434),
    danger_wash: tint(0x00c4_3434, 0.10),
    added: ink(0x001c_8a4b),
    teal: ink(0x000e_8c93),
    blue: ink(0x001e_4ec7),
    terminal: Terminal {
        foreground: 0x001f_1b18,
        background: 0x00f5_f2ec,
        cursor: 0x00be_4424,
        cursor_text: 0x00fa_f8f4,
        selection: 0x00e4_ddd0,
        found: 0x00f0_d3b4,
        chosen: 0x00be_4424,
        found_text: 0x00ff_ffff,
        ansi: [
            0x002d_2824,
            0x00b8_3232,
            0x001d_7a4c,
            0x009a_6008,
            0x0023_53b5,
            0x008e_3b8a,
            0x000d_7a7e,
            0x0066_5e55,
            0x007a_7167,
            0x00ce_4432,
            0x001a_8a58,
            0x00ad_6e0a,
            0x002d_62cc,
            0x00a3_489d,
            0x0010_8a8f,
            0x001f_1b18,
        ],
    },
};

/// What the person chose. `System` follows the desktop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::System => "Same as the system",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    #[must_use]
    pub const fn is_dark(self, system_is_dark: bool) -> bool {
        match self {
            Self::System => system_is_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[must_use]
pub fn of(is_dark: bool) -> &'static Theme {
    if is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

static IS_LIGHT: AtomicBool = AtomicBool::new(false);

/// What the window is drawn with. One process has one look, so every drawing
/// function reads it here.
#[must_use]
pub fn current() -> &'static Theme {
    of(!IS_LIGHT.load(Ordering::Relaxed))
}

pub fn set_current(is_dark: bool) {
    IS_LIGHT.store(!is_dark, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: Rgb) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((rgb >> shift) & 0xff) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126f64.mul_add(channel(16), 0.7152f64.mul_add(channel(8), 0.0722 * channel(0)))
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_can_be_read_on_every_ground() {
        for t in [&DARK, &LIGHT] {
            for ground in [t.ground, t.sidebar_ground, t.panel_ground, t.surface] {
                assert!(contrast(t.ink.rgb, ground.rgb) > 7.0);
                assert!(contrast(t.muted.rgb, ground.rgb) > 4.5, "{:x}", t.muted.rgb);
                assert!(contrast(t.faint.rgb, ground.rgb) > 3.0, "{:x}", t.faint.rgb);
            }
            assert!(contrast(0x00ff_ffff, t.coral.rgb) > 4.0, "white on the main button");
            assert!(contrast(t.terminal.foreground, t.terminal.background) > 7.0);
            // Every colour but black (and white, on paper) is told from the ground.
            for c in &t.terminal.ansi[1..15] {
                assert!(contrast(*c, t.terminal.background) > 2.9, "{c:x}");
            }
        }
    }

    #[test]
    fn the_appearance_follows_the_system_unless_one_is_chosen() {
        assert!(Appearance::System.is_dark(true) && !Appearance::System.is_dark(false));
        assert!(!Appearance::Light.is_dark(true));
        assert!(Appearance::Dark.is_dark(false));
        assert!(of(true).is_dark && !of(false).is_dark);
        assert_eq!(Appearance::ALL.map(Appearance::title).len(), 3);
    }
}
