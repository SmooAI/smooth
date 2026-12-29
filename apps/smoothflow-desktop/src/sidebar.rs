//! The sidebar: Start, the overview and Search, then everything that is being
//! worked on as one list, newest first, and the sessions below it. The Mac's
//! `Board/BoardSidebar.swift`.

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_kit::*;
use smooth_flow_client::attention::Attention;
use smooth_flow_client::board::{Agent, Place, Project, Work};
use smooth_flow_client::directory::abbreviate;
use smooth_flow_client::keymap::Action;
use smooth_flow_client::palette::Glyph;
use smooth_flow_client::{fleet, title, SessionState};

use smoothflow_desktop::app_core::{unix_now, Connection, Shown};
use smoothflow_desktop::board_store::resume_draft;
use smoothflow_desktop::pages::{self, Page};

use crate::ui::{self, *};
use crate::workspace::{Rename, Workspace};

pub const SIDEBAR_WIDTH: f32 = 270.0;

const EARLIER: &str = "earlier";
const ENDED: &str = "ended";

/// A row of a menu that does something to the window.
pub fn menu_item(
    ws: &WeakEntity<Workspace>,
    label: impl Into<SharedString>,
    does: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> PopupMenuItem {
    let ws = ws.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        ws.update(cx, |ws, cx| {
            does(ws, window, cx);
            ws.changed(cx);
        })
        .ok();
    })
}

/// One row: the selected one is marked, and one that needs somebody has a bar
/// at its left.
fn side_row(id: impl Into<ElementId>, is_on: bool, asks: bool) -> Stateful<Div> {
    let p = t();
    let r = row(8.0)
        .id(id)
        .relative()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .border_1()
        .cursor_pointer();
    let r = if is_on {
        r.bg(c(p.selection)).border_color(c(p.border))
    } else {
        r.border_color(Hsla::transparent_black()).hover(|s| s.bg(c(p.hover)))
    };
    if asks && !is_on {
        r.child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(7.0))
                .bottom(px(7.0))
                .w(px(2.5))
                .rounded_full()
                .bg(c(p.amber)),
        )
    } else {
        r
    }
}

fn title_type(is_on: bool) -> Type {
    if is_on {
        Type(13.0, FontWeight::SEMIBOLD)
    } else {
        BODY_STRONG
    }
}

/// What belongs to the row above it.
fn nested() -> Div {
    column(2.0).ml(px(15.0)).pl(px(7.0)).border_l_1().border_color(c(t().border))
}

/// What stands right in an agent's row.
enum Side {
    Text(String),
    Leads,
}

