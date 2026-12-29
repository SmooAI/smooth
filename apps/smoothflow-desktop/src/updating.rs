//! What the window shows of updates (`smoothflow_desktop::updates`): a row
//! above the sidebar's foot once a new version is here, a card in the settings,
//! and "Check for Updates…" in the menus. Nothing of it exists in a copy that
//! can't update itself.

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::*;

use smoothflow_desktop::install::Installed;
use smoothflow_desktop::own_daemon::OwnDaemon;
use smoothflow_desktop::pages::Page;
use smoothflow_desktop::updates::{Feed, Ready, Start, EVERY};

use crate::ui::{self, *};
use crate::workspace::Workspace;

pub struct Updates {
    feed: Feed,
    installed: Installed,
    daemon: Option<OwnDaemon>,
    state: State,
    checked: Option<Instant>,
}

#[derive(Default)]
enum State {
    #[default]
    Current,
    Checking,
    Downloading(String),
    Ready(Ready),
    Installing,
    Failed(String),
}

impl Updates {
    /// For a copy that our installer made, once there is a key.
    pub fn new(installed: Option<Installed>, daemon: Option<OwnDaemon>) -> Option<Self> {
        Some(Self {
            feed: feed()?,
            installed: installed?,
            daemon,
            state: State::Current,
            checked: None,
        })
    }
}

fn feed() -> Option<Feed> {
    #[cfg(feature = "drive")]
    if let (Ok(url), Ok(key)) = (std::env::var("SMOOTHFLOW_UPDATE_FEED"), std::env::var("SMOOTHFLOW_UPDATE_KEY")) {
        return Feed::local(&url, &key);
    }
    Feed::released()
}

/// Whether the menus offer to look for one.
pub fn are_on() -> bool {
    feed().is_some() && Installed::this().is_some()
}

impl Workspace {
    /// Look again when it is time to.
    pub(crate) fn update_when_due(&mut self, cx: &mut Context<Self>) {
        let is_due = |u: &Updates| u.checked.is_none_or(|at| at.elapsed() >= EVERY) && matches!(u.state, State::Current | State::Failed(_));
        if self.updates.as_ref().is_some_and(is_due) {
            self.look_for_update(cx);
        }
    }

    /// "Check for Updates…": the settings say what comes of it.
    pub(crate) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        self.ui.settings = crate::settings_view::Tab::General;
        self.show_page(Page::Settings);
        self.look_for_update(cx);
        self.changed(cx);
    }

    /// Look for a newer version and fetch it. Installing it is for the person.
    fn look_for_update(&mut self, cx: &mut Context<Self>) {
        let Some(u) = &mut self.updates else { return };
        if !matches!(u.state, State::Current | State::Failed(_)) {
            return;
        }
        u.state = State::Checking;
        u.checked = Some(Instant::now());
        let (feed, installed) = (u.feed.clone(), u.installed.clone());
        cx.spawn(async move |this, cx| {
            let looked = cx.background_spawn({
                let feed = feed.clone();
                async move { feed.check() }
            });
            let found = match looked.await {
                Ok(Some(found)) => found,
                Ok(None) => return Self::now(&this, State::Current, cx),
                Err(why) => return Self::now(&this, State::Failed(why), cx),
            };
            Self::now(&this, State::Downloading(found.version.to_string()), cx);
            let fetched = cx.background_spawn(async move { feed.download(found, &installed) }).await;
            Self::now(&this, fetched.map_or_else(State::Failed, State::Ready), cx);
        })
        .detach();
    }

    fn now(this: &WeakEntity<Self>, state: State, cx: &mut AsyncApp) {
        this.update(cx, |ws, cx| {
            if let Some(u) = &mut ws.updates {
                u.state = state;
            }
            ws.changed(cx);
        })
        .ok();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(u) = &mut self.updates else { return };
        let State::Ready(ready) = std::mem::take(&mut u.state) else { return };
        u.state = State::Installing;
        let (installed, daemon) = (u.installed.clone(), u.daemon.clone());
        cx.spawn(async move |this, cx| {
            let ended = daemon.clone();
            let prepared = cx.background_spawn(async move {
                let start = ready.prepare(&installed)?;
                // The new version starts its own.
                if let Some(d) = ended {
                    d.end();
                }
                Ok(start)
            });
            // Started from the main thread: a new process inherits the signals
            // its thread has blocked, and a Mac's background threads block all.
            match prepared.await.and_then(Start::go) {
                Ok(()) => {
                    this.update(cx, |_, cx| cx.quit()).ok();
                }
                Err(why) => {
                    if let Some(d) = daemon {
                        d.resume();
                    }
                    Self::now(&this, State::Failed(why), cx);
                }
            }
        })
        .detach();
    }

    /// Above the foot of the sidebar, once a new version is here.
    pub(crate) fn update_row(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let p = t();
        let State::Ready(ready) = &self.updates.as_ref()?.state else { return None };
        let restart = small(button("update-now", "Restart", Kind::Other, cx)).on_click(Self::on(cx, |ws, _, cx| ws.install_update(cx)));
        let said = format!("SmoothFlow {}", ready.version);
        let r = row(8.0)
            .id("update")
            .px(px(12.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(c(p.border))
            .child(ui::icon(IconName::CircleArrowUp, 13.0, p.muted))
            .child(line(CAPTION_STRONG, p.ink, said).flex_1())
            .child(restart);
        Some(hint(r, "A new version is ready. Your sessions keep running while SmoothFlow restarts."))
    }

    /// The settings' card.
    pub(crate) fn updates_card(&self, cx: &Context<Self>) -> Option<Div> {
        let p = t();
        let (said, more) = match &self.updates.as_ref()?.state {
            State::Current => ("SmoothFlow is up to date".to_string(), "It looks for new versions by itself.".to_string()),
            State::Checking => ("Looking for a new version…".into(), String::new()),
            State::Downloading(v) => (format!("Getting SmoothFlow {v}…"), "You can go on working.".into()),
            State::Ready(r) => (
                format!("SmoothFlow {} is ready", r.version),
                "Your sessions keep running while SmoothFlow restarts.".into(),
            ),
            State::Installing => ("Restarting…".into(), String::new()),
            State::Failed(why) => ("No new version was installed".into(), why.clone()),
        };
        let control = match &self.updates.as_ref()?.state {
            State::Current | State::Failed(_) => {
                Some(small(button("update-check", "Check Now", Kind::Other, cx)).on_click(Self::on(cx, |ws, _, cx| ws.look_for_update(cx))))
            }
            State::Ready(_) => Some(small(button("update-restart", "Restart", Kind::Main, cx)).on_click(Self::on(cx, |ws, _, cx| ws.install_update(cx)))),
            State::Checking | State::Downloading(_) | State::Installing => None,
        };
        let said = column(2.0)
            .flex_1()
            .min_w_0()
            .child(text(BODY_STRONG, p.ink, said))
            .children((!more.is_empty()).then(|| text(CAPTION, p.muted, more)));
        let card = card().child(row(16.0).child(said).children(control));
        Some(column(10.0).child(text(SECTION, p.ink, "Updates")).child(card))
    }
}
