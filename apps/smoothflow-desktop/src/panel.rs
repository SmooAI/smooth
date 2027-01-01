//! The panel beside the terminals: what was said with an agent or about a
//! project, its tasks, team, documents and changes. The Mac's `Board/BoardPanel.swift` and
//! the parts of `Board/BoardParts.swift` a conversation is made of.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::*;
use smooth_flow_client::board::{Agent, Card, Job, Place, Project};
use smooth_flow_client::palette::Glyph;
use smooth_flow_client::story::{Doc, Line, Story, Task};
use smooth_flow_client::title;

use smoothflow_desktop::app_core::{draft_start, draft_to};
use smoothflow_desktop::board_store::{answer_draft, StoryKey};
use smoothflow_desktop::pages::{self, AgentStories, Page, PanelTab};

use crate::sidebar::{eid, menu_item};
use crate::ui::{self, *};
use crate::workspace::{Rename, What, Workspace, RENAME};

pub const PANEL_WIDTH: f32 = 340.0;

/// So many messages are laid out at first; the ones before are a click away.
const LISTED: usize = 120;

/// So close to the end counts as being there.
const NEAR_END: f32 = 24.0;

/// A name to click on inside a line of text.
pub fn link(id: impl Into<ElementId>, ty: Type, s: impl Into<SharedString>) -> Stateful<Div> {
    let p = t();
    line(ty, p.ink, s).underline().id(id).cursor_pointer().hover(|s| s.text_color(c(p.coral)))
}

fn none(s: impl Into<SharedString>) -> Div {
    text(CALLOUT, t().muted, s)
}

/// "SMOODEV-1: Fix it" is called "Fix it"; its number stands elsewhere.
pub fn work_name(title: &str) -> String {
    title::split_reference(title).1.to_string()
}

fn page(content: Div, id: &'static str) -> AnyElement {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(content.gap(px(12.0)).p(px(16.0)))
        .into_any_element()
}

/// A small card, amber when it asks for something.
fn block(asks: bool) -> Div {
    let p = t();
    let b = column(8.0).w_full().p(px(12.0)).rounded(px(8.0)).border_1();
    if asks {
        b.bg(c(p.surface).blend(c(p.amber_wash))).border_color(c(p.amber_border))
    } else {
        b.bg(c(p.surface)).border_color(c(p.border))
    }
}

/// What a story's log is made of: what it is about, and what was said.
pub struct Log {
    pub about: String,
    pub lines: Option<Vec<Line>>,
}

