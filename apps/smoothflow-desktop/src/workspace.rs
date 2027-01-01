//! The window: a GPUI entity around the toolkit-free [`Core`]. Everything the
//! window *does* lives in `smoothflow_desktop::app_core` (so `tests/e2e.rs`
//! can drive it against a real daemon); this adds only what needs GPUI:
//! focus, font metrics, text fields, repaints, a clock, and running requests
//! on a background thread. The other modules here draw.
//!
//! The sidebar, the page and the panel are views of their own ([`Part`]), kept
//! from one frame to the next: output of a terminal repaints the terminals and
//! nothing else.

use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::*;
use smooth_flow_client::board::Place;
use smooth_flow_client::gate::CenterTab;
use smooth_flow_client::keymap::{Action, Keymap, Platform};
use smooth_flow_client::pane::Divider;
use smooth_flow_client::team::Team;

use smoothflow_desktop::app_core::{draft_to, Confirmed, Core, Fetch, PaneFrame, Shown};
use smoothflow_desktop::board_store::START;
use smoothflow_desktop::frames::Inbound;
use smoothflow_desktop::keys;
use smoothflow_desktop::layout::CellMetrics;
use smoothflow_desktop::net::{Event, Outbox};
use smoothflow_desktop::pages::{Page, Saved};
use smoothflow_desktop::sheet::{Effect, Focus};

use crate::pearls_view::PearlsView;
use crate::typing::Typing;
use crate::ui;

actions!(smoothflow, [SearchUp, SearchDown, Leave, FieldNext, FieldBack]);

/// How long after the window lost the keyboard it is still read often.
const LOOKED_AT: Duration = Duration::from_secs(600);

/// Fields of the Start page beside [`START`] itself.
pub const BEGIN_NAME: &str = "begin:name";
pub const BEGIN_REPO: &str = "begin:repo";
pub const BEGIN_DIR: &str = "begin:dir";
pub const SEARCH: &str = "search";
pub const RENAME: &str = "rename";
pub use smoothflow_desktop::board_store::TEMPLATE;
/// The comment on a diff that is being written.
pub const DRAFT: &str = "draft";
pub const FIND: &str = "find";
/// What the New Session sheet's fields start with.
pub const SHEET: &str = "sheet:";
pub const SHEET_DIR: &str = "sheet:dir";
pub const SHEET_PROMPT: &str = "sheet:prompt";
/// The person's own shortcuts.
pub const KEYS_FILE: &str = "~/.smooth/smoothflow/keybindings.toml";
/// The folder a project's team starts in.
pub const TEAM_DIR: &str = "team-dir";

#[derive(Clone)]
enum Field {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

struct Kept {
    field: Field,
    hint: SharedString,
    _events: Subscription,
}

/// What gets a new name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rename {
    Project(Place),
    Session(String),
}

/// What the window remembers about itself: nothing here leaves it.
#[derive(Default)]
pub struct Ui {
    /// The folds that are open.
    pub open: HashSet<String>,
    /// Who a message goes to, by draft.
    pub to: HashMap<String, String>,
    /// What an agent starts on, by draft.
    pub on: HashMap<String, String>,
    /// The task whose composer is open.
    pub task: Option<String>,
    pub renaming: Option<Rename>,
    /// The team as it is being changed.
    pub team: Option<(Place, Team)>,
    /// The folder's file that is read.
    pub file: Option<String>,
    pub drag: Option<Divider>,
    /// The chat on screen: whose, its scroll position, and how long it was.
    pub log: Option<(Place, ScrollHandle, usize)>,
    /// The conversation on screen.
    pub talk: Option<crate::talk_view::TalkLog>,
    pub found: ScrollHandle,
    /// The repos whose models and templates were asked for since the page
    /// changed.
    asked_teams: HashSet<Option<String>>,
    /// What a dialog put in a field, until the field is drawn next.
    pub typed_elsewhere: HashMap<String, String>,
    pub settings: crate::settings_view::Tab,
    /// The New Session sheet's list.
    pub kinds: ScrollHandle,
    /// The line of the diff the draft is about.
    pub draft_at: Option<String>,
    /// The find bar was asked for: it gets the keyboard once it is there.
    to_find: bool,
}

