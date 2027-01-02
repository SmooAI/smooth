//! What was said with one agent: its words across the panel, the person's in
//! bubbles, and what it did in between as a line that opens. The Mac's
//! `Board/TalkPage.swift`.

use std::hash::{DefaultHasher, Hash, Hasher};

use gpui_kit::assets::IconName;
use gpui_kit::base::SelectableText;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::*;
use smooth_flow_client::board::Agent;
use smooth_flow_client::palette::Glyph;

use smoothflow_desktop::app_core::draft_to;
use smoothflow_desktop::board_store::talk_draft;
use smoothflow_desktop::talking::{parts, Asked, By, Item, Step, Talking};

use crate::sidebar::eid;
use crate::ui::{self, *};
use crate::workspace::Workspace;

/// So much is laid out beyond what shows.
const BEYOND: f32 = 400.0;
/// A step's output scrolls in a box of this height.
const OUTPUT: f32 = 220.0;

/// One thing on the page.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Row {
    Earlier,
    Quiet(String),
    Item(usize),
    Sent(usize),
    Working,
    /// What its terminal asks.
    Question,
    /// What it asked in a message.
    Asked,
}

/// The page on screen: whose it is, where it is scrolled to, and what the
/// list knows about.
pub struct TalkLog {
    agent: String,
    state: ListState,
    /// Each row's name, and what it says in short.
    rows: Vec<(String, u64)>,
    times_sent: usize,
}

impl TalkLog {
    fn new(agent: &str, times_sent: usize) -> Self {
        let state = ListState::new(0, ListAlignment::Top, px(BEYOND));
        state.set_follow_mode(FollowMode::Tail);
        Self {
            agent: agent.to_string(),
            state,
            rows: Vec::new(),
            times_sent,
        }
    }

    /// Tell the list what came, went and changed, so that what is read stays
    /// where it is.
    fn take(&mut self, rows: Vec<(String, u64)>) {
        let same = |(a, b): &(&(String, u64), &(String, u64))| a.0 == b.0;
        let start = self.rows.iter().zip(&rows).take_while(same).count();
        let (old, new) = (&self.rows[start..], &rows[start..]);
        let end = old.iter().rev().zip(new.iter().rev()).take_while(same).count();
        let (gone, came) = (old.len() - end, new.len() - end);
        if gone + came > 0 {
            self.state.splice(start..start + gone, came);
        }
        for (i, row) in rows.iter().enumerate() {
            let was = match i {
                i if i < start => Some(&self.rows[i]),
                i if i >= start + came => Some(&self.rows[i - came + gone]),
                _ => None,
            };
            if was.is_some_and(|w| w.1 != row.1) {
                self.state.remeasure_items(i..i + 1);
            }
        }
        self.rows = rows;
    }
}

fn hash(of: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

fn quiet(s: impl Into<SharedString>) -> Div {
    text(CALLOUT, t().muted, s)
}

/// Words that can be marked and copied.
fn words(id: ElementId, ty: Type, s: &str) -> Div {
    div().w_full().min_w_0().typed(ty, t().ink).child(SelectableText::new(id, s.to_string()))
}

fn bubble(id: &str, said: &str) -> Div {
    let p = t();
    let (said, files) = parts(said);
    let names = files
        .into_iter()
        .map(|name| row(5.0).child(ui::icon(IconName::Paperclip, 11.0, p.muted)).child(line(CAPTION, p.muted, name)));
    let said = (!said.is_empty()).then(|| div().min_w_0().typed(BODY, p.ink).child(SelectableText::new(eid("talk-words", id), said)));
    div().w_full().flex().justify_end().pl(px(40.0)).child(
        column(4.0)
            .max_w_full()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(12.0))
            .bg(c(p.surface_elevated))
            .children(said)
            .children(names),
    )
}