impl Workspace {
    pub(crate) fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let base = column(0.0).size_full().bg(c(p.panel_ground)).border_l_1().border_color(c(p.border));
        let gone = |s: String| div().flex_1().flex().items_center().justify_center().p(px(24.0)).child(none(s).text_center());
        let Some(place) = self.subject() else { return base.into_any_element() };
        let Some(board) = &self.store.board else {
            return base
                .child(gone(self.store.problem.clone().unwrap_or_else(|| "Reading your projects…".into())))
                .into_any_element();
        };
        let body = match &place {
            Place::Project { .. } => match self.store.project(&place).cloned() {
                Some(project) => self.project_panel(&project, window, cx),
                None => gone("This project finished more than a week ago, or is gone.".into()),
            },
            Place::Agent(name) => match board.known(name).map(|who| board.job_of(who)) {
                Some(job) => self.agent_panel(&job, window, cx),
                None => gone(format!("{name} isn't running.")),
            },
        };
        base.child(body).into_any_element()
    }

    fn story(&self, place: &Place, i: usize) -> Option<Story> {
        self.store.keys_of(place).get(i).and_then(|k: &StoryKey| self.store.stories.get(k)).cloned()
    }

    fn tabs(&self, tabs: &[PanelTab], shown: PanelTab, cx: &Context<Self>) -> Div {
        let p = t();
        if tabs.len() < 2 {
            return column(0.0).child(divider());
        }
        let all = tabs.iter().map(|tab| {
            let (tab, is_on) = (*tab, *tab == shown);
            let look = Type(12.5, if is_on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM });
            let el = text(look, if is_on { p.ink } else { p.muted }, tab.title())
                .id(eid("tab", tab.title()))
                .py(px(8.0))
                .border_b_2()
                .cursor_pointer()
                .hover(|s| s.text_color(c(p.ink)));
            if is_on {
                el.border_color(c(p.ink))
            } else {
                el.border_color(Hsla::transparent_black())
            }
            .on_click(Self::on(cx, move |ws, _, _| ws.save(|s| s.panel_tab = tab)))
        });
        column(0.0).flex_none().child(row(16.0).px(px(16.0)).children(all)).child(divider())
    }

    fn folder_link(&self, name: String, root: &str, cx: &Context<Self>) -> Stateful<Div> {
        let p = t();
        let to = root.to_string();
        let r = row(5.0)
            .id("panel-folder")
            .cursor_pointer()
            .child(ui::icon(IconName::Folder, 11.0, p.muted))
            .child(line(CAPTION, p.muted, name).underline())
            .on_click(Self::on(cx, move |ws, _, _| ws.show_page(Page::Folder(to.clone()))));
        hint(r, format!("Everything in {root}"))
    }

    // ── a project ───────────────────────────────────────────────────────

    fn project_panel(&mut self, project: &Project, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let place = project.place();
        let story = self.story(&place, 0);
        let all = pages::project_tabs(&project.card, story.as_ref());
        let (all, shown) = pages::choose(self.saved.panel_tab, all, story.is_none());
        let what = Rename::Project(place.clone());
        let name = if self.ui.renaming.as_ref() == Some(&what) {
            let now = self.renamed_now(&what);
            let field = self.line(RENAME, "Name of the project", &now, window, cx);
            div()
                .flex_1()
                .key_context("Rename")
                .child(line_field(&field, false, window, cx))
                .into_any_element()
        } else {
            let title = text(PANEL, p.ink, project.title().to_string())
                .id("panel-name")
                .flex_1()
                .min_w_0()
                .line_clamp(3)
                .cursor_text();
            hint(title, "Click to rename")
                .on_click(Self::on(cx, move |ws, _, _| ws.ask_rename(what.clone())))
                .into_any_element()
        };
        let head = column(4.0)
            .flex_none()
            .px(px(16.0))
            .pt(px(16.0))
            .pb(px(8.0))
            .child(
                row(8.0)
                    .items_start()
                    .child(glyph(Glyph::of(project.needs_you(), project.is_working())).mt(px(4.0)))
                    .child(name),
            )
            .child(self.folder_link(project.repo.clone(), &project.root, cx))
            .child(text(CAPTION, p.muted, pages::project_line(project)));
        let body = match shown {
            PanelTab::Chat | PanelTab::Messages => {
                let own = story.as_ref().and_then(|s| s.team.as_ref()).map(|team| team.lead.runs_on());
                self.chat(&place, &project.crew, own.as_deref(), "Tell a new leader how to go on", window, cx)
            }
            PanelTab::Tasks | PanelTab::Task => self.tasks_page(project, story.as_ref(), window, cx),
            PanelTab::Team => page(self.team_page(project, story.as_ref(), window, cx), "team-page"),
            PanelTab::Docs => self.docs_page(story.as_ref().map(|s| s.docs.clone()), cx),
            PanelTab::Changes => changes_page(story.as_ref()),
        };
        column(0.0).size_full().child(head).child(self.tabs(&all, shown, cx)).child(body)
    }

    // ── an agent ────────────────────────────────────────────────────────

    fn agent_panel(&mut self, job: &Job, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let who = &job.who;
        let place = Place::Agent(who.name.clone());
        let (own, work) = (self.story(&place, 0), self.story(&place, 1));
        let project = self.project_place(&who.name).and_then(|pl| self.store.project(&pl).cloned());
        let leads = project.filter(|pr| pr.lead() == Some(who.name.as_str()));
        let stories = AgentStories {
            own: own.as_ref(),
            work: work.as_ref(),
            has_work: job.about().is_some(),
        };
        let (all, shown) = self.agent_tabs(&who.name).unwrap_or_default();

        let mut about = row(4.0).child(text(
            CAPTION,
            if who.needs_you { p.amber } else { p.muted },
            format!(
                "{} · {}{}",
                who.runs_on(),
                who.doing(),
                match (&job.project, &leads) {
                    (None, _) => "",
                    (_, None) => " · on",
                    _ => " · leads",
                }
            ),
        ));
        if let (Some(card), Some(root)) = (&job.project, &job.root) {
            let to = Place::Project {
                root: root.clone(),
                id: card.id.clone(),
            };
            about = about.child(link("panel-project", CAPTION_STRONG, work_name(&card.title)).on_click(Self::on(cx, move |ws, _, _| ws.open(&to, None))));
        }
        let mut head = column(4.0).flex_none().px(px(16.0)).pt(px(16.0)).pb(px(8.0)).child(
            row(8.0)
                .child(glyph(if who.is_live { Glyph::of_agent(who) } else { Glyph::Quiet }))
                .child(line(PANEL, p.ink, who.name.clone())),
        );
        let repo = who.root.as_ref().and_then(|root| {
            let b = self.store.board.as_ref()?;
            b.repos.iter().find(|r| r.root == *root).map(|r| (r.project.clone(), r.root.clone()))
        });
        if let Some((name, root)) = repo {
            head = head.child(self.folder_link(name, &root, cx));
        }
        let body = match (shown, &leads) {
            (PanelTab::Chat | PanelTab::Messages, _) => self.chat(&place, std::slice::from_ref(who), None, "", window, cx),
            (PanelTab::Tasks, Some(project)) => self.tasks_page(project, work.as_ref(), window, cx),
            (PanelTab::Task | PanelTab::Tasks | PanelTab::Team, _) => task_page(job, work.as_ref(), own.as_ref().map_or(&[], |s| &s.tasks)),
            (PanelTab::Docs, _) => {
                let is_read = own.is_some() || work.is_some();
                self.docs_page(is_read.then(|| Story::docs_of(work.as_ref(), own.as_ref())), cx)
            }
            (PanelTab::Changes, _) => changes_page(stories.changes()),
        };
        column(0.0).size_full().child(head.child(about)).child(self.tabs(&all, shown, cx)).child(body)
    }

    // ── the chat ────────────────────────────────────────────────────────

    fn chat(&mut self, place: &Place, crew: &[Agent], own: Option<&str>, start: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let is_agent = matches!(place, Place::Agent(_));
        let log = self
            .part(What::Log)
            .map(|v| div().flex_1().min_h_0().child(v.cached(StyleRefinement::default().size_full())));
        let foot = div().flex_none().p(px(12.0));
        let foot = match crew.first() {
            Some(who) if is_agent && !who.is_live => foot.child(self.main_resume(&who.name, cx)),
            Some(who) if is_agent && self.talks_with().is_some() => foot.child(self.talk_composer(who, window, cx)),
            _ => foot.child(self.composer(&draft_to(place), crew, own, start, window, cx)),
        };
        column(0.0).flex_1().min_h_0().children(log).child(divider()).child(foot).into_any_element()
    }

    fn main_resume(&self, name: &str, cx: &Context<Self>) -> AnyElement {
        let is_busy = self.store.busy.contains(&smoothflow_desktop::board_store::resume_draft(name));
        let n = name.to_string();
        let b = button("panel-resume", if is_busy { "Opening…" } else { "Resume" }, Kind::Main, cx);
        medium(enabled(b, !is_busy))
            .on_click(Self::on(cx, move |ws, _, _| ws.resume(&n)))
            .into_any_element()
    }

    /// The conversation: a part of its own, so that typing below it leaves it.
    pub(crate) fn log_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(place) = self.subject() else { return div().into_any_element() };
        if let Some(agent) = self.talks_with() {
            return self.talk_view(&agent, cx);
        }
        let story = self.story(&place, 0);
        let asks: Vec<Job> = self
            .store
            .lists
            .asks
            .iter()
            .filter(|j| match &place {
                Place::Project { id, .. } => j.project.as_ref().is_some_and(|c| c.id == *id),
                Place::Agent(name) => j.who.name == *name,
            })
            .cloned()
            .collect();
        let is_agent = matches!(place, Place::Agent(_));
        let n = story.as_ref().map_or(0, |s| s.lines.len()) + asks.len();

        // Follow the end, unless somebody is reading further up.
        let (scroll, follows) = match &self.ui.log {
            Some((of, scroll, was)) if *of == place => {
                let is_at_end = f32::from(scroll.max_offset().y + scroll.offset().y) < NEAR_END;
                (scroll.clone(), *was == 0 || is_at_end)
            }
            _ => (ScrollHandle::new(), true),
        };
        self.ui.log = Some((place.clone(), scroll.clone(), n));
        if follows {
            scroll.scroll_to_bottom();
        }

        let mut extra: Vec<AnyElement> = Vec::new();
        if let (None, Some(why)) = (&story, &self.store.story_problem) {
            extra.push(none(why.clone()).into_any_element());
        }
        if is_agent {
            let summary = self.store.crew(&place).first().map(|a| a.summary.clone()).unwrap_or_default();
            if !summary.is_empty() {
                extra.push(none(summary).into_any_element());
            }
        }
        for ask in &asks {
            extra.push(self.question(ask, false, window, cx));
        }
        let log = Log {
            about: story.as_ref().filter(|_| !is_agent).map(|s| s.about.clone()).unwrap_or_default(),
            lines: story.map(|s| s.lines),
        };
        let fold = format!("log {}", draft_to(&place));
        let skipped = log.lines.as_ref().map_or(0, |l| l.len().saturating_sub(LISTED));
        let skipped = if self.ui.open.contains(&fold) { 0 } else { skipped };
        let mut all = column(12.0).p(px(16.0));
        if skipped > 0 {
            let b = button("log-more", format!("Show {skipped} earlier"), Kind::Quiet, cx);
            all = all.child(small(b).on_click(Self::on(cx, move |ws, _, _| {
                ws.ui.open.insert(fold.clone());
            })));
        }
        let all = story_lines(all, &log, skipped).children(extra);
        div()
            .id(eid("log", &draft_to(&place)))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .child(all)
            .into_any_element()
    }

    /// Somebody asks something, and here is where to answer. `is_listed`: on
    /// Home, where it says what it belongs to.
    pub(crate) fn question(&mut self, ask: &Job, is_listed: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let name = ask.who.name.clone();
        let whose = ask
            .project
            .as_ref()
            .filter(|_| is_listed)
            .map(|c| format!("{} · ", work_name(&c.title)))
            .unwrap_or_default();
        let mut all = column(10.0).flex_1().p(px(14.0)).child(row(8.0).child(glyph(Glyph::Ask)).child(line(
            Type(12.5, FontWeight::SEMIBOLD),
            p.amber,
            format!("{whose}{name} asks"),
        )));
        let open = |cx: &Context<Self>| {
            let n = name.clone();
            small(button(eid("open-ask", &name), format!("Open {name}"), Kind::Other, cx)).on_click(Self::on(cx, move |ws, _, _| ws.open_agent(&n)))
        };
        if let Some(q) = ask.who.question.clone().filter(|q| !q.trim().is_empty()) {
            let open = is_listed.then(|| open(cx));
            let id = answer_draft(&name);
            let is_busy = self.store.busy.contains(&id);
            let field = self.area(&id, "Your answer", (1, 8), window, cx);
            let is_ready = !is_busy && !self.value(&id, cx).trim().is_empty();
            let n = name.clone();
            let send = button(eid("answer", &name), if is_busy { "Sending…" } else { "Answer" }, Kind::Main, cx);
            all = all
                .child(prose(eid("ask", &name), &q, BODY, p.ink))
                .child(text_field(&field, None, window, cx))
                .child(
                    row(8.0)
                        .child(small(enabled(send, is_ready)).on_click(Self::on(cx, move |ws, _, cx| {
                            let said = ws.value(&answer_draft(&n), cx);
                            ws.answer(&n, &said);
                        })))
                        .children(open),
                );
        } else {
            let why = if ask.who.has_terminal {
                "It wants your permission to do something. Its terminal shows what."
            } else {
                "It wants your permission to do something. It runs in a window of its own; look there."
            };
            all = all.child(text(BODY, p.ink, why));
            if is_listed {
                all = all.child(row(8.0).child(open(cx)));
            }
        }
        div()
            .flex()
            .w_full()
            .overflow_hidden()
            .rounded(px(10.0))
            .border_1()
            .border_color(c(p.amber_border))
            .bg(c(p.surface).blend(c(p.amber_wash)))
            .child(div().w(px(3.0)).my(px(12.0)).ml(px(5.0)).flex_none().rounded(px(2.0)).bg(c(p.amber)))
            .child(all)
            .into_any_element()
    }

    /// Write to who is there, or start somebody. `own`: what the project's own
    /// leader runs on.
    pub(crate) fn composer(&mut self, draft: &str, crew: &[Agent], own: Option<&str>, start: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let to = pages::addressee(crew, self.ui.to.get(draft).map(String::as_str)).cloned();
        let hint = to.as_ref().map_or_else(|| start.to_string(), |a| format!("Message {}", a.name));
        let field = self.area(draft, &hint, (2, 8), window, cx);
        let is_busy = self.store.busy.contains(draft);
        let is_ready = !is_busy && !self.value(draft, cx).trim().is_empty();
        let label = match (&to, is_busy) {
            (Some(_), false) => "Send",
            (Some(_), true) => "Sending…",
            (None, false) => "Start an agent",
            (None, true) => "Starting…",
        };
        let id = draft.to_string();
        let go = small(enabled(button(eid("send", draft), label, Kind::Main, cx), is_ready)).on_click(Self::on(cx, move |ws, _, cx| {
            match id.strip_prefix("start:") {
                Some(task) => ws.start_task(task, cx),
                None => ws.send_message(cx),
            }
        }));
        let live: Vec<String> = crew.iter().filter(|a| a.is_live).map(|a| a.name.clone()).collect();
        let picker = match &to {
            Some(a) if live.len() > 1 => {
                let options = live.into_iter().map(|n| (n.clone(), n)).collect();
                let key = draft.to_string();
                Some(self.picker(&format!("to {draft}"), "To", &a.name, options, cx, move |ws, who: String, _, _| {
                    ws.ui.to.insert(key.clone(), who);
                }))
            }
            Some(_) => None,
            None => {
                let options = self.store.board.as_ref().map(|b| pages::starters(own, b)).unwrap_or_default();
                let picked = self.ui.on.get(draft).cloned();
                let shown = options
                    .iter()
                    .find(|o| o.0 == picked)
                    .or_else(|| options.first())
                    .map(|o| o.1.clone())
                    .unwrap_or_default();
                let key = draft.to_string();
                (options.len() > 1).then(|| {
                    self.picker(&format!("on {draft}"), "On", &shown, options, cx, move |ws, on: Option<String>, _, _| {
                        match on {
                            Some(on) => ws.ui.on.insert(key.clone(), on),
                            None => ws.ui.on.remove(&key),
                        };
                    })
                })
            }
        };
        column(8.0)
            .child(text_field(&field, None, window, cx))
            .child(row(8.0).child(div().flex_1().min_w_0().children(picker)).child(go))
            .into_any_element()
    }

    /// A button that shows what is picked and opens the rest.
    pub(crate) fn picker<V: Clone + 'static>(
        &self,
        id: &str,
        label: &str,
        shown: &str,
        options: Vec<(V, String)>,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, V, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let p = t();
        let ws = cx.entity().downgrade();
        let pick = Rc::new(pick);
        let now = shown.to_string();
        let b = small(button(eid("pick", id), "", Kind::Other, cx))
            .max_w_full()
            .child(
                row(5.0)
                    .children((!label.is_empty()).then(|| text(CAPTION, p.muted, label.to_string()).flex_none()))
                    .child(line(CAPTION, p.ink, shown.to_string()))
                    .child(ui::icon(IconName::ChevronsUpDown, 10.0, p.muted)),
            )
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.max_h(px(360.0)).scrollable(true);
                options.iter().fold(menu, |menu, (v, title)| {
                    let (v, pick) = (v.clone(), pick.clone());
                    menu.item(menu_item(&ws, title.clone(), move |ws, window, cx| pick(ws, v.clone(), window, cx)).checked(*title == now))
                })
            });
        div().min_w_0().child(b).into_any_element()
    }

    // ── tasks and documents ─────────────────────────────────────────────

    fn tasks_page(&mut self, project: &Project, story: Option<&Story>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = t();
        let cards: Vec<Card> = self
            .store
            .board
            .iter()
            .flat_map(|b| &b.repos)
            .find(|r| r.root == project.root)
            .map(|r| r.cards.clone())
            .unwrap_or_default();
        let mut all = column(12.0);
        let Some(story) = story else {
            return page(all.child(none(self.store.story_problem.clone().unwrap_or_else(|| "Reading…".into()))), "tasks");
        };
        let rows = pages::task_rows(&story.tasks, &cards);
        if rows.is_empty() {
            all = all.child(none("No tasks yet. The agent that leads the project makes them."));
        }
        for r in rows {
            let asks = r.glyph == Glyph::Ask;
            let id = r.task.id.clone();
            let title = text(
                Type(13.0, if r.task.is_done { FontWeight::NORMAL } else { FontWeight::MEDIUM }),
                if r.task.is_done { p.muted } else { p.ink },
                work_name(&r.task.title),
            )
            .id(eid("task", &id));
            let title = if r.task.is_done { title.line_through() } else { title };
            let mut about = row(4.0);
            if let Some(who) = &r.who {
                let n = who.name.clone();
                about = about.child(
                    link(eid("task-agent", &id), CAPTION_STRONG, n.clone())
                        .flex_none()
                        .on_click(Self::on(cx, move |ws, _, _| ws.open_agent(&n))),
                );
            }
            let color = match (&r.who, asks) {
                (_, true) => p.amber,
                (Some(_), _) => p.muted,
                (None, _) => p.faint,
            };
            let mut body = column(6.0)
                .flex_1()
                .child(hint(title, format!("{} · {id}", r.task.title)))
                .child(about.child(line(CAPTION, color, r.note.clone())));
            if r.can_start {
                if self.ui.task.as_deref() == Some(id.as_str()) {
                    body = body.child(self.composer(&draft_start(&id), &[], None, "Anything it should know? Or just: go", window, cx));
                } else {
                    let b = small(button(eid("start-task", &id), "Put an agent on it", Kind::Other, cx));
                    body = body.child(row(0.0).child(b.on_click(Self::on(cx, move |ws, _, _| ws.ui.task = Some(id.clone())))));
                }
            }
            all = all.child(block(asks).child(row(8.0).items_start().child(glyph(r.glyph).mt(px(3.0))).child(body)));
        }
        page(all, "tasks")
    }

    fn docs_page(&self, docs: Option<Vec<Doc>>, cx: &Context<Self>) -> AnyElement {
        let p = t();
        let mut all = column(12.0);
        let Some(docs) = docs.filter(|d| !d.is_empty()) else {
            return page(all.child(none("Markdown files the agents write show up here.")), "docs");
        };
        // One document is open, several are a list to pick from.
        let is_one = docs.len() == 1;
        for d in docs {
            let id = format!("doc {} {}", d.by, d.name);
            let is_open = is_one != self.ui.open.contains(&id);
            let key = id.clone();
            let head = row(8.0)
                .id(eid("head", &id))
                .cursor_pointer()
                .child(ui::icon(if is_open { IconName::ChevronDown } else { IconName::ChevronRight }, 11.0, p.muted))
                .child(line(CARD, p.ink, d.name.clone()).flex_1())
                .child(text(MICRO, p.muted, d.by.clone()))
                .on_click(Self::on(cx, move |ws, _, _| {
                    if !ws.ui.open.remove(&key) {
                        ws.ui.open.insert(key.clone());
                    }
                }));
            let mut b = block(false).child(head);
            if is_open {
                b = b.child(divider()).child(prose(eid("body", &id), &d.content, BODY, p.ink));
            }
            all = all.child(b);
        }
        page(all, "docs")
    }
}

