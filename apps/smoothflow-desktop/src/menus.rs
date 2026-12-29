//! The menus, and the chords they show. macOS puts them at the top of the
//! screen; Windows and Linux have them in the window.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::GlobalState;
use gpui_kit::*;
use smooth_flow_client::keymap::{self, Keymap};

use smoothflow_desktop::app_core::is_built;
use smoothflow_desktop::keys;

actions!(smoothflow, [Quit, CheckForUpdates]);

/// Something of the keymap, from a menu or its chord.
#[derive(Debug, Clone, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = smoothflow, no_json)]
pub struct Run(pub keymap::Action);

/// The menus' height in the window.
pub const BAR_HEIGHT: f32 = 30.0;

/// Whether the menus are in the window.
pub fn are_in_window() -> bool {
    cfg!(not(target_os = "macos")) || (cfg!(feature = "drive") && std::env::var_os("SMOOTHFLOW_MENU_BAR").is_some())
}

/// The keymap's chords. The deeper context wins, so a field keeps its own.
pub fn chords(map: &Keymap) -> Vec<KeyBinding> {
    let all = keymap::Action::ALL.iter().copied().filter(|a| is_built(*a));
    all.filter_map(|a| {
        let chord = map.chord(a)?;
        // Of two actions with one chord the first wins, as in the keymap.
        (map.action_for(&chord) == Some(a)).then(|| KeyBinding::new(&keys::binding(&chord), Run(a), None))
    })
    .collect()
}

fn all() -> Vec<Menu> {
    use keymap::Action as A;
    // `None` is a line between two groups.
    let menu = |name: &'static str, items: &[Option<A>]| {
        Menu::new(name).items(
            items
                .iter()
                .filter(|a| a.is_none_or(is_built))
                .map(|a| a.map_or_else(MenuItem::separator, |a| MenuItem::action(a.title(), Run(a)))),
        )
    };
    let is_mac = cfg!(target_os = "macos");
    let start = [Some(A::NewProject), Some(A::NewSession), Some(A::NewShell), None, Some(A::NewTab), None];
    let close = [Some(A::ClosePane), Some(A::CloseTab)];
    let mut file = menu("File", &[&start[..], &close].concat());
    if !is_mac {
        file.items.extend([MenuItem::separator(), MenuItem::action("Quit", Quit)]);
    }
    let edit = Menu::new("Edit").items([
        MenuItem::os_action("Undo", Undo, OsAction::Undo),
        MenuItem::os_action("Redo", Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", Cut, OsAction::Cut),
        MenuItem::os_action("Copy", Copy, OsAction::Copy),
        MenuItem::os_action("Paste", Paste, OsAction::Paste),
        MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        MenuItem::separator(),
        MenuItem::action(A::Find.title(), Run(A::Find)),
        MenuItem::action(A::FindNext.title(), Run(A::FindNext)),
        MenuItem::action(A::FindPrevious.title(), Run(A::FindPrevious)),
    ]);
    let mut view = vec![
        Some(A::Overview),
        Some(A::Pearls),
        Some(A::CommandPalette),
        None,
        Some(A::ViewTerminal),
        Some(A::ViewDiff),
        None,
        Some(A::ToggleSidebar),
        Some(A::TogglePearlRail),
    ];
    if !is_mac {
        view.extend([None, Some(A::Settings)]);
    }
    let session = [
        Some(A::Allow),
        Some(A::Deny),
        None,
        Some(A::KillResume),
        Some(A::Kill),
        Some(A::CloseOut),
        None,
        Some(A::FocusSession1),
        Some(A::FocusSession2),
        Some(A::FocusSession3),
        Some(A::FocusSession4),
        Some(A::FocusSession5),
        Some(A::FocusSession6),
        Some(A::FocusSession7),
        Some(A::FocusSession8),
        Some(A::FocusSession9),
    ];
    let panes = [
        Some(A::SplitRight),
        Some(A::SplitDown),
        Some(A::SplitLeft),
        Some(A::SplitUp),
        None,
        Some(A::FocusPaneLeft),
        Some(A::FocusPaneRight),
        Some(A::FocusPaneUp),
        Some(A::FocusPaneDown),
        None,
        Some(A::ZoomPane),
        Some(A::EqualizePanes),
        None,
        Some(A::PreviousTab),
        Some(A::NextTab),
    ];
    let updates = crate::updating::are_on();
    let mut all = Vec::new();
    if is_mac {
        let updates = updates.then(|| [MenuItem::action("Check for Updates…", CheckForUpdates), MenuItem::separator()]);
        all.push(Menu::new("SmoothFlow").items(updates.into_iter().flatten().chain([
            MenuItem::action(A::Settings.title(), Run(A::Settings)),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit SmoothFlow", Quit),
        ])));
    }
    all.extend([file, edit, menu("View", &view), menu("Session", &session), menu("Panes", &panes)]);
    if updates && !is_mac {
        all.push(Menu::new("Help").items([MenuItem::action("Check for Updates…", CheckForUpdates)]));
    }
    all
}

/// Set the menus, for the system or for [`bar`].
pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    }
    cx.set_menus(all());
    if are_in_window() {
        let owned = all().into_iter().map(Menu::owned).collect();
        GlobalState::global_mut(cx).set_app_menus(owned);
    }
}

/// The menus as a part of the window, where they belong there.
pub fn bar(cx: &mut App) -> Option<Entity<AppMenuBar>> {
    are_in_window().then(|| AppMenuBar::new(cx))
}
