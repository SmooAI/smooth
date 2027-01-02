// A release has no console window behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! SmoothFlow for Linux and Windows: the projects and agents of this computer
//! with GPU-rendered terminals, built on GPUI from the SmoothFlow Client Spec
//! (docs/Architecture/SmoothFlow-Client-Spec.md).

mod diff_view;
#[cfg(feature = "drive")]
mod drive;
mod menus;
mod overlay;
mod page_view;
mod panel;
mod pearls_view;
mod settings_view;
mod sidebar;
mod talk_view;
mod team_view;
mod typing;
mod ui;
mod updating;
mod view;
mod workspace;

use gpui_kit::component::input::{Copy, Paste, SelectAll};
use gpui_kit::component::Root;
use gpui_kit::*;
use smoothflow_desktop::install::Installed;
use smoothflow_desktop::net;
use smoothflow_desktop::own_daemon::{self, OwnDaemon};
use workspace::{FieldBack, FieldNext, Leave, SearchDown, SearchUp};

/// Set, the window opens behind the others: for tests and screenshots.
const IN_BACK: &str = "SMOOTHFLOW_IN_BACK";

fn keys() -> Vec<KeyBinding> {
    // A program in a terminal gets these keys, not the kit.
    let plain = ["tab", "shift-tab", "ctrl-c"].map(|k| KeyBinding::new(k, NoAction {}, Some("Terminal")));
    let mut all = plain.to_vec();
    let (copy, paste, every) = if cfg!(target_os = "macos") {
        (&["cmd-c"][..], &["cmd-v"][..], &["cmd-a"][..])
    } else if cfg!(windows) {
        (
            &["ctrl-shift-c", "ctrl-insert"][..],
            &["ctrl-shift-v", "shift-insert", "ctrl-v"][..],
            &["ctrl-shift-a"][..],
        )
    } else {
        (
            &["ctrl-shift-c", "ctrl-insert"][..],
            &["ctrl-shift-v", "shift-insert"][..],
            &["ctrl-shift-a"][..],
        )
    };
    all.extend(copy.iter().map(|k| KeyBinding::new(k, Copy, Some("Terminal"))));
    all.extend(paste.iter().map(|k| KeyBinding::new(k, Paste, Some("Terminal"))));
    all.extend(every.iter().map(|k| KeyBinding::new(k, SelectAll, Some("Terminal"))));
    let sheet = Some("NewSession > Input");
    all.extend([
        KeyBinding::new("tab", FieldNext, sheet),
        KeyBinding::new("shift-tab", FieldBack, sheet),
        KeyBinding::new("up", SearchUp, sheet),
        KeyBinding::new("down", SearchDown, sheet),
        KeyBinding::new("escape", Leave, sheet),
        KeyBinding::new("up", SearchUp, Some("Search > Input")),
        KeyBinding::new("down", SearchDown, Some("Search > Input")),
        KeyBinding::new("escape", Leave, Some("Search > Input")),
        KeyBinding::new("escape", Leave, Some("Rename > Input")),
        KeyBinding::new("escape", Leave, Some("Find > Input")),
        KeyBinding::new("escape", Leave, Some("Draft > Input")),
    ]);
    all
}

/// `--version`, for the installer's check and for people.
fn said_its_version() -> bool {
    let is_asked = std::env::args_os().nth(1).is_some_and(|a| a == "--version");
    if is_asked {
        println!("smoothflow {}", env!("CARGO_PKG_VERSION"));
    }
    is_asked
}

fn main() {
    if said_its_version() {
        return;
    }
    let home = dirs_next::home_dir().unwrap_or_default();
    let smooth_dir = home.join(".smooth");
    let installed = Installed::this();
    if let Some(i) = installed.clone() {
        std::thread::spawn(move || i.tidy());
    }
    // An installed copy brings its daemon; a build uses the one that runs.
    let daemon = installed.as_ref().and_then(|i| OwnDaemon::of(i, &home));
    let (out, events) = match daemon.clone() {
        Some(d) => net::start_with(move || d.locate().ok_or_else(|| own_daemon::NO_START.to_string())),
        None => net::start(smooth_dir.clone()),
    };
    let updates = updating::Updates::new(installed, daemon);
    let keymap = workspace::load_keymap(&smooth_dir);
    gpui_kit::application().with_assets(ui::Icons).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        ui::load_fonts(cx);
        cx.bind_keys(menus::chords(&keymap));
        cx.bind_keys(keys());
        menus::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let is_in_back = std::env::var_os(IN_BACK).is_some();
        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("ai.smoo.smoothflow".into()),
            window_min_size: Some(size(px(860.0), px(520.0))),
            focus: !is_in_back,
            titlebar: Some(TitlebarOptions {
                title: Some("SmoothFlow".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| workspace::Workspace::new(out, events, keymap, &smooth_dir, updates, window, cx));
            view.read(cx).focus_handle().clone().focus(window, cx);
            cx.new(|cx| Root::new(view, window, cx))
        });
        if opened.is_err() {
            eprintln!("smoothflow: could not open a window");
            cx.quit();
            return;
        }
        #[cfg(feature = "drive")]
        if let Ok(window) = opened {
            drive::follow(window.into(), cx);
        }
        if !is_in_back {
            cx.activate(true);
        }
    });
}
