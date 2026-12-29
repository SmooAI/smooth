//! Who works on something, and where: the seats of a team, the folder it
//! starts in and the templates to begin with. The Mac's `Board/BoardTeam.swift`.

use gpui_kit::assets::IconName;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::*;
use smooth_flow_client::board::{harness_title, model_title, Project};
use smooth_flow_client::directory::abbreviate;
use smooth_flow_client::story::Story;
use smooth_flow_client::team::{Seat, Team, Teams};

use smoothflow_desktop::pages::{role_name, set_seat};

use crate::panel::link;
use crate::sidebar::{eid, menu_item};
use crate::ui::{self, *};
use crate::workspace::{Workspace, BEGIN_DIR, TEAM_DIR, TEMPLATE};

pub const TRUST_WARNING: &str =
    "They start without asking you first. Files in it, such as hooks and settings, can then run code on this computer. Only for code you trust.";

/// Where a folder is typed: what the field is, and what is in it.
pub struct FolderField<'a> {
    pub hint: &'a str,
    pub trust: bool,
    /// On the Start page; else for a project's team.
    pub is_start: bool,
}

/// "They may trust this folder", and what that means.
pub fn trust_toggle(id: &'static str, title: &str, about: &str, is_on: bool, set: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Div {
    let p = t();
    row(8.0)
        .items_start()
        .pt(px(4.0))
        .child(
            div()
                .pt(px(1.0))
                .child(Checkbox::new(id).checked(is_on).accessibility_label(title.to_string()).on_click(set)),
        )
        .child(
            column(2.0)
                .flex_1()
                .child(text(LABEL, p.ink, title.to_string()))
                .child(text(CAPTION, p.muted, about.to_string())),
        )
}

impl Workspace {
    pub(crate) fn folder_fields(&mut self, f: &FolderField<'_>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (id, is_start) = (if f.is_start { BEGIN_DIR } else { TEAM_DIR }, f.is_start);
        let now = if is_start {
            self.form.dir().to_string()
        } else {
            self.ui.team.as_ref().and_then(|(_, team)| team.dir.clone()).unwrap_or_default()
        };
        let field = self.line(id, f.hint, &now, window, cx);
        let known: Vec<String> = self
            .store
            .board
            .as_ref()
            .map(|b| b.folders(&std::collections::HashSet::new(), true).into_iter().map(|f| f.root).collect())
            .unwrap_or_default();
        let set = move |ws: &mut Self, dir: &str, window: &mut Window, cx: &mut Context<Self>| {
            ws.set(id, dir, window, cx);
            ws.set_folder(is_start, dir);
        };
        let ws = cx.entity().downgrade();
        let home = self.home.clone();
        let mut line = row(8.0).child(line_field(&field, true, window, cx).flex_1());
        if !known.is_empty() {
            line = line.child(
                medium(button(eid("folders", id), "Projects", Kind::Other, cx))
                    .flex_none()
                    .dropdown_menu(move |menu, _, _| {
                        let menu = menu.max_h(px(360.0)).scrollable(true);
                        known.iter().fold(menu, |menu, dir| {
                            let to = dir.clone();
                            menu.item(menu_item(&ws, abbreviate(dir, &home), move |ws, window, cx| set(ws, &to, window, cx)))
                        })
                    }),
            );
        }
        let choose = medium(button(eid("choose", id), "Choose…", Kind::Other, cx)).flex_none();
        let line = line.child(choose.on_click(Self::on(cx, move |ws, _, cx| {
            ws.pick_folder(cx, move |ws, dir, _| {
                // The field follows when it is drawn next.
                ws.set_folder(is_start, &dir);
                ws.ui.typed_elsewhere.insert(id.to_string(), dir);
            });
        })));
        let toggle = trust_toggle(
            if is_start { "trust-start" } else { "trust-team" },
            "Let these agents trust this folder",
            TRUST_WARNING,
            f.trust,
            cx.listener(move |ws, on: &bool, _, cx| {
                if is_start {
                    ws.form.set_trust(*on);
                } else if let Some((_, team)) = &mut ws.ui.team {
                    team.trust = Some(*on);
                }
                ws.changed(cx);
            }),
        );
        column(8.0).child(line).child(toggle)
    }

