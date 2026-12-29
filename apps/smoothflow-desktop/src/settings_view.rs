//! Settings: how the window looks, which agents are offered in which order, and
//! the keyboard. The Mac's `UI/SettingsView.swift`, without what belongs to a
//! Mac only.

use gpui_kit::assets::IconName;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::*;
use smooth_flow_client::keymap;
use smooth_flow_client::palette::Glyph;

use smoothflow_desktop::app_core::{is_built, Connection};
use smoothflow_desktop::pages::clamp_font;
use smoothflow_desktop::theme::Appearance;

use crate::sidebar::eid;
use crate::ui::{self, *};
use crate::workspace::{Workspace, KEYS_FILE};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Harnesses,
    Keyboard,
}

/// What a switch is about, and the switch.
fn setting(title: &str, about: &str, control: impl IntoElement) -> Div {
    let p = t();
    let said = column(2.0)
        .flex_1()
        .child(text(BODY_STRONG, p.ink, title.to_string()))
        .child(text(CAPTION, p.muted, about.to_string()));
    row(16.0).justify_between().child(said).child(div().flex_none().child(control))
}

impl Workspace {
    pub(crate) fn settings_page(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let tabs = [(Tab::General, "General"), (Tab::Harnesses, "Harnesses"), (Tab::Keyboard, "Keyboard")];
        let tabs = tabs.map(|(tab, label)| {
            let is_on = self.ui.settings == tab;
            let el = text(LABEL, if is_on { p.ink } else { p.muted }, label)
                .id(eid("settings", label))
                .px(px(12.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer();
            let el = if is_on { el.bg(c(p.selection)) } else { el.hover(|s| s.bg(c(p.hover))) };
            el.on_click(Self::on(cx, move |ws, _, _| ws.ui.settings = tab))
        });
        let body = match self.ui.settings {
            Tab::General => self.general(cx),
            Tab::Harnesses => self.harnesses(cx),
            Tab::Keyboard => self.keyboard(cx),
        };
        column(20.0).child(text(PAGE, p.ink, "Settings")).child(row(4.0).children(tabs)).child(body)
    }

    fn general(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let looks = Appearance::ALL.map(|a| {
            let is_on = self.saved.appearance == a;
            let el = text(CAPTION_STRONG, if is_on { p.ink } else { p.muted }, a.title())
                .id(eid("appearance", a.title()))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .cursor_pointer();
            let el = if is_on { el.bg(c(p.selection)) } else { el.hover(|s| s.bg(c(p.hover))) };
            el.on_click(Self::on(cx, move |ws, window, cx| {
                ws.save(|s| s.appearance = a);
                ws.dress(window, cx);
            }))
        });
        let size = self.saved.font_size;
        let step = |id: &'static str, label: &'static str, by: f32| {
            let b = small(button(id, label, Kind::Other, cx)).disabled(clamp_font(size + by) == size);
            b.on_click(Self::on(cx, move |ws, _, _| ws.save(|s| s.font_size = clamp_font(s.font_size + by))))
        };
        let sizes = row(8.0)
            .child(step("font-smaller", "−", -1.0))
            .child(text(CALLOUT, p.ink, format!("{size:.0}")).w(px(24.0)).text_center())
            .child(step("font-larger", "+", 1.0));
        let asks = Switch::new("confirm-close").small().checked(self.saved.confirm_close).on_click({
            let ws = cx.weak_entity();
            move |is, _, cx| {
                let is = *is;
                ws.update(cx, |ws, cx| {
                    ws.save(|s| s.confirm_close = is);
                    ws.changed(cx);
                })
                .ok();
            }
        });
        let window = card()
            .gap(px(16.0))
            .child(setting(
                "Appearance",
                "Light, dark, or whatever the system is set to.",
                row(2.0).children(looks),
            ))
            .child(divider())
            .child(setting("Text size in terminals", "Also used for diffs.", sizes))
            .child(divider())
            .child(setting(
                "Confirm before closing a pane that holds a live session",
                "Off, the pane closes right away. The session keeps running and stays in the sidebar.",
                asks,
            ));
        let (mark, said) = match &self.connection {
            Connection::Connected if self.machine.is_empty() => (Glyph::Done, "Connected".to_string()),
            Connection::Connected => (Glyph::Done, format!("Connected to {}", self.machine)),
            Connection::Connecting => (Glyph::Quiet, "Connecting…".into()),
            Connection::Offline(why) => (Glyph::Quiet, format!("Not connected: {why}")),
        };
        let place = self.address().unwrap_or_else(|| "No address yet.".into());
        let daemon = card().child(
            row(10.0)
                .child(glyph(mark))
                .child(column(2.0).flex_1().child(text(BODY_STRONG, p.ink, said)).child(text(CAPTION, p.muted, place))),
        );
        let about = text(CAPTION, p.faint, format!("SmoothFlow {}", env!("CARGO_PKG_VERSION")));
        column(20.0)
            .child(window)
            .child(column(10.0).child(text(SECTION, p.ink, "Daemon")).child(daemon))
            .children(self.updates_card(cx))
            .child(about)
    }

    fn harnesses(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let about = "The order here is the order in every list, on your phone too. A hidden one keeps its settings and comes back with one click. \
                     To add one, run th harness add.";
        let all = column(12.0).child(text(CALLOUT, p.muted, about));
        let rows = match &self.all_harnesses {
            Some(Ok(rows)) => rows,
            Some(Err(why)) => return all.child(text(CALLOUT, p.danger, format!("The agents couldn't be read: {why}"))),
            None => return all.child(text(CALLOUT, p.muted, "Reading the agents…")),
        };
        let cards = rows.iter().enumerate().map(|(i, r)| {
            let h = &r.harness;
            let name = h.name.clone();
            let shown = Switch::new(eid("shown", &h.name))
                .small()
                .checked(!h.hidden)
                .tooltip(if h.hidden { "Show it in the lists" } else { "Hide it from the lists" })
                .on_click({
                    let ws = cx.weak_entity();
                    move |_, _, cx| {
                        ws.update(cx, |ws, cx| {
                            ws.toggle_harness(&name);
                            ws.changed(cx);
                        })
                        .ok();
                    }
                });
            let step = |id: &str, icon: IconName, by: isize, is_last: bool| {
                let b = small(button(eid(id, &h.name), "", Kind::Quiet, cx))
                    .px(px(5.0))
                    .icon(ui::icon(icon, 13.0, p.muted));
                b.disabled(is_last).on_click(Self::on(cx, move |ws, _, _| ws.move_harness(i, by)))
            };
            let where_or_why = r.binary_path.clone().or_else(|| h.reason.clone()).unwrap_or_default().replace('`', "");
            let head = row(8.0)
                .child(text(CARD, if h.hidden { p.muted } else { p.ink }, h.display().to_string()))
                .child(text(CAPTION, p.faint, h.state_source.clone()).font_family(mono_family()))
                .child(text(MICRO, p.faint, r.origin.clone()));
            card()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .p(px(12.0))
                .child(glyph(if h.installed { Glyph::Done } else { Glyph::Quiet }))
                .child(
                    column(2.0)
                        .flex_1()
                        .child(head)
                        .child(line(CAPTION, p.muted, where_or_why).font_family(mono_family())),
                )
                .child(step("up", IconName::ChevronUp, -1, i == 0))
                .child(step("down", IconName::ChevronDown, 1, i + 1 == rows.len()))
                .child(shown)
        });
        all.child(column(8.0).children(cards))
    }

    fn keyboard(&self, _: &Context<Self>) -> Div {
        let p = t();
        let about = format!("To change a shortcut, write it to {KEYS_FILE} and start SmoothFlow again. An empty one switches it off.");
        let example = "[keys]\nsplitRight = \"ctrl+alt+d\"\nkill = \"\"";
        let mut all = column(12.0)
            .child(text(CALLOUT, p.muted, about))
            .child(card().bg(c(p.field_ground)).child(text(CAPTION, p.ink, example).font_family(mono_family())));
        for problem in self.keymap_problems() {
            all = all.child(
                row(8.0)
                    .child(ui::icon(IconName::TriangleAlert, 12.0, p.danger))
                    .child(text(CAPTION, p.ink, problem)),
            );
        }
        let rows = keymap::Action::ALL.iter().filter(|a| is_built(**a)).map(|a| {
            let chord = self.chord_hint(*a);
            let chord = if chord.is_empty() {
                text(CAPTION, p.faint, "—")
            } else {
                pill(CAPTION, p.ink, chord)
            };
            row(12.0)
                .py(px(5.0))
                .border_b_1()
                .border_color(c(p.border))
                .child(text(CALLOUT, p.ink, a.title()).flex_1())
                .child(text(MICRO, p.faint, a.name()).font_family(mono_family()))
                .child(div().w(px(150.0)).flex().justify_end().child(chord))
        });
        all.child(column(0.0).children(rows))
    }
}