fn output(id: ElementId, text_id: ElementId, s: &str) -> Stateful<Div> {
    let p = t();
    div()
        .id(id)
        .w_full()
        .max_h(px(OUTPUT))
        .overflow_y_scroll()
        .rounded(px(6.0))
        .border_1()
        .border_color(c(p.border))
        .bg(c(p.field_ground))
        .p(px(8.0))
        .child(words(text_id, CAPTION, s).font_family(mono_family()))
}

fn detail(step: &Step, talking: &Talking) -> Div {
    let p = t();
    let note = |s: &'static str| text(CAPTION, p.muted, s);
    let all = column(4.0).w_full();
    let Some(d) = talking.detail(&step.id) else {
        return all.child(note("Reading…"));
    };
    let all = all.child(output(eid("talk-asked", &step.id), eid("talk-asked-words", &step.id), &d.asked));
    match (d.came_back.is_empty(), step.is_running) {
        (true, true) => all.child(note("Still running.")),
        (true, false) => all.child(note("Nothing came back.")),
        _ => all.child(output(eid("talk-back", &step.id), eid("talk-back-words", &step.id), &d.came_back)),
    }
}

impl Workspace {
    fn talking(&self, agent: &str) -> Talking {
        self.store.talks.get(agent).cloned().unwrap_or_default()
    }

    /// Everything on the page, from top to bottom.
    fn talk_rows(&self, agent: &str) -> Vec<(Row, String, u64)> {
        let none = Talking::default();
        let talking = self.store.talks.get(agent).unwrap_or(&none);
        let question = talking.question();
        let mut all = Vec::new();
        let mut add = |row: Row, name: String, what: u64| all.push((row, name, what));
        if let Some(talk) = &talking.conversation {
            if !talk.is_start {
                add(Row::Earlier, "earlier".into(), 0);
            }
            if talk.items.is_empty() && talking.sent().next().is_none() && question.is_none() {
                add(Row::Quiet("Nothing was said yet.".into()), "quiet".into(), 0);
            }
            let last = talk.items.len().wrapping_sub(1);
            for (i, item) in talk.items.iter().enumerate() {
                // The last one has a button to copy it.
                let is_last = i == last && !talking.is_working();
                add(Row::Item(i), item.id.clone(), hash((item, is_last)));
            }
            for (i, said) in talking.sent().enumerate() {
                add(Row::Sent(i), format!("sent {i}"), hash(said));
            }
            if let Some(q) = question {
                add(Row::Question, format!("question {}", q.id), hash(q));
            } else if talking.is_working() {
                add(Row::Working, "working".into(), 0);
            }
        }
        // One that could be read before stays; what is wrong stands below it.
        match &talking.problem {
            Some(why) => add(Row::Quiet(why.clone()), "problem".into(), hash(why)),
            None if talking.conversation.is_none() => add(Row::Quiet("Reading…".into()), "reading".into(), 0),
            None => {}
        }
        // One it sent, instead of asking in its terminal.
        let asks = self.store.lists.asks.iter().find(|j| j.who.name == agent);
        if let Some(ask) = asks.filter(|j| question.is_none() && j.who.question.as_ref().is_some_and(|q| !q.trim().is_empty())) {
            add(Row::Asked, "asked".into(), hash(&ask.who.question));
        }
        all
    }