    /// The leader and the helpers, each with what it runs on.
    pub(crate) fn team_fields(&mut self, team: &Team, teams: &Teams, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut all = column(12.0);
        for i in 0..=team.helpers.len() {
            let seat = if i == 0 { &team.lead } else { &team.helpers[i - 1] };
            all = all.child(self.seat_fields(i, seat, teams, window, cx));
        }
        if team.helpers.len() < Team::MAX_HELPERS {
            let b = button("add-helper", "Add a helper", Kind::Other, cx).icon(ui::icon(IconName::Plus, 11.0, t().muted));
            all = all.child(row(0.0).child(medium(b).on_click(Self::on(cx, |ws, _, _| {
                ws.change_team(|team, _| {
                    let on = team.lead.on.clone();
                    team.add_helper(&on);
                });
            }))));
        }
        all
    }

    fn seat_fields(&mut self, i: usize, seat: &Seat, teams: &Teams, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let mut head = row(8.0).child(heading(if i == 0 { "Leader" } else { "Helper" }).flex_1());
        if i > 0 {
            head = head.child(
                small(button(("remove-helper", i), "Remove", Kind::Other, cx)).on_click(Self::on(cx, move |ws, _, _| {
                    ws.drop_fields("seat:");
                    ws.change_team(|team, _| {
                        if i <= team.helpers.len() {
                            team.helpers.remove(i - 1);
                        }
                    });
                })),
            );
        }
        let mut all = card().p(px(12.0)).gap(px(12.0)).child(head);
        let grid_row = |label: &'static str, el: AnyElement| {
            row(12.0)
                .child(text(CAPTION, p.muted, label).w(px(64.0)).flex_none())
                .child(div().min_w_0().max_w(px(240.0)).child(el))
        };
        if i > 0 {
            let role = self.line(&format!("seat:{i}:role"), "Name", &seat.role, window, cx);
            let job = self.line(&format!("seat:{i}:job"), "What it is for (the leader reads this)", &seat.job, window, cx);
            all = all.child(line_field(&role, false, window, cx)).child(line_field(&job, false, window, cx));
        }

        let mut on: Vec<(String, String)> = teams.models.keys().map(|h| (h.clone(), harness_title(h).to_string())).collect();
        let runs = harness_title(&seat.on).to_string();
        let runs = if teams.models.contains_key(&seat.on) {
            runs
        } else {
            let missing = format!("{runs} (not installed)");
            on.insert(0, (seat.on.clone(), missing.clone()));
            missing
        };
        let el = self.picker(&format!("seat {i} on"), "", &runs, on, cx, move |ws, on: String, _, _| {
            ws.change_seat(i, |s| s.on = on);
        });
        all = all.child(grid_row("Runs on", el));

        let mut models: Vec<(Option<String>, String)> = vec![(None, "Its default".into())];
        models.extend(
            teams
                .models
                .get(&seat.on)
                .into_iter()
                .flatten()
                .map(|m| (Some(m.id.clone()), model_title(&m.id))),
        );
        if let Some(m) = seat.model.as_ref().filter(|m| !models.iter().any(|(id, _)| id.as_ref() == Some(m))) {
            models.push((Some(m.clone()), model_title(m)));
        }
        let shown = seat.model.as_deref().map_or_else(|| "Its default".to_string(), model_title);
        let el = self.picker(&format!("seat {i} model"), "", &shown, models, cx, move |ws, m: Option<String>, _, _| {
            ws.change_seat(i, |s| s.model = m);
        });
        all = all.child(grid_row("Model", el));