/// A part of the window that is drawn again only when something changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Sidebar,
    Page,
    Panel,
    Log,
}

pub struct Part {
    ws: WeakEntity<Workspace>,
    what: What,
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let what = self.what;
        self.ws
            .update(cx, |ws, cx| {
                let el = match what {
                    What::Sidebar => ws.sidebar(window, cx),
                    What::Page => ws.page_view(window, cx),
                    What::Panel => ws.panel(window, cx),
                    What::Log => ws.log_view(window, cx),
                };
                // A page may have asked for what it shows.
                ws.run_queue(cx);
                el
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

pub struct Workspace {
    pub(crate) focus: FocusHandle,
    pub(crate) metrics: Option<CellMetrics>,
    /// The font size `metrics` were measured at.
    pub(crate) measured_at: f32,
    /// The Diff body's virtualized list.
    pub(crate) diff_scroll: gpui_kit::component::VirtualListScrollHandle,
    /// The pane area's top-left in the window (sidebar and bars above it).
    pub(crate) pane_origin: (f32, f32),
    /// The panes as they were laid out last.
    pub(crate) frames: Vec<PaneFrame>,
    pub(crate) typing: Typing,
    pub(crate) started: Instant,
    pub(crate) menus: Option<Entity<AppMenuBar>>,
    /// The room the menus take at the top.
    pub(crate) menu_height: f32,
    pub(crate) ui: Ui,
    /// None in a copy that can't update itself.
    pub(crate) updates: Option<crate::updating::Updates>,
    /// While its page is open.
    pearls: Option<Entity<PearlsView>>,
    has_seen_pearls: bool,
    parts: HashMap<What, Entity<Part>>,
    fields: HashMap<String, Kept>,
    saved_at: PathBuf,
    is_dark: Option<bool>,
    active_at: Instant,
    /// What had the keyboard's attention last, to see it change.
    focused_on: Option<FocusOn>,
    core: Core,
}

impl std::hash::Hash for What {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (*self as u8).hash(state);
    }
}

/// What decides where the keyboard belongs.
#[derive(Debug, Clone, PartialEq)]
struct FocusOn {
    search: bool,
    rename: Option<Rename>,
    modal: bool,
    pearl: Option<String>,
    sheet: Option<smoothflow_desktop::sheet::Focus>,
    draft: Option<String>,
    shown: Shown,
    tab: usize,
}

/// The view reads the core's state as if it were the workspace's own.
impl Deref for Workspace {
    type Target = Core;
    fn deref(&self) -> &Core {
        &self.core
    }
}

impl DerefMut for Workspace {
    fn deref_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

impl Workspace {
    pub fn new(
        out: Outbox,
        events: futures::channel::mpsc::UnboundedReceiver<Event>,
        keymap: Keymap,
        smooth_dir: &std::path::Path,
        updates: Option<crate::updating::Updates>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            let mut events = events;
            while let Some(ev) = events.next().await {
                let is_output = matches!(ev, Event::Frame(Inbound::Output { .. }));
                let done = this.update(cx, |ws, cx| {
                    ws.core.apply(ev);
                    if is_output {
                        cx.notify();
                    } else {
                        ws.changed(cx);
                    }
                });
                if done.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let done = this.update_in(cx, |ws, window, cx| {
                if window.is_window_active() {
                    ws.active_at = Instant::now();
                }
                let is_looked_at = ws.active_at.elapsed() < LOOKED_AT;
                ws.core.tick(Instant::now(), is_looked_at);
                ws.update_when_due(cx);
                ws.run_queue(cx);
            });
            if done.is_err() {
                break;
            }
        })
        .detach();
        cx.observe_window_appearance(window, |ws, window, cx| ws.dress(window, cx)).detach();
        cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();

        let home = dirs_next::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
        let mut core = Core::new(out, keymap, home);
        let saved_at = smooth_dir.join("smoothflow/desktop.json");
        if let Ok(text) = std::fs::read_to_string(&saved_at) {
            core.saved = Saved::read(&text);
            core.diff.split = core.saved.diff_split;
        }
        let menus = crate::menus::bar(cx);
        let ws = cx.entity().downgrade();
        let parts = [What::Sidebar, What::Page, What::Panel, What::Log]
            .map(|what| (what, cx.new(|_| Part { ws: ws.clone(), what })))
            .into();
        let mut it = Self {
            focus: cx.focus_handle(),
            metrics: None,
            measured_at: 0.0,
            diff_scroll: gpui_kit::component::VirtualListScrollHandle::new(),
            pane_origin: (0.0, 0.0),
            frames: Vec::new(),
            typing: Typing::default(),
            started: Instant::now(),
            menu_height: if menus.is_some() { crate::menus::BAR_HEIGHT } else { 0.0 },
            menus,
            ui: Ui::default(),
            updates,
            pearls: None,
            has_seen_pearls: false,
            parts,
            fields: HashMap::new(),
            saved_at,
            is_dark: None,
            active_at: Instant::now(),
            focused_on: None,
            core,
        };
        it.dress(window, cx);
        it
    }

    pub const fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Light or dark, as the person chose or as the system is.
    pub fn dress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let system = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let is_dark = self.core.saved.appearance.is_dark(system);
        if self.is_dark != Some(is_dark) {
            self.is_dark = Some(is_dark);
            self.core.set_dark(is_dark);
            ui::dress(is_dark, window, cx);
            self.changed(cx);
        }
    }

    // ── what follows a change ───────────────────────────────────────────

    /// Something other than a terminal's text changed: draw everything again,
    /// send what is waiting, and keep what is kept.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        self.run_queue(cx);
        if let Some(saved) = self.core.take_unsaved() {
            let path = self.saved_at.clone();
            cx.background_spawn(async move { write_file(&path, &saved.write()) }).detach();
        }
        for p in self.parts.values() {
            p.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn run_queue(&mut self, cx: &mut Context<Self>) {
        let fetches = self.core.take_fetches();
        self.fetch(fetches, cx);
    }

    /// Ask the daemon off the UI thread.
    fn fetch(&self, fetches: Vec<Fetch>, cx: &Context<Self>) {
        for f in fetches {
            cx.spawn(async move |this, cx| {
                let loaded = cx.background_spawn(async move { f.run() }).await;
                this.update(cx, |ws, cx| {
                    ws.core.loaded(loaded);
                    ws.changed(cx);
                })
                .ok();
            })
            .detach();
        }
    }

    pub(crate) fn part(&self, what: What) -> Option<Entity<Part>> {
        self.parts.get(&what).cloned()
    }

    /// What a click does, and that something changed.
    pub(crate) fn on<F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static>(
        cx: &Context<Self>,
        f: F,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F> {
        let ws = cx.weak_entity();
        move |_, window, cx| {
            ws.update(cx, |ws, cx| {
                f(ws, window, cx);
                ws.changed(cx);
            })
            .ok();
        }
    }

    // ── keyboard ────────────────────────────────────────────────────────

    pub(crate) fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let key = keys::Key {
            key: &k.key,
            key_char: k.key_char.as_deref(),
            control: k.modifiers.control,
            alt: k.modifiers.alt,
            shift: k.modifiers.shift,
            platform: k.modifiers.platform,
            is_repeat: ev.is_held,
            is_typed: ev.prefer_character_input,
        };
        if !self.focus.is_focused(window) {
            // A field has the keyboard: only chords are the window's.
            if key.key == "escape" {
                window.focus(&self.focus, cx);
            } else if key.control || key.alt || key.platform {
                if let Some(action) = self.core.keymap.action_for(&keys::chord(key)) {
                    cx.stop_propagation();
                    self.act(action, cx);
                }
            }
            return;
        }
        if self.core.typing_to().is_some() {
            // Windows has one key for copying and for stopping a program.
            if cfg!(windows) && key.key == "c" && key.control && !key.shift && !key.alt && self.copy_selected(cx) {
                self.core.select_none();
                cx.stop_propagation();
                cx.notify();
                return;
            }
            // Text goes to the input method first, which gives it back as
            // text. A held key would open the Mac's list of accents instead.
            if key.is_text() && !(cfg!(target_os = "macos") && ev.is_held) {
                return;
            }
        }
        cx.stop_propagation();
        let fetches = self.core.key(key);
        self.fetch(fetches, cx);
        self.changed(cx);
    }

    /// A chord or a menu item. What is modal is answered first.
    pub(crate) fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.core.dialog.is_none() && self.core.sheet.is_none() {
            self.act(action, cx);
        }
    }

    /// A key a field of the New Session sheet leaves to it.
    pub(crate) fn sheet_key(&mut self, key: &str, is_shift: bool, cx: &mut Context<Self>) {
        let effects = self.core.sheet.as_mut().map(|s| s.key(key, is_shift)).unwrap_or_default();
        self.run_effects(effects, cx);
    }

    /// Run a keymap action (also what the buttons call).
    pub(crate) fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        let fetches = self.core.act(action);
        self.fetch(fetches, cx);
        let is_find = matches!(action, Action::Find | Action::FindNext | Action::FindPrevious);
        // Next and Previous open the bar where there is none.
        if is_find && self.core.finding().is_some() && (action == Action::Find || !self.fields.contains_key(FIND)) {
            self.ui.to_find = true;
            self.follow_find(cx);
        }
        self.changed(cx);
    }