    pub(crate) fn talk_view(&mut self, agent: &str, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.talk_rows(agent);
        let times_sent = self.store.talks.get(agent).map_or(0, |t| t.times_sent);
        if self.ui.talk.as_ref().is_none_or(|l| l.agent != agent) {
            self.ui.talk = Some(TalkLog::new(agent, times_sent));
        }
        let Some(log) = &mut self.ui.talk else { return div().into_any_element() };
        let (kinds, known): (Vec<Row>, Vec<(String, u64)>) = rows.into_iter().map(|(row, name, what)| (row, (name, what))).unzip();
        log.take(known);
        // What was just sent is at the end, wherever one was reading.
        if std::mem::replace(&mut log.times_sent, times_sent) < times_sent {
            log.state.set_follow_mode(FollowMode::Tail);
        }
        let state = log.state.clone();
        let is_up = !state.is_following_tail() && state.is_scrolled_to_end() == Some(false);
        let asks = kinds.contains(&Row::Question) || kinds.contains(&Row::Asked);

        let (ws, name) = (cx.weak_entity(), agent.to_string());
        let page = list(state, move |i, window, cx| {
            let Some(row) = kinds.get(i).cloned() else { return div().into_any_element() };
            let is_first = i == 0;
            let drawn = ws.update(cx, |ws, cx| ws.talk_row(&name, row, window, cx));
            let drawn = drawn.unwrap_or_else(|_| div().into_any_element());
            let all = div().w_full().min_w_0().px(px(16.0)).pb(px(12.0)).child(drawn);
            if is_first {
                all.pt(px(16.0)).into_any_element()
            } else {
                all.into_any_element()
            }
        })
        .size_full();
        div()
            .id(eid("talk", agent))
            .relative()
            .size_full()
            .child(page)
            .children(is_up.then(|| Self::to_the_end(asks, cx)))
            .into_any_element()
    }