        let efforts = teams.efforts_for(seat);
        if !efforts.is_empty() || seat.effort.is_some() {
            let mut options: Vec<(Option<String>, String)> = vec![(None, "Its default".into())];
            options.extend(efforts.into_iter().map(|e| (Some(e.clone()), e)));
            let shown = seat.effort.clone().unwrap_or_else(|| "Its default".into());
            let el = self.picker(&format!("seat {i} effort"), "", &shown, options, cx, move |ws, e: Option<String>, _, _| {
                ws.change_seat(i, |s| s.effort = e);
            });
            all = all.child(grid_row("Effort", el));
        }
        all
    }

    fn change_seat(&mut self, i: usize, change: impl FnOnce(&mut Seat)) {
        self.change_team(|team, teams| {
            let _ = set_seat(team, i, change, teams);
        });
    }

    pub(crate) fn template_grid(&self, teams: &Teams, picked: Option<&Team>, cx: &Context<Self>) -> Div {
        let p = t();
        let seat_line = |role: &str, on: String| {
            row(6.0)
                .items_start()
                .child(text(MICRO_STRONG, p.ink, role.to_string()).flex_none())
                .child(text(MICRO, p.muted, on).flex_1().min_w_0())
        };
        let cards = teams.templates.iter().map(|tpl| {
            let is_on = picked.is_some_and(|team| tpl.team.has_same_seats(team));
            let mark = if is_on {
                ui::icon(IconName::CircleCheck, 15.0, p.coral).into_any_element()
            } else {
                div()
                    .size(px(14.0))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(c(p.border_strong))
                    .into_any_element()
            };
            let mut el = card()
                .id(eid("template", &tpl.name))
                .w_full()
                .h_full()
                .child(row(6.0).child(line(CARD, p.ink, tpl.title.clone()).flex_1()).child(mark));
            if !tpl.about.is_empty() {
                el = el.child(text(CALLOUT, p.muted, tpl.about.clone()));
            }
            el = el.child(
                column(4.0)
                    .px(px(8.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(c(p.border))
                    .bg(c(p.field_ground))
                    .child(seat_line("lead", tpl.team.lead.runs_on()))
                    .children(tpl.team.helpers.iter().map(|h| seat_line(&h.role, h.runs_on()))),
            );
            if !tpl.why.is_empty() {
                el = el.child(text(MICRO, p.faint, tpl.why.clone()));
            }
            el = el.children(tpl.missing.iter().map(|m| text(MICRO, p.danger, format!("Can't be used here: {m}"))));
            if is_on {
                el = el.border_color(c(p.coral)).bg(c(p.surface).blend(c(p.coral_wash)));
            }
            if tpl.missing.is_empty() {
                let team = tpl.team.clone();
                el.cursor_pointer()
                    .hover(|s| s.border_color(c(if is_on { p.coral } else { p.border_strong })))
                    .on_click(Self::on(cx, move |ws, _, _| {
                        ws.drop_fields("seat:");
                        ws.form.team = Some(team.clone());
                    }))
            } else {
                el.opacity(0.5)
            }
        });
        div().grid().grid_cols(2).gap(px(12.0)).children(cards)
    }

    // ── the team of a project ───────────────────────────────────────────

    /// The team as it is now, before anybody changes it here.
    pub(crate) fn shown_team(&self) -> Option<Team> {
        let place = self.subject()?;
        let key = self.store.keys_of(&place).into_iter().next()?;
        let story = self.store.stories.get(&key)?;
        Some(story.team.clone().unwrap_or_else(|| Team::alone("claude")))
    }

    pub(crate) fn team_page(&mut self, project: &Project, story: Option<&Story>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        self.want_teams(Some(&project.root));
        let all = column(12.0);
        let waiting = |s: String| text(CALLOUT, p.muted, s);
        let teams = match self.store.teams.get(&Some(project.root.clone())).cloned() {
            Some(Ok(teams)) => teams,
            Some(Err(why)) => return all.child(waiting(why)),
            None => return all.child(waiting("Asking which models there are…".into())),
        };
        let Some(story) = story else {
            return all.child(waiting("Reading…".into()));
        };
        let team = self.shown_team().unwrap_or_else(|| Team::alone("claude"));
        let lead = project.lead().filter(|l| project.crew.iter().any(|a| a.name == *l)).map(str::to_string);
        let place = project.place();
        let draft = self.ui.team.as_ref().filter(|(of, _)| *of == place).map(|(_, team)| team.clone());
        let Some(draft) = draft else {
            let mut all = all.child(self.seat_card("Leader", &team.lead, lead, cx));
            for h in &team.helpers {
                all = all.child(self.seat_card(&h.role, h, story.seats.get(&h.role).cloned(), cx));
            }
            if team.helpers.is_empty() {
                all = all.child(text(CALLOUT, p.muted, "No helpers. The leader works on its own."));
            }
            let dir = abbreviate(team.dir.as_deref().unwrap_or(&project.root), &self.home);
            let trust = if team.trust == Some(true) { " and may trust it" } else { "" };
            let change = medium(button("change-team", "Change the team", Kind::Other, cx));
            return all
                .child(text(CAPTION, p.muted, format!("They start in {dir}{trust}.")))
                .child(row(0.0).child(change.on_click(Self::on(cx, move |ws, _, _| {
                    ws.drop_fields("seat:");
                    ws.drop_fields(TEAM_DIR);
                    ws.ui.team = Some((place.clone(), team.clone()));
                }))));
        };

        let is_busy = self.store.busy.contains(&format!("team:{}", project.card.id));
        let fields = self.team_fields(&draft, &teams, window, cx);
        let folder = FolderField {
            hint: &project.root,
            trust: draft.trust.unwrap_or(false),
            is_start: false,
        };
        let folder = self.folder_fields(&folder, window, cx);
        let when = lead.map_or_else(
            || "This is who starts next.".to_string(),
            |l| format!("{l} hears about new helpers when it next looks at the project. A new leader starts only when this one has stopped."),
        );
        let save = button("save-team", if is_busy { "Saving…" } else { "Save" }, Kind::Main, cx);
        let save = medium(enabled(save, !is_busy && draft != team)).on_click(Self::on(cx, move |ws, _, _| {
            if let Some((place, team)) = ws.ui.team.clone() {
                ws.set_team(&place, &team);
            }
        }));
        let cancel = medium(button("cancel-team", "Cancel", Kind::Other, cx)).on_click(Self::on(cx, |ws, _, _| ws.stop_team_edit()));
        let name = self.line(TEMPLATE, "Template name", "", window, cx);
        let can_keep = !self.store.busy.contains(TEMPLATE) && !self.value(TEMPLATE, cx).trim().is_empty();
        let keep = medium(enabled(button("keep-template", "Keep as a template", Kind::Other, cx), can_keep));
        all.child(fields)
            .child(folder)
            .child(text(CAPTION, p.muted, when))
            .child(row(8.0).child(save).child(cancel))
            .child(divider())
            .child(line_field(&name, false, window, cx))
            .child(row(0.0).child(keep.on_click(Self::on(cx, |ws, _, cx| ws.keep_this_template(cx)))))
    }

    fn seat_card(&self, title: &str, s: &Seat, agent: Option<String>, cx: &Context<Self>) -> Div {
        let p = t();
        let mut head = row(8.0).child(heading(title).flex_1());
        if let Some(name) = agent {
            head = head
                .child(link(eid("seat-agent", &name), CAPTION_STRONG, format!("Agent: {name}")).on_click(Self::on(cx, move |ws, _, _| ws.open_agent(&name))));
        }
        let mut all = card().p(px(12.0)).gap(px(4.0)).child(head).child(text(BODY_STRONG, p.ink, s.runs_on()));
        if !s.job.is_empty() {
            all = all.child(text(CAPTION, p.muted, s.job.clone()));
        }
        all
    }

    /// A field of a helper changed. Its name is written as `th` takes it.
    pub(crate) fn seat_typed(&mut self, id: &str, value: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((i, what)) = id.strip_prefix("seat:").and_then(|r| r.split_once(':')) else {
            return;
        };
        let Ok(i) = i.parse::<usize>() else { return };
        if what == "role" {
            let role = role_name(&value);
            self.set(id, &role, window, cx);
            self.change_seat(i, |s| s.role = role);
        } else {
            self.change_seat(i, |s| s.job = value);
        }
    }
}
