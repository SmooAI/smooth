//! The pages that have the center instead of terminals: the overview, Start and
//! a folder. The Mac's `Board/BoardPages.swift`, `StartPage.swift` and
//! `FolderPage.swift`.

use std::collections::HashSet;
use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::*;
use smooth_flow_client::board::{harness_title, Agent, Folder, Project, CLOSED_LISTED};
use smooth_flow_client::directory::abbreviate;
use smooth_flow_client::keymap::Action;
use smooth_flow_client::palette::Glyph;
use smooth_flow_client::story::{FolderBrief, FolderFile};

use smoothflow_desktop::app_core::unix_now;
use smoothflow_desktop::board_store::START;
use smoothflow_desktop::pages::{self, Page, SpotKind};

use crate::panel::link;
use crate::pearls_view::{waiting, PearlsView};
use crate::sidebar::eid;
use crate::team_view::{trust_toggle, FolderField, TRUST_WARNING};
use crate::ui::{self, *};
use crate::workspace::{Workspace, BEGIN_NAME, BEGIN_REPO};

const PAGE_MAX: f32 = 920.0;
const FORM_MAX: f32 = 760.0;
/// Files, agents and projects shown before "Show all".
const LISTED: usize = 6;
/// Far more than anybody reads here, and still quick to lay out.
const READ: usize = 200_000;
/// Ctrl/Cmd+Enter starts it.
const START_CHORD: &str = if cfg!(target_os = "macos") { "⌘↩" } else { "Ctrl+Enter" };

fn section(title: &str) -> Div {
    column(12.0).child(text(SECTION, t().ink, title.to_string()))
}

fn counted_section(title: &str, n: usize) -> Div {
    let head = row(8.0)
        .child(text(SECTION, t().ink, title.to_string()))
        .child(pill(CAPTION, t().muted, n.to_string()));
    column(12.0).child(head)
}

/// Cards beside each other, as many as there is room for.
fn cards(all: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(12.0))
        .children(all.into_iter().map(|el| div().flex().flex_1().min_w(px(270.0)).max_w(px(420.0)).child(el)))
}

fn wide_card(id: ElementId, asks: bool) -> Stateful<Div> {
    let p = t();
    let edge = if asks { p.amber_border } else { p.border };
    card()
        .id(id)
        .w_full()
        .border_color(c(edge))
        .cursor_pointer()
        .hover(move |s| s.bg(c(p.surface_elevated)).border_color(c(if asks { p.amber_border } else { p.border_strong })))
}

