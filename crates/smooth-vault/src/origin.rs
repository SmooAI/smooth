//! Web origins, the vault's anti-phishing check.
//!
//! A login is filled only into a page whose origin is exactly one the item
//! lists: same scheme, same host, same port. There is no suffix or wildcard
//! matching, because `accounts.example.com.evil.test` and
//! `example.com@evil.test` exist to defeat exactly that. Parsing is delegated
//! to the `url` crate (the WHATWG algorithm browsers use) so the vault and the
//! browser agree on what a URL's host is.

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::error::{Result, VaultError};

/// A canonical origin: `https://host` or `https://host:port`, lowercase,
/// punycode, default port dropped.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Origin(String);

impl Origin {
    /// Parse what a person types when adding an item: a full URL
    /// (`https://github.com/login`) or a bare host (`github.com`), which means
    /// `https`. Plain `http` is accepted only for this machine (`localhost`,
    /// loopback), since anything else would send the secret in the clear.
    ///
    /// # Errors
    /// [`VaultError::Origin`] for anything that isn't a fillable web origin.
    pub fn parse(input: &str) -> Result<Self> {
        Self::parse_inner(input, false)
    }

    /// Like [`Self::parse`], but a non-local `http://` URL is upgraded to
    /// `https://` instead of refused. For importing old saved logins, where
    /// the stored URL predates the site moving to HTTPS.
    ///
    /// # Errors
    /// [`VaultError::Origin`] for anything that isn't a web origin.
    pub fn parse_upgrading(input: &str) -> Result<Self> {
        Self::parse_inner(input, true)
    }

    /// The origin of a page URL reported by the browser. No bare hosts and no
    /// upgrading: a page really served over `http` stays unmatched.
    ///
    /// # Errors
    /// [`VaultError::Origin`] when the URL has no fillable origin
    /// (`about:blank`, `chrome://`, `file://`, `data:`, …).
    pub fn of_page(url: &str) -> Result<Self> {
        let parsed = Url::parse(url.trim()).map_err(|_| bad(url, "not a URL"))?;
        Self::from_url(&parsed, url, false)
    }

    fn parse_inner(input: &str, upgrade: bool) -> Result<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(bad(input, "empty"));
        }
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_owned()
        } else {
            format!("https://{trimmed}")
        };
        let parsed = Url::parse(&with_scheme).map_err(|_| bad(input, "not a URL"))?;
        Self::from_url(&parsed, input, upgrade)
    }

    fn from_url(url: &Url, input: &str, upgrade: bool) -> Result<Self> {
        let host = url.host().ok_or_else(|| bad(input, "no host"))?;
        let local = is_local(&host);
        let scheme = match url.scheme() {
            "https" => "https",
            "http" if local => "http",
            "http" if upgrade => "https",
            "http" => return Err(bad(input, "plain http is only allowed for localhost")),
            _ => return Err(bad(input, "only https origins can be filled")),
        };
        // An upgraded URL's explicit port belonged to the http service; keep
        // only ports that go with the scheme we ended up with.
        let port = if scheme == url.scheme() { url.port() } else { None };
        let mut out = format!("{scheme}://{host}");
        if let Some(port) = port {
            out.push(':');
            out.push_str(&port.to_string());
        }
        Ok(Self(out))
    }

    /// The canonical text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Host and optional port, without the scheme. For display.
    #[must_use]
    pub fn host_port(&self) -> &str {
        self.0.split_once("://").map_or(self.0.as_str(), |(_, rest)| rest)
    }
}

