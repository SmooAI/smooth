//! Shares `GET /api/flow/phone` on the tailnet, and nothing else (SMOODEV-4311).
//!
//! `tailscale.serve` publishes the whole daemon, web page and token included.
//! Phones need far less: their one socket, which turns away everyone who isn't
//! paired. So `tailscale.phones` serves just that path on its own port, where
//! every other path is a 404. The SmoothFlow app's own daemon uses this next to
//! a Big Smooth that may hold `:443`.
//!
//! Switched live by `PUT /api/flow/phones` (Settings ▸ Phones) and at startup by
//! the setting. Tailnet-private: never `tailscale funnel`.

use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::sync::Mutex;

use crate::flow_e2e::PairingState;
use crate::tailscale::{cli, node_url, with_port};

/// The `th settings` key.
pub const SETTING_KEY: &str = "tailscale.phones";

/// The path that is shared. Same as the route in `flow_phone_route`.
const PATH: &str = "/api/flow/phone";

/// The tailnet port. Not 443 or 8443: a whole-daemon share can be there, and a
/// path handler on its port would take its phones away. The SmoothFlow app's
/// daemon and Big Smooth read the same setting on the same machine, so each has
/// its own.
const fn https_port(app: bool) -> u16 {
    if app {
        8447
    } else {
        8448
    }
}

/// `tailscale serve` waits for the person when HTTPS isn't allowed on the
/// tailnet yet, so it gets a limit.
const PATIENCE: Duration = Duration::from_secs(12);

/// Why phones can't be reached, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    /// Where they can fix it, when Tailscale said so.
    pub help_url: Option<String>,
}

impl Refusal {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            help_url: None,
        }
    }
}

fn on_args(local_port: u16, https_port: u16) -> Vec<String> {
    vec![
        "serve".into(),
        "--bg".into(),
        format!("--https={https_port}"),
        format!("--set-path={PATH}"),
        format!("http://127.0.0.1:{local_port}{PATH}"),
    ]
}

fn off_args(https_port: u16) -> Vec<String> {
    vec!["serve".into(), format!("--https={https_port}"), format!("--set-path={PATH}"), "off".into()]
}

/// What Tailscale printed, as a reason. It names a login.tailscale.com page when
/// the tailnet has to allow HTTPS first.
fn refusal(output: &str) -> Refusal {
    let help_url = output
        .split_whitespace()
        .find(|w| w.starts_with("https://login.tailscale.com/"))
        .map(ToString::to_string);
    let message = if help_url.is_some() {
        "Your tailnet has to allow this once.".to_string()
    } else {
        output
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map_or_else(|| "Tailscale didn't answer.".to_string(), |l| format!("Tailscale said: {l}"))
    };
    Refusal { message, help_url }
}

async fn tailscale(args: Vec<String>) -> Result<(), Refusal> {
    let mut child = tokio::process::Command::new(cli())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Refusal::new("Tailscale isn't installed on this computer."))?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    // On a timeout the buffers keep what was printed, which is the useful part.
    let finished = tokio::time::timeout(PATIENCE, async {
        let read_out = async {
            if let Some(mut s) = stdout {
                let _ = s.read_to_end(&mut out).await;
            }
        };
        let read_err = async {
            if let Some(mut s) = stderr {
                let _ = s.read_to_end(&mut err).await;
            }
        };
        tokio::join!(read_out, read_err);
        child.wait().await
    })
    .await;
    if matches!(finished, Ok(Ok(status)) if status.success()) {
        return Ok(());
    }
    err.extend(out);
    Err(refusal(&String::from_utf8_lossy(&err)))
}

/// The switch.
pub struct PhoneShare {
    pairing: Arc<PairingState>,
    /// The daemon's port, known once it listens.
    port: OnceLock<u16>,
    https_port: u16,
    on: Mutex<bool>,
}

impl PhoneShare {
    pub fn new(pairing: Arc<PairingState>) -> Self {
        Self {
            pairing,
            port: OnceLock::new(),
            https_port: https_port(crate::flow_addr::launched_by_app(
                std::env::var(crate::flow_addr::APP_PARENT_ENV).ok().as_deref(),
            )),
            on: Mutex::new(false),
        }
    }

    /// The daemon listens on `port` now; share right away if the setting says so
    /// and the whole daemon isn't shared already.
    pub async fn ready(&self, port: u16) {
        let _ = self.port.set(port);
        if !self.pairing.is_all_shared() && smooth_policy::settings::raw(SETTING_KEY).as_deref() == Some("true") {
            if let Err(e) = self.turn_on().await {
                tracing::warn!(reason = %e.message, "phones can't come over the tailnet");
            }
        }
    }

    /// Whether this switch is on (not: whether the whole daemon is shared).
    pub async fn is_on(&self) -> bool {
        *self.on.lock().await
    }

    pub async fn turn_on(&self) -> Result<(), Refusal> {
        let mut on = self.on.lock().await;
        if *on {
            return Ok(());
        }
        let port = *self.port.get().ok_or_else(|| Refusal::new("Still starting. Try again in a moment."))?;
        let url = tokio::task::spawn_blocking(node_url)
            .await
            .ok()
            .flatten()
            .ok_or_else(|| Refusal::new("Tailscale isn't running on this computer. Install or open it, sign in, then try again."))?;
        tailscale(on_args(port, self.https_port)).await?;
        let url = with_port(url, self.https_port);
        tracing::info!(%url, "phones can come over the tailnet");
        self.pairing.set_phone_address(Some(url));
        *on = true;
        drop(on);
        Ok(())
    }

    pub async fn turn_off(&self) {
        let mut on = self.on.lock().await;
        self.pairing.set_phone_address(None);
        if std::mem::take(&mut *on) {
            if let Err(e) = tailscale(off_args(self.https_port)).await {
                tracing::warn!(reason = %e.message, "could not end the phones' tailnet share");
            }
        }
        drop(on);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::flow_e2e::tests::state;

    #[test]
    fn only_the_phone_path_is_shared_and_only_it_is_ended() {
        assert_eq!(
            on_args(4400, https_port(true)),
            [
                "serve",
                "--bg",
                "--https=8447",
                "--set-path=/api/flow/phone",
                "http://127.0.0.1:4400/api/flow/phone"
            ]
        );
        assert_eq!(off_args(https_port(true)), ["serve", "--https=8447", "--set-path=/api/flow/phone", "off"]);
        assert_ne!(https_port(true), https_port(false), "two daemons on one machine");
        // Never public, never the whole config.
        assert!(!on_args(1, 2).iter().chain(&off_args(2)).any(|a| a == "funnel" || a == "reset"));
    }

    #[test]
    fn a_refusal_carries_the_page_that_fixes_it() {
        let r = refusal("\nServe is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/serve?node=abc\n");
        assert_eq!(r.help_url.as_deref(), Some("https://login.tailscale.com/f/serve?node=abc"));
        assert_eq!(refusal("error: no perms\nmore").message, "Tailscale said: error: no perms");
        assert_eq!(refusal("see https://evil.example/x").help_url, None);
        assert_eq!(refusal("").message, "Tailscale didn't answer.");
    }

    #[tokio::test]
    async fn off_until_the_daemon_listens() {
        let pairing = Arc::new(state());
        let share = PhoneShare::new(pairing.clone());
        assert!(share.turn_on().await.unwrap_err().message.contains("Still starting"));
        assert!(!share.is_on().await);
        assert_eq!(pairing.direct(), None);
    }
}