    /// Bring the keyboard to where it belongs when what is on screen changed.
    pub(crate) fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = FocusOn {
            search: self.core.search.is_some(),
            rename: self.ui.renaming.clone(),
            modal: self.core.dialog.is_some() || self.core.sheet.is_some(),
            pearl: self.core.pearl.as_ref().map(|o| o.pearl.id.clone()),
            sheet: self.core.sheet.as_ref().map(|s| s.focus),
            draft: self.core.diff.draft.as_ref().map(|d| d.target.place()),
            shown: self.core.shown(),
            tab: self.core.surfaces.active,
        };
        let to_find = std::mem::take(&mut self.ui.to_find);
        if self.focused_on.as_ref() == Some(&on) && !to_find {
            return;
        }
        let was = self.focused_on.replace(on.clone());
        if was.as_ref().is_none_or(|w| w.shown != on.shown) {
            self.ui.asked_teams.clear();
            self.drop_fields("seat:");
            if on.shown != Shown::Page(Page::Pearls) {
                if let Some(view) = self.pearls.take() {
                    view.update(cx, |v, _| v.rest(window));
                }
            }
            if on.shown == Shown::Page(Page::Settings) {
                self.core.read_harnesses();
                self.run_queue(cx);
            }
        }
        if let (Some(Focus::Kind), Some(s)) = (on.sheet, &self.core.sheet) {
            self.ui.kinds.scroll_to_item(s.kind);
        }
        if on.search && !was.is_some_and(|w| w.search) {
            self.ui.found = ScrollHandle::new();
            self.set(SEARCH, "", window, cx);
        }
        cx.defer_in(window, move |ws, window, cx| {
            let is_flying = on.shown == Shown::Page(Page::Pearls) && !on.modal && !on.search && on.rename.is_none() && on.pearl.is_none();
            if let Some(view) = ws.pearls.as_ref().filter(|_| is_flying) {
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
                return;
            }
            let start = on.pearl.as_deref().map(smoothflow_desktop::app_core::draft_start);
            let id = if on.modal {
                match on.sheet {
                    Some(Focus::Directory) => Some(SHEET_DIR),
                    Some(Focus::Prompt) => Some(SHEET_PROMPT),
                    _ => None,
                }
            } else if on.search {
                Some(SEARCH)
            } else if on.rename.is_some() {
                Some(RENAME)
            } else if start.is_some() {
                start.as_deref()
            } else if on.shown == Shown::Page(Page::New) {
                Some(START)
            } else if on.draft.is_some() && ws.core.center == CenterTab::Diff {
                Some(DRAFT)
            } else if to_find {
                Some(FIND)
            } else {
                None
            };
            match id.and_then(|id| ws.fields.get(id)).map(|k| k.field.clone()) {
                Some(Field::Line(f)) => f.update(cx, |f, cx| f.focus(window, cx)),
                Some(Field::Area(f)) => f.update(cx, |f, cx| f.focus(window, cx)),
                None => window.focus(&ws.focus, cx),
            }
        });
    }

    // ── fields ──────────────────────────────────────────────────────────

    /// The one-line field `id`, made when it is first shown.
    pub(crate) fn line(&mut self, id: &str, hint: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(Kept { field: Field::Line(f), .. }) = self.fields.get(id) {
            let f = f.clone();
            self.rehint(id, hint, window, cx);
            return f;
        }
        let f = cx.new(|cx| InputState::new(window, cx).placeholder(hint.to_string()).default_value(value.to_string()));
        let name = id.to_string();
        let events = cx.subscribe_in(&f, window, move |ws, _, ev: &InputEvent, window, cx| ws.field_event(&name, ev, window, cx));
        self.keep(id, hint, Field::Line(f.clone()), events);
        f
    }

    /// The field `id` for several lines. Return sends it, unless it is the
    /// one on the Start page.
    pub(crate) fn area(&mut self, id: &str, hint: &str, rows: (usize, usize), window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        if let Some(Kept { field: Field::Area(f), .. }) = self.fields.get(id) {
            let f = f.clone();
            self.rehint(id, hint, window, cx);
            return f;
        }
        let sends = id != START && id != DRAFT;
        let f = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(hint.to_string())
                .auto_grow(rows.0, rows.1)
                .submit_on_enter(sends)
        });
        let name = id.to_string();
        let events = cx.subscribe_in(&f, window, move |ws, _, ev: &InputEvent, window, cx| ws.field_event(&name, ev, window, cx));
        self.keep(id, hint, Field::Area(f.clone()), events);
        f
    }

    fn keep(&mut self, id: &str, hint: &str, field: Field, events: Subscription) {
        let hint = hint.to_string().into();
        self.fields.insert(id.to_string(), Kept { field, hint, _events: events });
    }

    fn rehint(&mut self, id: &str, hint: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(k) = self.fields.get_mut(id).filter(|k| k.hint != hint) else {
            return;
        };
        k.hint = hint.to_string().into();
        let hint = k.hint.clone();
        match k.field.clone() {
            Field::Line(f) => f.update(cx, |f, cx| f.set_placeholder(hint, window, cx)),
            Field::Area(f) => f.update(cx, |f, cx| f.set_placeholder(hint, window, cx)),
        }
    }

    pub(crate) fn value(&self, id: &str, cx: &App) -> String {
        match self.fields.get(id).map(|k| &k.field) {
            Some(Field::Line(f)) => f.read(cx).value().to_string(),
            Some(Field::Area(f)) => f.read(cx).value().to_string(),
            None => String::new(),
        }
    }

    /// Put other text in a field, if there is one and it says something else.
    pub(crate) fn set(&self, id: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.value(id, cx) == value {
            return;
        }
        let value = value.to_string();
        match self.fields.get(id).map(|k| k.field.clone()) {
            Some(Field::Line(f)) => f.update(cx, |f, cx| f.set_value(value, window, cx)),
            Some(Field::Area(f)) => f.update(cx, |f, cx| f.set_value(value, window, cx)),
            None => {}
        }
    }

    /// Forget the fields whose id starts with `start`.
    pub(crate) fn drop_fields(&mut self, start: &str) {
        self.fields.retain(|id, _| !id.starts_with(start));
    }

    /// What was sent is no longer a draft.
    pub(crate) fn clear_sent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for id in self.core.take_cleared() {
            self.set(&id, "", window, cx);
            if id == START {
                self.set(BEGIN_NAME, "", window, cx);
                self.set(BEGIN_REPO, "", window, cx);
                self.drop_fields("seat:");
            }
            if id.starts_with("team:") {
                self.stop_team_edit();
            }
            if id == TEMPLATE {
                // The new one is in the answer to the next question.
                self.ui.asked_teams.clear();
            }
            if self.ui.task.as_ref().is_some_and(|task| id == format!("start:{task}")) {
                self.ui.task = None;
            }
        }
        if self.core.page == Some(Page::New) {
            let dir = self.core.form.dir().to_string();
            self.set(BEGIN_DIR, &dir, window, cx);
        }
        for (id, value) in std::mem::take(&mut self.ui.typed_elsewhere) {
            self.set(&id, &value, window, cx);
        }
    }

    fn field_event(&mut self, id: &str, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Change => self.field_changed(id, window, cx),
            InputEvent::PressEnter { secondary, shift } => self.field_entered(id, *secondary, *shift, cx),
            InputEvent::Focus => {
                if let Some(s) = &mut self.core.sheet {
                    match id {
                        SHEET_DIR => s.focus = Focus::Directory,
                        SHEET_PROMPT => s.focus = Focus::Prompt,
                        _ => {}
                    }
                }
            }
            InputEvent::Blur => {}
        }
        self.changed(cx);
    }

    fn field_changed(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.value(id, cx);
        match id {
            START => self.core.form.said = value,
            BEGIN_NAME => self.core.form.name = value,
            BEGIN_REPO => self.core.form.repository = value,
            BEGIN_DIR => self.core.form.set_dir(&value),
            TEAM_DIR => self.set_folder(false, &value),
            FIND => self.needle_typed(value, cx),
            DRAFT => self.core.diff.write(&value),
            SHEET_DIR => {
                let effects = self.core.sheet.as_mut().map(|s| s.directory_typed(&value)).unwrap_or_default();
                self.run_effects(effects, cx);
            }
            SHEET_PROMPT => {
                if let Some(s) = &mut self.core.sheet {
                    s.prompt = value;
                }
            }
            SEARCH => {
                if let Some(s) = &mut self.core.search {
                    s.set_query(&value);
                    self.ui.found.scroll_to_item(0);
                }
            }
            _ => self.seat_typed(id, value, window, cx),
        }
    }

    fn field_entered(&mut self, id: &str, is_secondary: bool, is_shift: bool, cx: &mut Context<Self>) {
        let value = self.value(id, cx);
        match id {
            START | DRAFT if !is_secondary => {}
            DRAFT => self.core.diff.commit_draft(),
            FIND => self.core.step_find(!is_shift),
            SHEET_DIR | SHEET_PROMPT => self.sheet_key("enter", false, cx),
            START | BEGIN_NAME | BEGIN_REPO | BEGIN_DIR => self.core.begin(),
            SEARCH => self.choose_found(cx),
            RENAME => self.finish_rename(&value),
            TEMPLATE => self.keep_this_template(cx),
            _ if is_shift => {}
            _ => {
                if let Some(name) = id.strip_prefix("answer:") {
                    self.core.answer(name, &value);
                } else if id.starts_with("to:") {
                    self.send_message(cx);
                } else if let Some(task) = id.strip_prefix("start:") {
                    self.start_task(task, cx);
                }
            }
        }
    }

    // ── what the fields and buttons do ──────────────────────────────────

    /// Send what is written below the chat.
    pub(crate) fn send_message(&mut self, cx: &App) {
        let Some(place) = self.core.subject() else { return };
        let draft = draft_to(&place);
        let said = self.value(&draft, cx);
        let crew = self.core.store.crew(&place);
        let to = smoothflow_desktop::pages::addressee(&crew, self.ui.to.get(&draft).map(String::as_str)).map(|a| a.name.clone());
        let on = self.ui.on.get(&draft).cloned();
        self.core.say(&place, to.as_deref(), on.as_deref(), &said);
    }

    pub(crate) fn start_task(&mut self, task: &str, cx: &App) {
        if self.core.pearl.as_ref().is_some_and(|o| o.pearl.id == task) {
            let draft = smoothflow_desktop::app_core::draft_start(task);
            let on = self.ui.on.get(&draft).cloned();
            self.core.start_pearl(on.as_deref(), &self.value(&draft, cx));
            return;
        }
        let place = self.core.subject().and_then(|p| match p {
            // On an agent's page the tasks are its project's.
            Place::Agent(name) => {
                let b = self.core.store.board.as_ref()?;
                let job = b.job_of(b.known(&name)?);
                Some(Place::Project {
                    root: job.root?,
                    id: job.project?.id,
                })
            }
            p @ Place::Project { .. } => Some(p),
        });
        let Some(place) = place else { return };
        let draft = smoothflow_desktop::app_core::draft_start(task);
        let said = self.value(&draft, cx);
        let on = self.ui.on.get(&draft).cloned();
        self.core.start_task(&place, task, on.as_deref(), &said);
    }

    pub(crate) fn choose_found(&mut self, cx: &mut Context<Self>) {
        let target = self.core.search.as_ref().and_then(|s| s.chosen()).map(|i| i.target.clone());
        if let Some(target) = target {
            let fetches = self.core.choose(&target);
            self.fetch(fetches, cx);
        }
    }

    pub(crate) fn step_search(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.core.sheet.is_some() {
            self.sheet_key(if by < 0 { "up" } else { "down" }, false, cx);
            return;
        }
        if let Some(s) = &mut self.core.search {
            s.step(by);
            self.ui.found.scroll_to_item(s.index);
            cx.notify();
        }
    }

    /// Escape in a field that belongs to something that can be closed.
    pub(crate) fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.sheet.is_some() {
            self.sheet_key("escape", false, cx);
        } else if self.core.search.is_some() || self.ui.renaming.is_some() {
            self.core.search = None;
            self.ui.renaming = None;
        } else if self.core.pearl.is_some() {
            self.core.pearl = None;
        } else if self.core.center == CenterTab::Diff && self.core.diff.draft.is_some() {
            self.core.diff.draft = None;
        } else {
            self.stop_finding(window, cx);
        }
        self.changed(cx);
    }

    /// The space of the Pearls page. Flying out from the middle is for the
    /// first look, not for every visit.
    pub(crate) fn pearls_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<PearlsView> {
        let is_first = !std::mem::replace(&mut self.has_seen_pearls, true);
        if let Some(view) = &self.pearls {
            return view.clone();
        }
        let ws = cx.entity().downgrade();
        let view = cx.new(|cx| PearlsView::new(ws, is_first, window, cx));
        self.pearls = Some(view.clone());
        // The page is drawn after the keyboard was given away.
        let focus = view.read(cx).focus.clone();
        cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        view
    }

    pub(crate) fn leave_pearls(&mut self, cx: &mut Context<Self>) {
        self.core.leave_page();
        self.changed(cx);
    }

    pub(crate) fn ask_rename(&mut self, what: Rename) {
        self.drop_fields(RENAME);
        self.ui.renaming = Some(what);
    }

    pub(crate) fn finish_rename(&mut self, name: &str) {
        match self.ui.renaming.take() {
            Some(Rename::Project(place)) => self.core.rename_project(&place, name),
            Some(Rename::Session(id)) => self.core.rename_session(&id, name),
            None => {}
        }
    }

    /// The team that is being chosen: on the Start page, or a project's.
    pub(crate) fn change_team(&mut self, change: impl FnOnce(&mut Team, &smooth_flow_client::team::Teams)) {
        let root = match &self.ui.team {
            Some((Place::Project { root, .. }, _)) if self.core.page.is_none() => Some(root.clone()),
            _ => self.first_repo(),
        };
        let Some(Ok(teams)) = self.core.store.teams.get(&root).cloned() else { return };
        if self.core.page == Some(Page::New) {
            let usual = self.usual();
            change(self.core.form.team.get_or_insert_with(|| Team::alone(&usual)), &teams);
        } else if let Some((_, team)) = &mut self.ui.team {
            change(team, &teams);
        }
    }

    pub(crate) fn usual(&self) -> String {
        let b = self.core.store.board.as_ref();
        b.and_then(|b| b.usual.clone().or_else(|| b.harnesses.first().cloned()))
            .unwrap_or_else(|| "claude".into())
    }

    pub(crate) fn first_repo(&self) -> Option<String> {
        Some(self.core.store.board.as_ref()?.repos.first()?.root.clone())
    }

    /// The folder the agents start in. Trust was for the one before.
    pub(crate) fn set_folder(&mut self, is_start: bool, dir: &str) {
        if is_start {
            self.core.form.set_dir(dir);
        } else if let Some((_, team)) = &mut self.ui.team {
            let dir = Some(dir.trim().to_string()).filter(|d| !d.is_empty());
            if team.dir != dir {
                team.dir = dir;
                team.trust = None;
            }
        }
    }

    pub(crate) fn stop_team_edit(&mut self) {
        self.ui.team = None;
        self.drop_fields("seat:");
        self.drop_fields(TEAM_DIR);
    }

    /// Ask once which models and templates there are, while they are on screen.
    pub(crate) fn want_teams(&mut self, root: Option<&str>) {
        if self.ui.asked_teams.insert(root.map(str::to_string)) {
            self.core.read_teams(root);
        }
    }

    pub(crate) fn keep_this_template(&mut self, cx: &App) {
        let name = self.value(TEMPLATE, cx);
        let Some(Place::Project { root, .. }) = self.core.subject() else { return };
        let team = self.ui.team.as_ref().map(|(_, t)| t.clone()).or_else(|| self.shown_team());
        if let Some(team) = team.filter(|_| !name.trim().is_empty()) {
            self.core.keep_template(&root, &name, &team);
        }
    }

    /// Ask the desktop for a folder.
    pub(crate) fn pick_folder(&self, cx: &Context<Self>, then: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static) {
        let asked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            this.update(cx, |ws, cx| {
                match answer {
                    Ok(Ok(Some(paths))) => {
                        if let Some(p) = paths.first() {
                            then(ws, p.to_string_lossy().into_owned(), cx);
                        }
                    }
                    Ok(Err(why)) => ws.core.store.tell(&format!("The desktop has no folder dialog: {why}"), true, Instant::now()),
                    Ok(Ok(None)) | Err(_) => {}
                }
                ws.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    // ── the sheet and dialogs ───────────────────────────────────────────

    pub(crate) fn run_effects(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        let fetches = self.core.run_effects(effects);
        self.fetch(fetches, cx);
        self.changed(cx);
    }

    /// Ask before reverting a hunk (its Revert button).
    pub(crate) fn ask_revert(&mut self, ask: smoothflow_desktop::diff::RevertAsk) {
        self.core.ask_revert(ask);
    }

    /// A dialog button.
    pub(crate) fn confirm(&mut self, c: Confirmed, cx: &mut Context<Self>) {
        self.core.confirm(c);
        self.changed(cx);
    }

    /// Close Out a fleet row's session (middle-click): asks first, like
    /// the `closeOut` action.
    pub(crate) fn close_out(&mut self, id: &str, cx: &mut Context<Self>) {
        self.core.close_out(id);
        self.changed(cx);
    }

    pub(crate) fn dont_ask_again(&mut self, cx: &mut Context<Self>) {
        self.core.dont_ask_again();
        self.changed(cx);
    }
}

/// Replace a file at once, so that a crash leaves the old one.
fn write_file(path: &std::path::Path, text: &str) {
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let half = path.with_extension("json.new");
    let done = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&half, text))
        .and_then(|()| std::fs::rename(&half, path));
    if let Err(why) = done {
        eprintln!("smoothflow: could not write {}: {why}", path.display());
    }
}

/// The user's keymap: `~/.smooth/smoothflow/keybindings.toml` over the
/// platform defaults (spec §9). Problems are printed, never fatal.
pub fn load_keymap(smooth_dir: &std::path::Path) -> Keymap {
    let path = smooth_dir.join("smoothflow/keybindings.toml");
    let map = std::fs::read_to_string(&path).map_or_else(|_| Keymap::defaults(Platform::current()), |t| Keymap::parse(&t, Platform::current()));
    for p in &map.problems {
        eprintln!("smoothflow: {}: {p}", path.display());
    }
    for (chord, actions) in map.conflicts() {
        let names: Vec<&str> = actions.iter().map(|a| a.name()).collect();
        eprintln!("smoothflow: {} is bound to {} — the first wins", chord.wire(), names.join(", "));
    }
    map
}