    fn to_the_end(asks: bool, cx: &Context<Self>) -> Div {
        let p = t();
        let (color, edge, said) = if asks {
            (p.amber, p.amber_border, "Go to the question")
        } else {
            (p.ink, p.border_strong, "Go to the end")
        };
        let b = div()
            .id("talk-end")
            .size(px(30.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(c(edge))
            .bg(c(p.surface_elevated))
            .cursor_pointer()
            .hover(|s| s.border_color(c(p.border_focused)))
            .child(ui::icon(IconName::ArrowDown, 14.0, color))
            .on_click(Self::on(cx, |ws, _, _| {
                if let Some(log) = &ws.ui.talk {
                    log.state.set_follow_mode(FollowMode::Tail);
                }
            }));
        let b = hint(b, said);
        div().absolute().left_0().right_0().bottom(px(8.0)).flex().justify_center().child(b)
    }

    fn talk_row(&mut self, agent: &str, row: Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let talking = self.store.talks.get(agent);
        match row {
            Row::Earlier => {
                let is_reading = talking.is_some_and(|k| k.is_reading_earlier);
                let b = button("talk-earlier", if is_reading { "Reading…" } else { "Show earlier" }, Kind::Other, cx);
                let name = agent.to_string();
                let b = small(enabled(b, !is_reading)).on_click(Self::on(cx, move |ws, _, _| ws.read_earlier(&name)));
                div().w_full().flex().justify_center().child(b).into_any_element()
            }
            Row::Quiet(s) => quiet(s).into_any_element(),
            Row::Working => ui::row(8.0).child(glyph(Glyph::On)).child(quiet("Working…")).into_any_element(),
            Row::Sent(i) => {
                let said = talking.and_then(|k| k.sent().nth(i)).unwrap_or_default();
                bubble(&format!("sent {i}"), said).opacity(0.6).into_any_element()
            }
            Row::Item(i) => {
                let found = talking.and_then(|k| {
                    let all = &k.conversation.as_ref()?.items;
                    Some((all.get(i)?.clone(), i + 1 == all.len() && !k.is_working()))
                });
                match found {
                    Some((item, is_last)) => self.talk_item(agent, &item, is_last, cx),
                    None => div().into_any_element(),
                }
            }
            Row::Question => match talking.and_then(Talking::question).cloned() {
                Some(q) => self.terminal_question(agent, &q, cx).into_any_element(),
                None => div().into_any_element(),
            },
            Row::Asked => match self.store.lists.asks.iter().find(|j| j.who.name == agent).cloned() {
                Some(ask) => self.question(&ask, false, window, cx),
                None => div().into_any_element(),
            },
        }
    }

    fn talk_item(&self, agent: &str, item: &Item, is_last: bool, cx: &Context<Self>) -> AnyElement {
        match item.by {
            By::You => bubble(&item.id, &item.text).into_any_element(),
            By::Agent => {
                let copy = is_last.then(|| {
                    let b = Clipboard::new(eid("talk-copy", &item.id)).value(item.text.clone()).tooltip("Copy");
                    div().flex().child(b)
                });
                column(4.0)
                    .w_full()
                    .child(prose(eid("talk-says", &item.id), &item.text, BODY, t().ink))
                    .children(copy)
                    .into_any_element()
            }
            By::Note => text(CAPTION, t().muted, item.text.clone()).w_full().text_center().into_any_element(),
            By::Work => self.talk_work(agent, item, cx).into_any_element(),
        }
    }

    /// What it did between two things it said: a line, its steps, and what
    /// each was about.
    fn talk_work(&self, agent: &str, item: &Item, cx: &Context<Self>) -> Div {
        let p = t();
        let fold = format!("talk {agent} {}", item.id);
        let is_open = self.ui.open.contains(&fold);
        let chevron = if is_open { IconName::ChevronDown } else { IconName::ChevronRight };
        let failed = item.steps.iter().any(|s| s.is_failed);
        let failed = failed.then(|| {
            hint(
                div().id(eid("talk-failed", &item.id)).child(ui::icon(IconName::CircleAlert, 12.0, p.danger)),
                "A step failed",
            )
        });
        // A list of one is one click too many.
        let only = (item.steps.len() == 1).then(|| item.steps[0].id.clone());
        let (key, name) = (fold, agent.to_string());
        let head = row(5.0)
            .id(eid("talk-work", &item.id))
            .cursor_pointer()
            .hover(|s| s.opacity(0.8))
            .child(line(CALLOUT, p.muted, item.text.clone()))
            .children(failed)
            .child(ui::icon(chevron, 11.0, p.muted))
            .on_click(Self::on(cx, move |ws, _, _| {
                if ws.ui.open.remove(&key) {
                    return;
                }
                ws.ui.open.insert(key.clone());
                if let Some(id) = &only {
                    ws.read_step(&name, id);
                }
            }));
        let all = column(4.0).w_full().child(head);
        if !is_open {
            return all;
        }
        let talking = self.talking(agent);
        let is_one = item.steps.len() == 1;
        let steps = item.steps.iter().map(|step| {
            let key = format!("step {agent} {}", step.id);
            let is_shown = is_one || self.ui.open.contains(&key);
            let (name, id) = (agent.to_string(), step.id.clone());
            let g = if step.is_failed {
                Glyph::Dead
            } else if step.is_running {
                Glyph::Quiet
            } else {
                Glyph::Done
            };
            let head = (!is_one).then(|| {
                row(6.0)
                    .items_start()
                    .id(eid("talk-step", &step.id))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.8))
                    .child(glyph(g).mt(px(2.5)))
                    .child(text(CALLOUT, p.muted, step.title.clone()).flex_1().min_w_0().line_clamp(2))
                    .on_click(Self::on(cx, move |ws, _, _| {
                        if !ws.ui.open.remove(&key) {
                            ws.ui.open.insert(key.clone());
                            ws.read_step(&name, &id);
                        }
                    }))
            });
            column(4.0).w_full().children(head).children(is_shown.then(|| detail(step, &talking)))
        });
        all.child(
            column(6.0)
                .w_full()
                .pl(px(12.0))
                .py(px(2.0))
                .border_l_1()
                .border_color(c(p.border))
                .children(steps),
        )
    }