impl Workspace {
    pub(crate) fn sidebar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let list = column(2.0)
            .p(px(10.0))
            .child(self.start_rows(cx))
            .child(self.work_rows(cx))
            .child(self.session_rows(cx));
        column(0.0)
            .size_full()
            .bg(c(p.sidebar_ground))
            .border_r_1()
            .border_color(c(p.border))
            .child(div().id("sidebar-list").flex_1().min_h_0().overflow_y_scroll().child(list))
            .children(self.update_row(cx))
            .child(self.foot(cx))
            .into_any_element()
    }

    fn start_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = t();
        let asks = self.store.lists.asks.len();
        let start = button("side-start", "Start", Kind::Main, cx)
            .icon(ui::icon(IconName::Plus, 13.0, p.ink).text_color(solid(0x00ff_ffff)))
            .tooltip(with_chord("Start something new", &self.chord_hint(Action::NewProject)))
            .on_click(Self::on(cx, |ws, _, cx| ws.act(Action::NewProject, cx)));
        let home = side_row("side-home", self.shown() == Shown::Page(Page::Home), false)
            .child(ui::icon(IconName::House, 13.0, p.muted))
            .child(line(BODY_STRONG, p.ink, "Overview").flex_1())
            .children((asks > 0).then(|| needs_you_pill(asks)))
            .on_click(Self::on(cx, |ws, _, _| ws.show_page(Page::Home)));
        let pearls = side_row("side-pearls", self.shown() == Shown::Page(Page::Pearls), false)
            .child(ui::icon(IconName::Orbit, 13.0, p.muted))
            .child(line(BODY_STRONG, p.ink, "Pearls").flex_1())
            .child(text(MICRO, p.faint, self.chord_hint(Action::Pearls)))
            .on_click(Self::on(cx, |ws, _, cx| ws.act(Action::Pearls, cx)));
        let search = side_row("side-search", false, false)
            .child(ui::icon(IconName::Search, 13.0, p.muted))
            .child(line(BODY_STRONG, p.ink, "Search").flex_1())
            .child(text(MICRO, p.faint, self.chord_hint(Action::CommandPalette)))
            .on_click(Self::on(cx, |ws, _, cx| ws.act(Action::CommandPalette, cx)));
        column(2.0)
            .child(medium(start).w_full())
            .child(div().h(px(6.0)))
            .child(home)
            .child(search)
            .child(pearls)
    }

    // ── projects and agents ─────────────────────────────────────────────

    fn work_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = t();
        let mut all = column(4.0).pt(px(14.0)).child(heading("Projects").px(px(10.0)).pb(px(2.0)));
        for w in &self.store.lists.work {
            all = match w {
                Work::Project(project) => all.child(self.project_row(project, cx)),
                Work::Agent { who, folder, helpers } => {
                    let side = if who.is_live { folder.clone().unwrap_or_default() } else { who.ago.clone() };
                    let below: Vec<AnyElement> = helpers.iter().map(|h| self.agent_rows(h, Side::Text(h.ago.clone()), None, cx)).collect();
                    let below = (!below.is_empty()).then(|| nested().children(below));
                    all.child(self.agent_rows(who, Side::Text(side), below, cx))
                }
                Work::Folder(f) => {
                    let root = f.root.clone();
                    let is_on = self.shown() == Shown::Page(Page::Folder(root.clone()));
                    let r = side_row(eid("folder", &root), is_on, false)
                        .child(ui::icon(IconName::Folder, 13.0, p.muted))
                        .child(line(CALLOUT, if is_on { p.ink } else { p.muted }, f.name.clone()).flex_1())
                        .child(text(MICRO, p.faint, f.last_active(unix_now())));
                    let r = hint(r, abbreviate(&f.root, &self.home));
                    all.child(r.on_click(Self::on(cx, move |ws, _, _| ws.show_page(Page::Folder(root.clone())))))
                }
            };
        }
        if let Some(why) = &self.store.problem {
            all = all.child(text(CAPTION, p.muted, why.clone()).px(px(10.0)));
        } else if self.store.board.is_none() {
            all = all.child(text(CAPTION, p.muted, "Reading your projects…").px(px(10.0)));
        }
        let earlier = &self.store.lists.earlier;
        if !earlier.is_empty() {
            all = all.child(self.fold(EARLIER, &format!("Closed earlier · {}", earlier.len()), cx));
            if self.ui.open.contains(EARLIER) {
                all = all.children(earlier.iter().map(|a| self.agent_rows(a, Side::Text(a.ago.clone()), None, cx)));
            }
        }
        all
    }

    fn fold(&self, id: &'static str, label: &str, cx: &Context<Self>) -> Stateful<Div> {
        let p = t();
        let chevron = if self.ui.open.contains(id) {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        side_row(id, false, false)
            .child(ui::icon(chevron, 11.0, p.faint))
            .child(text(CAPTION, p.faint, label.to_string()))
            .on_click(Self::on(cx, move |ws, _, _| {
                if !ws.ui.open.remove(id) {
                    ws.ui.open.insert(id.into());
                }
            }))
    }

    fn project_row(&self, project: &Project, cx: &mut Context<Self>) -> Div {
        let p = t();
        let place = project.place();
        let is_on = self.shown() == Shown::Team(place.clone());
        let asks = project.needs_you();
        let id = project.card.id.clone();
        let ws = cx.entity().downgrade();
        let (open, rename) = (place.clone(), place);
        let mark = if project.card.is_done() {
            Glyph::Done
        } else {
            Glyph::of(asks, project.is_working())
        };
        let mut r = side_row(eid("project", &id), is_on, asks)
            .items_start()
            .child(glyph(mark).mt(px(3.0)))
            .child(text(title_type(is_on), p.ink, project.title().to_string()).flex_1().min_w_0().line_clamp(2));
        if project.crew.len() > 1 {
            r = r.child(pill(MICRO, p.muted, project.crew.len().to_string()));
        }
        let r = hint(r, format!("{} · {id}", project.title()))
            .on_click(Self::on(cx, move |ws, _, _| ws.open(&open, None)))
            .context_menu(move |menu, _, _| {
                let what = Rename::Project(rename.clone());
                menu.item(menu_item(&ws, "Rename…", move |ws, _, _| ws.ask_rename(what.clone())))
            });
        let lead = project.lead();
        let crew: Vec<AnyElement> = project
            .crew
            .iter()
            .map(|a| {
                let side = if lead == Some(a.name.as_str()) {
                    Side::Leads
                } else {
                    Side::Text(a.ago.clone())
                };
                self.agent_rows(a, side, None, cx)
            })
            .collect();
        let has_crew = !crew.is_empty();
        column(2.0).child(r).children(has_crew.then(|| nested().children(crew)))
    }

    /// An agent, with the terminals opened beside it and `below` under it.
    fn agent_rows(&self, a: &Agent, side: Side, below: Option<Div>, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let is_on = self.shown_child().is_none() && self.shown() == Shown::Agent(a.name.clone());
        let name = a.name.clone();
        let mark = if a.is_live { Glyph::of_agent(a) } else { Glyph::Quiet };
        let side = if a.is_live && a.needs_you {
            text(MICRO_STRONG, p.amber, "asks you")
        } else {
            match side {
                Side::Leads => text(MICRO, p.faint, "leads"),
                Side::Text(s) => line(MICRO, p.faint, s).max_w(px(90.0)),
            }
        };
        let mut about = vec![a.runs_on()];
        if !a.is_live {
            about.push(a.doing());
        }
        if !a.summary.is_empty() {
            about.push(a.summary.clone());
        }
        let r = side_row(eid("agent", &name), is_on, a.is_live && a.needs_you)
            .flex_1()
            .child(glyph(mark))
            .child(
                column(0.0)
                    .flex_1()
                    .child(line(
                        Type(12.5, if is_on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }),
                        if a.is_live { p.ink } else { p.muted },
                        name.clone(),
                    ))
                    .child(line(MICRO, p.faint, a.runs_on())),
            )
            .child(side.flex_none());
        let open = name.clone();
        let r = hint(r, about.join(" · ")).on_click(Self::on(cx, move |ws, _, _| ws.open_agent(&open)));
        let mut line = row(4.0).child(r);
        if !a.is_live {
            line = line.child(self.resume_button("side", &name, cx));
        }
        let children = self.below.get(&name).cloned().unwrap_or_default();
        let has_children = !children.is_empty();
        column(2.0)
            .child(line)
            .children(has_children.then(|| nested().children(children.iter().map(|id| self.session_row(id, cx)))))
            .children(below)
            .into_any_element()
    }

    pub(crate) fn resume_button(&self, at: &str, name: &str, cx: &Context<Self>) -> AnyElement {
        let is_busy = self.store.busy.contains(&resume_draft(name));
        let n = name.to_string();
        let b = button(eid(at, &format!("resume {name}")), if is_busy { "Opening…" } else { "Resume" }, Kind::Other, cx);
        small(enabled(b, !is_busy))
            .on_click(Self::on(cx, move |ws, _, _| ws.resume(&n)))
            .into_any_element()
    }

    // ── sessions ────────────────────────────────────────────────────────

    fn session_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = t();
        let n = self.sessions.len();
        let ws = cx.entity().downgrade();
        let new = small(button("side-new", "New", Kind::Quiet, cx))
            .icon(ui::icon(IconName::Plus, 11.0, p.muted))
            .dropdown_menu(move |menu, _, _| {
                menu.item(menu_item(&ws, "New Shell", |ws, _, cx| ws.act(Action::NewShell, cx)))
                    .item(menu_item(&ws, "New Shell in Folder…", |ws, _, cx| {
                        ws.pick_folder(cx, |ws, dir, _| ws.open_shell(&dir));
                    }))
                    .item(menu_item(&ws, "New Session…", |ws, _, cx| ws.act(Action::NewSession, cx)))
            });
        let mut all = column(2.0)
            .pt(px(14.0))
            .child(row(6.0).pl(px(10.0)).child(heading(&format!("Sessions · {n}")).flex_1()).child(new));
        for (title, ids) in &self.fleet.groups {
            all = all.child(line(MICRO_STRONG, p.faint, title.to_uppercase()).px(px(10.0)).pt(px(6.0)));
            all = all.children(ids.iter().map(|id| self.session_row(id, cx)));
        }
        if !self.fleet.ended.is_empty() {
            all = all.child(self.fold(ENDED, &format!("Ended earlier · {}", self.fleet.ended.len()), cx));
            if self.ui.open.contains(ENDED) {
                all = all.children(self.fleet.ended.iter().map(|id| self.session_row(id, cx)));
            }
        }
        all
    }

    fn session_row(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let Some(s) = self.sessions.get(id) else { return div().into_any_element() };
        let now = unix_now();
        let note: Option<&Attention> = self.attention.get(id);
        let is_urgent = matches!(s.state, SessionState::NeedsYou | SessionState::Limited);
        let is_on = self.page.is_none() && self.surfaces.focused_session() == Some(id);
        let name = title::tab_title(s, &self.home);
        let reference = pages::reference(s);
        let mut head = row(8.0)
            .w_full()
            .child(glyph(pages::state_glyph(s.state, note)))
            .child(line(BODY_STRONG, if is_on || is_urgent { p.ink } else { p.muted }, name.clone()).flex_1())
            .child(text(
                if is_urgent { MICRO_STRONG } else { MICRO },
                if is_urgent { p.amber } else { p.faint },
                pages::state_label(s.state, note, now),
            ));
        if s.unread {
            head = head.child(div().size(px(6.5)).flex_none().rounded_full().bg(c(p.amber)));
        }
        let mut body = column(2.0).flex_1().child(head);
        let detail = note
            .and_then(|n| n.detail.as_deref())
            .and_then(|d| d.lines().next())
            .unwrap_or_default()
            .to_string();
        if is_on {
            let waited = pages::waited(note, now);
            if !reference.is_empty() || !waited.is_empty() {
                body = body.child(
                    row(8.0)
                        .pl(px(20.0))
                        .child(line(MICRO, p.faint, reference.clone()).font_family(mono_family()).flex_1())
                        .child(text(MICRO, p.faint, waited)),
                );
            }
            if !detail.is_empty() {
                body = body.child(line(MICRO, p.muted, detail.clone()).pl(px(20.0)));
            }
        }
        let said: Vec<String> = [name, reference, detail].into_iter().filter(|s| !s.is_empty()).collect();
        let is_live = s.is_live();
        let (open, middle, menu_id) = (id.to_string(), id.to_string(), id.to_string());
        let ws = cx.entity().downgrade();
        hint(side_row(eid("session", id), is_on, is_urgent), said.join(" · "))
            .child(body)
            .on_click(Self::on(cx, move |ws, _, _| ws.show_session(&open)))
            // Middle-click closes the row's session out, confirmation included.
            .on_mouse_down(MouseButton::Middle, cx.listener(move |ws, _: &MouseDownEvent, _, cx| ws.close_out(&middle, cx)))
            .context_menu(move |menu, _, _| {
                let id = || menu_id.clone();
                let (a, b, x, y, z) = (id(), id(), id(), id(), id());
                menu.item(menu_item(&ws, "Open", move |ws, _, _| ws.show_session(&a)))
                    .item(menu_item(&ws, "Rename…", move |ws, _, _| ws.ask_rename(Rename::Session(b.clone()))))
                    .item(
                        menu_item(&ws, "Kill & Resume", move |ws, _, cx| {
                            ws.show_session(&x);
                            ws.act(Action::KillResume, cx);
                        })
                        .disabled(!is_live),
                    )
                    .item(
                        menu_item(&ws, "Kill", move |ws, _, cx| {
                            ws.show_session(&y);
                            ws.act(Action::Kill, cx);
                        })
                        .disabled(!is_live),
                    )
                    .separator()
                    .item(menu_item(&ws, "Close Out…", move |ws, _, cx| ws.close_out(&z, cx)))
            })
            .into_any_element()
    }

    fn foot(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let (dot, said) = match &self.connection {
            Connection::Connected if self.machine.is_empty() => (p.online, "daemon connected".to_string()),
            Connection::Connected => (p.online, format!("daemon connected · {}", self.machine)),
            Connection::Connecting => (p.faint, "connecting…".to_string()),
            Connection::Offline(why) => (p.danger, format!("disconnected · {why}")),
        };
        let agents = self.store.board.as_ref().map_or(&[][..], |b| &b.agents);
        let gear = div()
            .id("side-settings")
            .size(px(26.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.hover)))
            .child(ui::icon(IconName::Settings, 14.0, p.muted));
        let gear = hint(gear, with_chord("Settings", &self.chord_hint(Action::Settings)));
        let state = column(3.0)
            .flex_1()
            .child(
                row(7.0)
                    .child(div().size(px(7.0)).flex_none().rounded_full().bg(c(dot)))
                    .child(line(MICRO, p.muted, said)),
            )
            .child(line(MICRO, p.faint, pages::running(fleet::counts(&self.ordered()), agents)));
        row(6.0)
            .pl(px(16.0))
            .pr(px(10.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(c(p.border))
            .child(state)
            .child(gear.on_click(Self::on(cx, |ws, _, cx| ws.act(Action::Settings, cx))))
    }

    /// The name of what is being renamed, and what is typed at first.
    pub(crate) fn renamed_now(&self, what: &Rename) -> String {
        match what {
            Rename::Project(place) => self.store.project(place).map(|p| p.title().to_string()).unwrap_or_default(),
            Rename::Session(id) => self.sessions.get(id).map(|s| title::tab_title(s, &self.home)).unwrap_or_default(),
        }
    }

    /// The project an agent works on, when it does.
    pub(crate) fn project_place(&self, name: &str) -> Option<Place> {
        let home = self.store.board.as_ref()?.home_of(name);
        matches!(home, Place::Project { .. }).then_some(home)
    }
}

/// "Search (Ctrl+K)"
pub fn with_chord(what: &str, chord: &str) -> String {
    if chord.is_empty() {
        what.to_string()
    } else {
        format!("{what} ({chord})")
    }
}

/// An element's id out of what it is and which one.
pub fn eid(what: &str, which: &str) -> ElementId {
    ElementId::Name(format!("{what} {which}").into())
}