fn is_local(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => *d == "localhost" || d.ends_with(".localhost"),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

fn bad(input: &str, reason: &'static str) -> VaultError {
    VaultError::Origin {
        input: input.to_owned(),
        reason,
    }
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for Origin {
    type Error = VaultError;
    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}

impl From<Origin> for String {
    fn from(value: Origin) -> Self {
        value.0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    fn o(s: &str) -> String {
        Origin::parse(s).unwrap().as_str().to_owned()
    }

    #[test]
    fn bare_hosts_urls_case_and_default_ports_canonicalise_to_one_form() {
        for input in [
            "github.com",
            "GitHub.com",
            "https://github.com",
            "https://github.com/",
            "https://github.com:443/login?x=1#f",
            "  https://GITHUB.com/session  ",
        ] {
            assert_eq!(o(input), "https://github.com", "{input}");
        }
        assert_eq!(o("https://example.com:8443/a"), "https://example.com:8443");
        assert_eq!(o("example.com:8443"), "https://example.com:8443");
    }

    #[test]
    fn subdomains_ports_and_schemes_are_different_origins() {
        let base = Origin::parse("https://example.com").unwrap();
        for other in [
            "https://www.example.com",
            "https://login.example.com",
            "https://example.com:8443",
            "https://example.co",
        ] {
            assert_ne!(base, Origin::parse(other).unwrap(), "{other}");
        }
    }

    #[test]
    fn look_alike_urls_resolve_to_the_attacker_host_not_the_victim() {
        let real = Origin::parse("https://github.com").unwrap();
        for (phish, actual) in [
            ("https://github.com@evil.test/login", "https://evil.test"),
            ("https://github.com:pw@evil.test/", "https://evil.test"),
            ("https://github.com.evil.test/", "https://github.com.evil.test"),
            ("https://evil.test/github.com", "https://evil.test"),
            ("https://evil.test/?u=https://github.com", "https://evil.test"),
            ("https://evil.test#@github.com", "https://evil.test"),
            ("https://github.com\\@evil.test/", "https://github.com"),
        ] {
            let got = Origin::of_page(phish).unwrap();
            assert_eq!(got.as_str(), actual, "{phish}");
            assert_eq!(got == real, actual == "https://github.com", "{phish}");
        }
    }

    #[test]
    fn unicode_hosts_become_punycode_so_homographs_do_not_match() {
        // Cyrillic "а" in place of Latin "a".
        let homograph = Origin::parse("https://pаypal.com").unwrap();
        assert!(homograph.as_str().starts_with("https://xn--"), "{homograph}");
        assert_ne!(homograph, Origin::parse("https://paypal.com").unwrap());
    }

    #[test]
    fn plain_http_is_local_only() {
        assert_eq!(o("http://localhost:3000/x"), "http://localhost:3000");
        assert_eq!(o("http://127.0.0.1:8080"), "http://127.0.0.1:8080");
        assert_eq!(o("http://[::1]:9000"), "http://[::1]:9000");
        assert_eq!(o("http://app.localhost"), "http://app.localhost");
        for remote in [
            "http://example.com",
            "http://192.168.1.10",
            "http://localhost.evil.test",
            "http://127.0.0.1.evil.test",
        ] {
            assert!(Origin::parse(remote).is_err(), "{remote}");
            assert!(Origin::of_page(remote).is_err(), "{remote}");
        }
    }

    #[test]
    fn importing_upgrades_remote_http_and_drops_its_port() {
        assert_eq!(Origin::parse_upgrading("http://example.com/login").unwrap().as_str(), "https://example.com");
        assert_eq!(Origin::parse_upgrading("http://example.com:8080/").unwrap().as_str(), "https://example.com");
        assert_eq!(Origin::parse_upgrading("http://localhost:3000").unwrap().as_str(), "http://localhost:3000");
    }

    #[test]
    fn pages_without_a_web_origin_are_refused() {
        for url in [
            "about:blank",
            "chrome://newtab/",
            "chrome-extension://abc/popup.html",
            "file:///etc/passwd",
            "data:text/html,<input>",
            "javascript:alert(1)",
            "ftp://example.com",
            "",
            "github.com",
        ] {
            assert!(Origin::of_page(url).is_err(), "{url}");
        }
        for input in ["", "   ", "ftp://example.com", "https://", "file:///x"] {
            assert!(Origin::parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn serde_round_trips_and_rejects_a_tampered_stored_origin() {
        let origin = Origin::parse("github.com").unwrap();
        let json = serde_json::to_string(&origin).unwrap();
        assert_eq!(json, "\"https://github.com\"");
        assert_eq!(serde_json::from_str::<Origin>(&json).unwrap(), origin);
        assert!(serde_json::from_str::<Origin>("\"http://example.com\"").is_err());
        assert_eq!(origin.host_port(), "github.com");
    }
}