    /// What its terminal asks, with the choices it gives.
    fn terminal_question(&self, agent: &str, q: &Asked, cx: &Context<Self>) -> Div {
        let p = t();
        let is_busy = self.store.busy.contains(&talk_draft(agent));
        let has_terminal = self.store.board.as_ref().and_then(|b| b.known(agent)).is_some_and(|a| a.has_terminal);
        let options = q.choices().into_iter().map(|choice| {
            let (name, id, place) = (agent.to_string(), q.id.clone(), choice.place);
            let b = column(2.0)
                .w_full()
                .id(eid("talk-option", &place.to_string()))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(c(p.border_strong))
                .bg(c(p.surface_elevated))
                .child(text(LABEL, p.ink, choice.name.to_string()))
                .children((!choice.more.is_empty()).then(|| text(CAPTION, p.muted, choice.more.to_string())));
            if is_busy {
                return b.opacity(0.5);
            }
            b.cursor_pointer()
                .hover(|s| s.border_color(c(p.border_focused)))
                .on_click(Self::on(cx, move |ws, _, _| ws.choose_option(&name, &id, place)))
        });
        let elsewhere = q.options.is_empty().then(|| {
            let s = if has_terminal {
                "Answer this one in its terminal."
            } else {
                "Answer this one in the window it runs in."
            };
            text(CAPTION, p.muted, s)
        });
        column(8.0)
            .w_full()
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(c(p.amber_border))
            .bg(c(p.surface).blend(c(p.amber_wash)))
            .child(
                row(6.0)
                    .child(glyph(Glyph::Ask))
                    .child(line(Type(12.0, FontWeight::SEMIBOLD), p.amber, format!("{agent} asks"))),
            )
            .children((!q.text.is_empty()).then(|| words(eid("talk-question", &q.id), CALLOUT, &q.text)))
            .children(options)
            .children(elsewhere)
    }

    /// Where to write to an agent's terminal, and to stop it.
    pub(crate) fn talk_composer(&mut self, who: &Agent, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let name = who.name.clone();
        let draft = draft_to(&smooth_flow_client::board::Place::Agent(name.clone()));
        let (asks, is_held, can_stop) = self
            .store
            .talks
            .get(&name)
            .map_or((false, false, false), |k| (k.question().is_some(), k.is_held(), k.can_stop()));
        let said = match (asks, is_held) {
            (true, true) => "Answer above first".to_string(),
            (true, false) => "Or write your own answer".to_string(),
            _ => format!("Message {name}"),
        };
        let field = self.area(&draft, &said, (2, 8), window, cx);
        let (is_sending, is_empty) = (self.store.busy.contains(&draft), self.value(&draft, cx).trim().is_empty());
        let go = if can_stop && is_empty && !is_sending {
            let is_stopping = self.store.busy.contains(&talk_draft(&name));
            let b = button("talk-stop", if is_stopping { "Stopping…" } else { "Stop" }, Kind::Other, cx);
            small(enabled(b, !is_stopping)).on_click(Self::on(cx, move |ws, _, _| ws.stop_agent(&name)))
        } else {
            let b = button(eid("send", &draft), if is_sending { "Sending…" } else { "Send" }, Kind::Main, cx);
            small(enabled(b, !is_sending && !is_empty && !is_held)).on_click(Self::on(cx, |ws, _, cx| ws.send_message(cx)))
        };
        column(8.0)
            .child(text_field(&field, None, window, cx))
            .child(row(8.0).child(div().flex_1()).child(go))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not all of it: GPUI has a `test` of its own.
    use super::TalkLog;

    fn rows(all: &[(&str, u64)]) -> Vec<(String, u64)> {
        all.iter().map(|(name, what)| ((*name).to_string(), *what)).collect()
    }

    /// The list has as many rows as there are, whatever came and went.
    #[test]
    fn the_list_knows_what_came_and_went() {
        let mut log = TalkLog::new("ada", 0);
        assert!(log.state.is_following_tail());
        for all in [
            rows(&[("earlier", 0), ("10", 1), ("20", 2), ("working", 0)]),
            rows(&[("earlier", 0), ("0", 1), ("5", 1), ("10", 1), ("20", 3), ("30", 1), ("working", 0)]),
            rows(&[("0", 1), ("5", 1), ("10", 1), ("20", 3), ("30", 1), ("sent 0", 1)]),
            rows(&[("new", 1)]),
            rows(&[]),
            rows(&[("a", 1), ("a", 1)]),
            rows(&[("a", 1)]),
        ] {
            log.take(all.clone());
            assert_eq!((log.state.item_count(), &log.rows), (all.len(), &all));
        }
    }
}