/// What was said and what happened, below what it is all about.
pub fn story_lines(mut all: Div, log: &Log, skip: usize) -> Div {
    let p = t();
    if !log.about.trim().is_empty() && skip == 0 {
        all = all.child(
            div()
                .flex()
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(c(p.surface))
                .child(div().w(px(2.5)).flex_none().bg(c(p.border_strong)))
                .child(prose("log-about", &log.about, BODY, p.ink).flex_1().p(px(12.0))),
        );
    }
    let Some(lines) = &log.lines else {
        return all.child(none("Reading…"));
    };
    all.children(lines.iter().skip(skip).map(|l| {
        let id = eid("line", &l.id);
        let Some(said) = &l.said else {
            return row(8.0)
                .items_start()
                .child(div().mt(px(6.5)).size(px(4.5)).flex_none().rounded_full().bg(c(p.faint)))
                .child(text(MICRO, p.faint, l.at.clone()).flex_none().pt(px(1.5)))
                .child(prose(id, &l.text, CALLOUT, p.muted).flex_1());
        };
        let bubble = column(3.0)
            .p(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(c(p.border))
            .bg(c(if said.is_mine { p.surface_elevated } else { p.surface }))
            .child(line(MICRO, p.faint, format!("{}{} · {}", if said.is_mine { "to " } else { "" }, said.by, l.at)))
            .child(prose(id, &l.text, BODY, p.ink));
        let side = div().flex().w_full();
        if said.is_mine {
            side.justify_end().pl(px(24.0)).child(bubble)
        } else {
            side.pr(px(24.0)).child(bubble)
        }
    }))
}

/// One agent's task: what it is, what has happened on it and the list it keeps
/// for itself.
fn task_page(job: &Job, story: Option<&Story>, steps: &[Task]) -> AnyElement {
    let p = t();
    let listed = column(8.0).children(steps.iter().map(|s| {
        let (name, color) = if s.is_done {
            (IconName::CircleCheck, p.online)
        } else {
            (IconName::Circle, p.faint)
        };
        row(8.0)
            .items_start()
            .child(div().pt(px(2.0)).child(ui::icon(name, 13.0, color)))
            .child(text(BODY, if s.is_done { p.muted } else { p.ink }, s.title.clone()).flex_1().min_w_0())
    }));
    let Some(card) = &job.card else {
        let all = if steps.is_empty() {
            none("It isn't on a pearl, and hasn't written down any steps. Ask for either in the chat.")
        } else {
            listed
        };
        return page(column(0.0).child(all), "task");
    };
    let log = Log {
        about: story.map(|s| s.about.clone()).unwrap_or_default(),
        lines: story.map(|s| s.lines.iter().filter(|l| l.said.is_none()).cloned().collect()),
    };
    let head = column(3.0)
        .child(text(CARD, p.ink, work_name(&card.title)))
        .child(text(CAPTION, p.muted, card.references()));
    let all = story_lines(column(12.0).child(head).child(divider()), &log, 0).child(listed);
    page(all, "task")
}

fn changes_page(story: Option<&Story>) -> AnyElement {
    let p = t();
    let mut all = column(12.0);
    let changes = story.map_or(&[][..], |s| &s.changes);
    if changes.is_empty() {
        let why = if story.is_none() {
            "Reading…"
        } else {
            "Files changed on the branch for this work show up here."
        };
        all = all.child(none(why));
    }
    for change in changes {
        let files = change.files.iter().map(|f| {
            row(8.0)
                .font_family(mono_family())
                .id(eid("file", &format!("{} {}", change.branch, f.path)))
                .child(
                    text(CAPTION, p.muted, f.path.clone())
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .overflow_hidden(),
                )
                .child(text(CAPTION, p.added, format!("+{}", f.added)))
                .child(text(CAPTION, p.danger, format!("−{}", f.removed)))
        });
        let files: Vec<_> = files.zip(&change.files).map(|(el, f)| hint(el, f.path.clone())).collect();
        all = all.child(
            block(false)
                .child(text(Type(12.5, FontWeight::SEMIBOLD), p.ink, change.branch.clone()).font_family(mono_family()))
                .child(divider())
                .child(column(6.0).children(files)),
        );
    }
    page(all, "changes")
}