impl Workspace {
    pub(crate) fn page_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let Some(page) = self.page.clone() else { return div().into_any_element() };
        if page == Page::Pearls {
            return self.pearls_page(window, cx);
        }
        let base = column(0.0).size_full().bg(c(p.ground));
        if self.store.board.is_none() && page != Page::Settings {
            let why = self.store.problem.clone().unwrap_or_else(|| "Reading your projects…".into());
            return base
                .items_center()
                .justify_center()
                .p(px(32.0))
                .child(text(CALLOUT, p.muted, why))
                .into_any_element();
        }
        let (body, foot) = match &page {
            Page::Home => (self.home_page(window, cx), None),
            Page::New => (self.start_page(window, cx), Some(self.start_bar(cx))),
            Page::Folder(root) => (self.folder_page(root, cx), None),
            Page::Settings => (self.settings_page(cx), None),
            Page::Pearls => return div().into_any_element(),
        };
        let id = match &page {
            Page::Home => eid("page", "home"),
            Page::New => eid("page", "new"),
            Page::Folder(root) => eid("page", root),
            Page::Settings => eid("page", "settings"),
            Page::Pearls => eid("page", "pearls"),
        };
        let body = body.w_full().max_w(px(PAGE_MAX)).px(px(32.0)).py(px(28.0));
        base.child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(div().flex().justify_center().child(body)),
        )
        .children(foot)
        .into_any_element()
    }

    fn pearls_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = self.pearls_view(window, cx);
        if let Some(graph) = &self.store.graph {
            view.update(cx, |v, cx| v.place(graph, &self.store.asking_pearls(), cx));
        } else if let Some(why) = &self.store.graph_problem {
            return waiting(why.clone()).bg(c(t().ground)).into_any_element();
        }
        view.update(cx, PearlsView::follow_theme);
        // It draws itself again when it moves, not whenever an agent does something.
        AnyView::from(view).cached(StyleRefinement::default().size_full()).into_any_element()
    }

    // ── the overview ────────────────────────────────────────────────────

    fn home_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let asks = self.store.lists.asks.clone();
        let working = self
            .store
            .board
            .iter()
            .flat_map(|b| &b.agents)
            .filter(|a| a.is_live && a.is_working && !a.needs_you)
            .count();
        let about = if asks.is_empty() {
            "When an agent has a question, it shows up here."
        } else {
            "Everything else is running on its own."
        };
        let mut head = row(12.0).child(text(PAGE, p.ink, pages::home_title(asks.len())));
        if working > 0 {
            let s = if working == 1 { "" } else { "s" };
            head = head.child(pill(CAPTION, p.muted, format!("{working} agent{s} working")));
        }
        let mut all = column(24.0).child(column(4.0).child(head).child(text(CALLOUT, p.muted, about)));
        if !asks.is_empty() {
            let cards: Vec<AnyElement> = asks.iter().map(|j| self.question(j, true, window, cx)).collect();
            all = all.child(column(12.0).max_w(px(FORM_MAX)).children(cards));
        }

        let open: Vec<&Project> = self.store.lists.projects.iter().filter(|pr| !pr.card.is_done()).collect();
        let running: Vec<&Project> = open.iter().copied().filter(|pr| !pr.crew.is_empty()).collect();
        let (title, shown) = if running.is_empty() {
            ("Projects", open.into_iter().take(LISTED).collect::<Vec<_>>())
        } else {
            ("Projects in progress", running)
        };
        let mut s = if shown.is_empty() {
            section(title)
        } else {
            counted_section(title, shown.len())
        };
        if shown.is_empty() {
            s = s.child(text(CALLOUT, p.muted, "A project is a goal that agents plan, split up and work on together."));
        }
        let mut tiles: Vec<AnyElement> = shown.iter().map(|pr| self.project_card(pr, cx)).collect();
        tiles.push(self.start_card(cx));
        all = all.child(s.child(cards(tiles)));

        let closed: Vec<Agent> = self.store.lists.closed.iter().take(LISTED).cloned().collect();
        if !closed.is_empty() {
            all = all.child(section("Pick up where you left off").child(column(8.0).children(closed.iter().map(|a| self.agent_row(a, true, cx)))));
        }
        let done: Vec<&Project> = self.store.lists.projects.iter().filter(|pr| pr.card.is_done()).collect();
        if !done.is_empty() {
            let tiles: Vec<AnyElement> = done
                .iter()
                .map(|pr| {
                    let to = pr.place();
                    wide_card(eid("done", &pr.card.id), false)
                        .child(
                            row(8.0)
                                .items_start()
                                .child(glyph(Glyph::Done).mt(px(3.0)))
                                .child(text(CARD, p.ink, pr.title().to_string()).flex_1().min_w_0().line_clamp(2)),
                        )
                        .child(line(CAPTION, p.muted, format!("{} · {} · {} ago", pr.repo, pr.card.tasks_done(), pr.card.ago)))
                        .on_click(Self::on(cx, move |ws, _, _| ws.open(&to, None)))
                        .into_any_element()
                })
                .collect();
            all = all.child(counted_section("Finished this week", done.len()).child(cards(tiles)));
        }
        all
    }

    fn project_card(&self, pr: &Project, cx: &Context<Self>) -> AnyElement {
        let p = t();
        let asks = pr.needs_you();
        let to = pr.place();
        #[allow(clippy::cast_precision_loss, reason = "a count of tasks")]
        let part = if pr.card.total == 0 {
            0.0
        } else {
            pr.card.done as f32 / pr.card.total as f32
        };
        let bar = div()
            .h(px(4.0))
            .w_full()
            .rounded_full()
            .bg(c(p.selection))
            .child(div().h_full().w(relative(part)).rounded_full().bg(c(if asks { p.amber } else { p.online })));
        wide_card(eid("project-card", &pr.card.id), asks)
            .min_h(px(122.0))
            .child(
                row(8.0)
                    .items_start()
                    .child(glyph(Glyph::of(asks, pr.is_working())).mt(px(3.0)))
                    .child(text(CARD, p.ink, pr.title().to_string()).flex_1().min_w_0().line_clamp(2))
                    .child(pill(MICRO, p.muted, pr.repo.clone())),
            )
            .child(bar)
            .child(text(CAPTION, p.muted, pr.card.tasks_done()))
            .child(div().flex_1())
            .child(text(CAPTION, p.faint, pages::project_card_line(pr)).line_clamp(2))
            .on_click(Self::on(cx, move |ws, _, _| ws.open(&to, None)))
            .into_any_element()
    }

    fn start_card(&self, cx: &Context<Self>) -> AnyElement {
        let p = t();
        card()
            .id("start-card")
            .w_full()
            .min_h(px(122.0))
            .border_dashed()
            .border_color(c(p.border_strong))
            .bg(c(p.panel_ground))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.surface)).border_color(c(p.border_focused)))
            .child(
                div()
                    .size(px(22.0))
                    .rounded(px(6.0))
                    .bg(c(p.surface_elevated))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ui::icon(IconName::Plus, 12.0, p.ink)),
            )
            .child(text(CARD, p.ink, "Start something new"))
            .child(text(CAPTION, p.muted, "Say what you want. An agent gets going right away."))
            .on_click(Self::on(cx, |ws, _, cx| ws.act(Action::NewProject, cx)))
            .into_any_element()
    }

    fn agent_row(&self, a: &Agent, with_folder: bool, cx: &Context<Self>) -> AnyElement {
        let p = t();
        let folder = a
            .root
            .as_deref()
            .filter(|_| with_folder)
            .and_then(|r| Path::new(r).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let about: Vec<String> = folder.into_iter().chain([a.runs_on(), a.doing()]).filter(|s| !s.is_empty()).collect();
        let mut body = column(2.0).flex_1().child(line(CARD, p.ink, a.name.clone())).child(line(
            CAPTION,
            if a.is_live && a.needs_you { p.amber } else { p.muted },
            about.join(" · "),
        ));
        if !a.summary.is_empty() {
            body = body.child(line(CAPTION, p.faint, a.summary.clone()));
        }
        let open = a.name.clone();
        let mut el = card()
            .id(eid("agent-row", &a.name))
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .p(px(12.0))
            .w_full()
            .cursor_pointer()
            .hover(|s| s.bg(c(p.surface_elevated)).border_color(c(p.border_strong)))
            .child(glyph(if a.is_live { Glyph::of_agent(a) } else { Glyph::Quiet }))
            .child(body)
            .on_click(Self::on(cx, move |ws, _, _| ws.open_agent(&open)));
        if !a.is_live {
            // Its button is not a click on the row.
            el = el.child(
                div()
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.resume_button("page", &a.name, cx)),
            );
        }
        el.into_any_element()
    }

    // ── Start ───────────────────────────────────────────────────────────

    fn start_bar(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let is_busy = self.store.busy.contains(START);
        let label = match (is_busy, self.form.spot()) {
            (false, _) => "Start",
            (true, SpotKind::Clone) => "Cloning…",
            (true, _) => "Starting…",
        };
        let is_ready = !is_busy && self.form.start().is_ready();
        let new_in = self.store.board.as_ref().and_then(|b| b.new_in.clone());
        let (said, color) = match &self.form.problem {
            Some(why) => (why.clone(), p.danger),
            None => (self.form.plan(new_in.as_deref(), &self.home, START_CHORD), p.muted),
        };
        let go = medium(enabled(button("start-go", label, Kind::Main, cx), is_ready)).h(px(34.0)).px(px(18.0));
        let bar = row(12.0)
            .w_full()
            .max_w(px(PAGE_MAX))
            .px(px(32.0))
            .py(px(12.0))
            .child(go.flex_none().on_click(Self::on(cx, |ws, _, _| ws.begin())))
            .child(text(CALLOUT, color, said).flex_1().min_w_0().line_clamp(3));
        div()
            .flex_none()
            .flex()
            .justify_center()
            .bg(c(p.panel_ground))
            .border_t_1()
            .border_color(c(p.border))
            .child(bar)
    }

    fn start_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let first = self.first_repo();
        self.want_teams(first.as_deref());
        let label = |s: &str| text(Type(12.0, FontWeight::SEMIBOLD), p.ink, s.to_string());
        let said = self.area(START, "Describe it in your own words…", (5, 5), window, cx);
        let what = column(16.0)
            .child(
                column(6.0)
                    .child(label("What do you want to work on?"))
                    .child(text_field(&said, Some(112.0), window, cx)),
            )
            .child(self.start_place(window, cx));
        column(24.0)
            .child(column(6.0).child(text(PAGE, p.ink, "Start something new")).child(text(
                CALLOUT,
                p.muted,
                "Describe the idea. An agent gets to work right away, and splits it into tasks only if the job needs it.",
            )))
            .child(card().rounded(px(12.0)).max_w(px(FORM_MAX)).child(what))
            .child(card().rounded(px(12.0)).max_w(px(FORM_MAX)).child(self.start_people(window, cx)))
    }

    fn start_place(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let folders: Vec<Folder> = self.store.board.as_ref().map(|b| b.folders(&HashSet::new(), true)).unwrap_or_default();
        let spot = self.form.spot();
        let recent = folders.iter().take(3).map(|f| {
            let is_on = spot == SpotKind::Folder && self.form.dir() == f.root;
            let root = f.root.clone();
            let el = pill(CAPTION, if is_on { p.ink } else { p.muted }, f.name.clone())
                .id(eid("recent", &f.root))
                .bg(c(p.surface_elevated))
                .border_color(c(if is_on { p.border_focused } else { p.border }))
                .cursor_pointer()
                .hover(|s| s.border_color(c(p.border_focused)))
                .on_click(Self::on(cx, move |ws, _, _| ws.form.use_folder(&root)));
            hint(el, abbreviate(&f.root, &self.home))
        });
        let head = row(8.0).child(text(Type(12.0, FontWeight::SEMIBOLD), p.ink, "Where").flex_1()).children(recent);
        let picker = div()
            .flex()
            .child(row(2.0).p(px(2.0)).rounded(px(8.0)).bg(c(p.selection)).children(SpotKind::ALL.map(|kind| {
                let is_on = kind == spot;
                let el = text(LABEL, if is_on { p.ink } else { p.muted }, kind.title())
                    .id(eid("spot", kind.title()))
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .cursor_pointer();
                if is_on {
                    el.bg(c(p.surface)).shadow_xs()
                } else {
                    el.hover(|s| s.text_color(c(p.ink)))
                }
                .on_click(Self::on(cx, move |ws, _, _| ws.form.set_spot(kind)))
            })));
        let trust = self.form.trust();
        let set_trust = cx.listener(|ws: &mut Self, on: &bool, _, cx| {
            ws.form.set_trust(*on);
            ws.changed(cx);
        });
        let all = column(8.0).child(head).child(picker);
        match spot {
            SpotKind::Folder => {
                let f = FolderField {
                    hint: "Folder",
                    trust,
                    is_start: true,
                };
                all.child(self.folder_fields(&f, window, cx))
            }
            SpotKind::New => {
                let new_in = self.store.board.as_ref().and_then(|b| b.new_in.clone()).unwrap_or_else(|| "~/dev".into());
                let suggested = self.form.suggested();
                let hint = if suggested.is_empty() { "folder-name".to_string() } else { suggested };
                let name = self.form.name.clone();
                let field = self.line(BEGIN_NAME, &hint, &name, window, cx);
                all.child(
                    row(6.0)
                        .child(
                            text(CALLOUT, p.muted, format!("{}/", abbreviate(&new_in, &self.home)))
                                .font_family(mono_family())
                                .flex_none(),
                        )
                        .child(line_field(&field, true, window, cx).flex_1()),
                )
                .child(trust_toggle(
                    "trust-new",
                    "Trust this new folder",
                    "It is empty, so the agents have no reason to stop and ask.",
                    trust,
                    set_trust,
                ))
            }
            SpotKind::Clone => {
                let from = self.form.repository.clone();
                let field = self.line(BEGIN_REPO, "owner/repo or its address", &from, window, cx);
                all.child(line_field(&field, true, window, cx))
                    .child(trust_toggle("trust-clone", "Trust this repository", TRUST_WARNING, trust, set_trust))
            }
        }
    }

    fn start_people(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let team = self.form.team.clone();
        let usual = self.usual();
        let who = team.as_ref().map_or_else(|| format!("Auto · {}", harness_title(&usual)), |t| t.summary());
        let about = if team.as_ref().is_some_and(|t| !t.helpers.is_empty()) {
            "The leader gives helpers work when it needs them. Picking them here is your permission for that; a helper costs nothing until then."
        } else {
            "One agent. It asks you before it gets help."
        };
        let is_choosing = self.form.is_choosing;
        let mut head = row(12.0).child(
            column(4.0)
                .flex_1()
                .child(
                    row(8.0)
                        .child(text(Type(12.0, FontWeight::SEMIBOLD), p.ink, "Who works on it").flex_none())
                        .child(pill(CAPTION, p.ink, who).bg(c(p.surface_elevated)).min_w_0().truncate()),
                )
                .child(text(CALLOUT, p.muted, about)),
        );
        if team.is_some() {
            head = head.child(
                medium(button("use-auto", "Use Auto", Kind::Other, cx))
                    .flex_none()
                    .on_click(Self::on(cx, |ws, _, _| {
                        ws.drop_fields("seat:");
                        ws.form.team = None;
                    })),
            );
        }
        let change = button("change-who", if is_choosing { "Close" } else { "Change…" }, Kind::Other, cx);
        let all = column(16.0).child(head.child(medium(change).flex_none().on_click(Self::on(cx, |ws, _, _| {
            ws.form.is_choosing = !ws.form.is_choosing;
        }))));
        if !is_choosing {
            return all;
        }
        match self.store.teams.get(&self.first_repo()).cloned() {
            Some(Ok(teams)) => {
                let grid = self.template_grid(&teams, team.as_ref(), cx);
                let team = team.unwrap_or_else(|| smooth_flow_client::team::Team::alone(&usual));
                all.child(grid).child(self.team_fields(&team, &teams, window, cx).max_w(px(500.0)))
            }
            Some(Err(why)) => all.child(text(CALLOUT, p.danger, why)),
            None => all.child(text(CALLOUT, p.muted, "Asking which models there are…")),
        }
    }

    // ── a folder ────────────────────────────────────────────────────────

    fn folder_page(&mut self, root: &str, cx: &mut Context<Self>) -> Div {
        let p = t();
        let brief = self.store.folders.get(root).cloned();
        let folder = self
            .store
            .board
            .as_ref()
            .and_then(|b| b.folders(&HashSet::new(), true).into_iter().find(|f| f.root == root));
        let name = folder.as_ref().map(|f| f.name.clone()).unwrap_or_else(|| {
            Path::new(root)
                .file_name()
                .map_or_else(|| root.to_string(), |n| n.to_string_lossy().into_owned())
        });
        let (shell, start) = (root.to_string(), root.to_string());
        let head = row(12.0)
            .child(line(PAGE, p.ink, name).flex_1())
            .child(
                medium(button("folder-shell", "Open a terminal here", Kind::Other, cx))
                    .flex_none()
                    .on_click(Self::on(cx, move |ws, _, _| ws.open_shell(&shell))),
            )
            .child(
                medium(button("folder-start", "Start an agent here", Kind::Main, cx))
                    .flex_none()
                    .on_click(Self::on(cx, move |ws, _, _| ws.show_new(Some(&start)))),
            );
        let about = brief.as_ref().map(|b| b.about.clone()).filter(|a| !a.is_empty());
        let mut all = column(24.0).child(
            column(8.0)
                .child(head)
                .children(about.map(|a| text(CALLOUT, p.muted, a)))
                .child(self.folder_chips(root, brief.as_ref())),
        );
        if let Some(s) = brief.as_ref().and_then(|b| b.stands.as_ref()) {
            let mut el = card().child(prose("stands", &s.text, BODY, p.ink));
            if let Some(next) = s.next.as_ref().filter(|n| !n.is_empty()) {
                el = el.child(column(2.0).child(text(LABEL, p.muted, "Next")).child(prose("stands-next", next, BODY, p.ink)));
            }
            all = all.child(section("Where things stand").child(el.max_w(px(FORM_MAX)).child(text(CAPTION, p.faint, s.source()))));
        }
        if let Some(agents) = folder.as_ref().map(|f| &f.agents).filter(|a| !a.is_empty()) {
            all = all.child(section("Agents").child(column(8.0).children(agents.iter().map(|a| self.agent_row(a, false, cx)))));
        }
        let closed: Vec<Agent> = self
            .store
            .board
            .iter()
            .flat_map(|b| b.closed_agents(&HashSet::new()))
            .filter(|a| a.root.as_deref() == Some(root))
            .collect();
        if !closed.is_empty() {
            let shown = self.listed("closed", root, closed.len(), CLOSED_LISTED);
            let mut s = section("Closed agents").child(column(8.0).children(closed.iter().take(shown).map(|a| self.agent_row(a, false, cx))));
            if shown < closed.len() {
                s = s.child(self.show_all("closed", root, format!("Show all {} closed agents", closed.len()), cx));
            }
            all = all.child(s);
        }
        if let Some(files) = brief.as_ref().map(|b| &b.files).filter(|f| !f.is_empty()) {
            all = all.child(section("Files").child(self.folder_files(root, files, cx)));
        }
        let opened = None;
        let goals: Vec<Project> = folder.iter().flat_map(|f| f.listed_goals(unix_now(), opened)).cloned().collect();
        if !goals.is_empty() {
            let tiles: Vec<AnyElement> = goals
                .iter()
                .map(|pr| {
                    let to = pr.place();
                    wide_card(eid("goal", &pr.card.id), pr.needs_you())
                        .child(
                            row(8.0)
                                .items_start()
                                .child(glyph(Glyph::of(pr.needs_you(), pr.is_working())).mt(px(3.0)))
                                .child(text(CARD, p.ink, pr.title().to_string()).flex_1().min_w_0().line_clamp(2)),
                        )
                        .child(text(CAPTION, p.muted, pr.card.tasks_done()))
                        .on_click(Self::on(cx, move |ws, _, _| ws.open(&to, None)))
                        .into_any_element()
                })
                .collect();
            all = all.child(section("Projects").child(cards(tiles)));
        }
        if let Some(commits) = brief.as_ref().map(|b| &b.commits).filter(|c| !c.is_empty()) {
            let rows = commits.iter().enumerate().map(|(i, m)| {
                let el = column(2.0).px(px(16.0)).py(px(10.0));
                if i > 0 { el.border_t_1().border_color(c(p.border)) } else { el }
                    .child(line(BODY, p.ink, m.title.clone()))
                    .child(line(CAPTION, p.muted, m.source()))
            });
            all = all.child(section("Recent commits").child(card().p(px(0.0)).gap(px(0.0)).children(rows)));
        }
        if brief.is_none() {
            all = all.child(text(CALLOUT, p.muted, "Reading what is here…"));
        }
        all
    }

    fn listed(&self, what: &str, root: &str, n: usize, first: usize) -> usize {
        if self.ui.open.contains(&format!("all {what} {root}")) {
            n
        } else {
            first
        }
    }

    fn show_all(&self, what: &str, root: &str, label: String, cx: &Context<Self>) -> AnyElement {
        let key = format!("all {what} {root}");
        row(0.0)
            .child(link(eid("more", &key), LABEL, label).on_click(Self::on(cx, move |ws, _, _| {
                ws.ui.open.insert(key.clone());
            })))
            .into_any_element()
    }

    fn folder_chips(&self, root: &str, brief: Option<&FolderBrief>) -> Div {
        let p = t();
        let chip = |id: &'static str, name: IconName, said: String, url: Option<String>| {
            let is_link = url.is_some();
            let label = line(CAPTION, p.ink, said);
            let el = row(5.0)
                .id(id)
                .max_w(px(360.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded_full()
                .border_1()
                .border_color(c(p.border))
                .bg(c(p.surface))
                .child(ui::icon(name, 11.0, p.muted))
                .child(if is_link { label.underline() } else { label });
            match url {
                Some(url) => el
                    .cursor_pointer()
                    .hover(|s| s.border_color(c(p.border_strong)))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
                None => el,
            }
        };
        let dir = root.to_string();
        let folder = chip("chip-folder", IconName::Folder, abbreviate(root, &self.home), None)
            .underline()
            .cursor_pointer()
            .hover(|s| s.border_color(c(p.border_strong)))
            .on_click(move |_, _, cx| cx.open_with_system(Path::new(&dir)));
        let mut all = div().flex().flex_wrap().gap(px(8.0)).child(hint(folder, "Open it in the file manager"));
        let Some(b) = brief else { return all };
        if let Some(branch) = &b.branch {
            all = all.child(chip("chip-branch", IconName::GitBranch, branch.clone(), None));
        }
        if let Some(changes) = b.changes() {
            all = all.child(chip("chip-changes", IconName::Pencil, changes, None));
        }
        if let Some(pull) = &b.pull {
            let url = pull.site().map(str::to_string);
            all = all.child(hint(chip("chip-pull", IconName::GitPullRequest, pull.label(), url), pull.title.clone()));
        }
        if let Some((url, name)) = b.site() {
            all = all.child(hint(
                chip("chip-site", IconName::Link, name.to_string(), Some(url.to_string())),
                url.to_string(),
            ));
        }
        all
    }

    fn folder_files(&self, root: &str, files: &[FolderFile], cx: &Context<Self>) -> Div {
        let p = t();
        let shown = self.listed("files", root, files.len(), LISTED);
        let mut all = card().p(px(0.0)).gap(px(0.0)).overflow_hidden();
        for (i, f) in files.iter().take(shown).enumerate() {
            let whole = Path::new(root).join(&f.path);
            let is_open = f.is_markdown() && self.ui.file.as_deref() == Some(f.path.as_str());
            let mark = match f.path.rsplit('.').next().unwrap_or_default().to_lowercase().as_str() {
                "md" | "markdown" | "pdf" | "txt" => IconName::FileText,
                "html" | "htm" => IconName::Globe,
                "csv" | "tsv" | "xlsx" => IconName::Sheet,
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => IconName::Image,
                _ => IconName::File,
            };
            let el = row(12.0)
                .id(eid("folder-file", &f.path))
                .px(px(16.0))
                .py(px(10.0))
                .cursor_pointer()
                .hover(|s| s.bg(c(p.hover)))
                .child(ui::icon(mark, 15.0, p.muted))
                .child(
                    column(2.0)
                        .flex_1()
                        .child(line(BODY_STRONG, p.ink, f.title().to_string()))
                        .child(line(CAPTION, p.muted, f.source())),
                );
            let el = if i > 0 { el.border_t_1().border_color(c(p.border)) } else { el };
            let (dir, path, is_markdown, file) = (root.to_string(), f.path.clone(), f.is_markdown(), whole.clone());
            let el = hint(el, f.path.clone()).on_click(Self::on(cx, move |ws, _, cx| {
                if !is_markdown {
                    cx.open_with_system(&file);
                } else if ws.ui.file.as_deref() == Some(path.as_str()) {
                    ws.ui.file = None;
                } else {
                    ws.read_file(&dir, &path);
                    ws.ui.file = Some(path.clone());
                }
            }));
            all = all.child(el.context_menu(move |menu, _, _| {
                let (open, show) = (whole.clone(), whole.clone());
                menu.item(PopupMenuItem::new("Open").on_click(move |_, _, cx| cx.open_with_system(&open)))
                    .item(PopupMenuItem::new("Show in folder").on_click(move |_, _, cx| cx.reveal_path(&show)))
            }));
            if is_open {
                let body = match self.store.files.get(&f.path) {
                    None => text(CALLOUT, p.muted, "Reading…"),
                    Some(Err(why)) => text(CALLOUT, p.danger, why.clone()),
                    Some(Ok(said)) => {
                        let end = said.char_indices().nth(READ).map_or(said.len(), |(i, _)| i);
                        prose(eid("file-body", &f.path), &said[..end], BODY, p.ink)
                    }
                };
                all = all.child(body.px(px(43.0)).py(px(12.0)));
            }
        }
        if shown < files.len() {
            let more = self.show_all("files", root, format!("Show all {} files", files.len()), cx);
            all = all.child(div().px(px(16.0)).py(px(10.0)).border_t_1().border_color(c(p.border)).child(more));
        }
        all
    }
}
