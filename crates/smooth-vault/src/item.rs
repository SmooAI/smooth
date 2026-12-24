//! What the vault stores: logins, cards and addresses.
//!
//! Two views exist on purpose. [`Item`] holds the secrets and is only ever
//! serialised into an encrypted file. [`ItemSummary`] holds what an agent may
//! see (title, site, username, a card's last four digits) and is what every
//! listing, `--json` output and tool result is built from.

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize as _;

use crate::error::{Result, VaultError};
use crate::origin::Origin;
use crate::totp::Totp;

/// A secret string: wiped on drop and never shown by `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Wrap a value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value. Call only at the point it is handed to the browser.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether the value is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("••••")
    }
}

/// A website login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    /// Username or email. Not secret: shown in listings.
    pub username: String,
    /// Password.
    pub password: Secret,
    /// Authenticator seed, when the site uses app-based two-factor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totp: Option<Totp>,
}

/// A payment card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Name on the card.
    pub holder: String,
    /// Card number, digits only.
    pub number: Secret,
    /// Expiry month, 1 to 12.
    pub exp_month: u8,
    /// Expiry year, four digits.
    pub exp_year: u16,
    /// Security code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cvc: Option<Secret>,
}

impl Card {
    /// Build a card, normalising the number (spaces and dashes dropped) and
    /// the year (`29` means 2029).
    ///
    /// # Errors
    /// [`VaultError::Invalid`] for a number that isn't 12 to 19 digits or
    /// fails the Luhn check, a month outside 1 to 12, or a non-numeric code.
    pub fn new(holder: &str, number: &str, exp_month: u8, exp_year: u16, cvc: Option<&str>) -> Result<Self> {
        let digits: String = number.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        if !(12..=19).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(VaultError::Invalid("card number must be 12 to 19 digits".into()));
        }
        if !luhn(&digits) {
            return Err(VaultError::Invalid("card number fails its check digit (mistyped?)".into()));
        }
        if !(1..=12).contains(&exp_month) {
            return Err(VaultError::Invalid("expiry month must be 1 to 12".into()));
        }
        let exp_year = if exp_year < 100 { 2000 + exp_year } else { exp_year };
        if !(2000..=2100).contains(&exp_year) {
            return Err(VaultError::Invalid("expiry year is out of range".into()));
        }
        let cvc = match cvc.map(str::trim).filter(|c| !c.is_empty()) {
            Some(c) if (3..=4).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit()) => Some(Secret::new(c)),
            Some(_) => return Err(VaultError::Invalid("security code must be 3 or 4 digits".into())),
            None => None,
        };
        Ok(Self {
            holder: holder.trim().to_owned(),
            number: Secret::new(digits),
            exp_month,
            exp_year,
            cvc,
        })
    }

    /// The last four digits, the only part of the number an agent may see.
    #[must_use]
    pub fn last4(&self) -> &str {
        let n = self.number.expose();
        n.get(n.len().saturating_sub(4)..).unwrap_or(n)
    }
}

fn luhn(digits: &str) -> bool {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 1 {
                let doubled = d * 2;
                if doubled > 9 {
                    doubled - 9
                } else {
                    doubled
                }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// A postal address with contact details. Not secret, but personal: it is
/// encrypted at rest like everything else and listed only by city.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Address {
    /// Recipient.
    pub full_name: String,
    /// Street line 1.
    pub line1: String,
    /// Street line 2.
    pub line2: String,
    /// City or town.
    pub city: String,
    /// State, province or region.
    pub region: String,
    /// Zip or postal code.
    pub postal_code: String,
    /// Country.
    pub country: String,
    /// Phone number.
    pub phone: String,
    /// Email.
    pub email: String,
}

/// The kind-specific part of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    /// Website login.
    Login(Login),
    /// Payment card.
    Card(Card),
    /// Address.
    Address(Address),
}

impl Body {
    /// `login`, `card` or `address`.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Login(_) => "login",
            Self::Card(_) => "card",
            Self::Address(_) => "address",
        }
    }
}

/// One stored item, secrets included. Never print or serialise this outside
/// the vault's own encrypted files; use [`Item::summary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// Stable id; also the file name.
    pub id: Uuid,
    /// Human label, e.g. "GitHub".
    pub title: String,
    /// Sites this item may be filled on. Required for a login. A card or
    /// address with none may be offered on any site, because those are
    /// approved by a person each time.
    #[serde(default)]
    pub origins: Vec<Origin>,
    /// Last change, Unix seconds. Decides which copy wins a sync conflict.
    pub updated_at: u64,
    /// The contents.
    #[serde(flatten)]
    pub body: Body,
}

impl Item {
    /// A new item with a fresh id, stamped now.
    ///
    /// # Errors
    /// [`VaultError::Invalid`] when it breaks a rule in [`Self::validate`].
    pub fn new(title: &str, origins: Vec<Origin>, body: Body) -> Result<Self> {
        let mut item = Self {
            id: Uuid::new_v4(),
            title: title.trim().to_owned(),
            origins,
            updated_at: now(),
            body,
        };
        item.origins.sort();
        item.origins.dedup();
        item.validate()?;
        Ok(item)
    }

    /// The rules every stored item meets.
    ///
    /// # Errors
    /// [`VaultError::Invalid`] naming the rule.
    pub fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty() {
            return Err(VaultError::Invalid("title is empty".into()));
        }
        match &self.body {
            Body::Login(login) => {
                if self.origins.is_empty() {
                    return Err(VaultError::Invalid("a login needs at least one site (origin)".into()));
                }
                if login.password.is_empty() {
                    return Err(VaultError::Invalid("password is empty".into()));
                }
            }
            Body::Card(card) => {
                if card.number.is_empty() {
                    return Err(VaultError::Invalid("card number is empty".into()));
                }
            }
            Body::Address(address) => {
                if address.line1.trim().is_empty() {
                    return Err(VaultError::Invalid("address has no street line".into()));
                }
            }
        }
        Ok(())
    }

    /// Whether this item may be filled on a page with this origin.
    #[must_use]
    pub fn allows(&self, origin: &Origin) -> bool {
        if self.origins.is_empty() {
            return !matches!(self.body, Body::Login(_));
        }
        self.origins.contains(origin)
    }

    /// Mark the item changed now.
    pub fn touch(&mut self) {
        self.updated_at = now().max(self.updated_at.saturating_add(1));
    }

    /// The secret-free view.
    #[must_use]
    pub fn summary(&self) -> ItemSummary {
        let (detail, has_totp) = match &self.body {
            Body::Login(login) => (login.username.clone(), login.totp.is_some()),
            Body::Card(card) => (format!("•••• {} exp {:02}/{}", card.last4(), card.exp_month, card.exp_year % 100), false),
            Body::Address(address) => {
                let parts: Vec<&str> = [address.city.as_str(), address.region.as_str(), address.country.as_str()]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect();
                (parts.join(", "), false)
            }
        };
        ItemSummary {
            id: self.id,
            kind: self.body.kind(),
            title: self.title.clone(),
            origins: self.origins.clone(),
            detail,
            has_totp,
            updated_at: self.updated_at,
        }
    }
}

/// What may be shown about an item: enough to pick the right one, nothing
/// that lets anyone use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemSummary {
    /// Item id.
    pub id: Uuid,
    /// `login`, `card` or `address`.
    pub kind: &'static str,
    /// Human label.
    pub title: String,
    /// Sites it may be filled on.
    pub origins: Vec<Origin>,
    /// Username, masked card, or city.
    pub detail: String,
    /// Whether a one-time-code seed is stored.
    pub has_totp: bool,
    /// Last change, Unix seconds.
    pub updated_at: u64,
}

/// Unix seconds now.
#[must_use]
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
pub(crate) mod tests {
    use super::*;

    pub fn login(title: &str, site: &str, user: &str, password: &str) -> Item {
        Item::new(
            title,
            vec![Origin::parse(site).unwrap()],
            Body::Login(Login {
                username: user.into(),
                password: Secret::new(password),
                totp: None,
            }),
        )
        .unwrap()
    }

    pub fn card() -> Item {
        Item::new(
            "Visa",
            vec![],
            Body::Card(Card::new("Ada Lovelace", "4242 4242 4242 4242", 4, 29, Some("123")).unwrap()),
        )
        .unwrap()
    }

    #[test]
    fn a_login_only_allows_its_own_origins() {
        let item = login("GitHub", "github.com", "ada", "hunter2");
        assert!(item.allows(&Origin::parse("https://github.com").unwrap()));
        for other in ["https://gist.github.com", "https://github.com.evil.test", "https://evil.test"] {
            assert!(!item.allows(&Origin::parse(other).unwrap()), "{other}");
        }
    }

    #[test]
    fn a_login_without_an_origin_cannot_exist_or_be_filled() {
        let body = Body::Login(Login {
            username: "a".into(),
            password: Secret::new("p"),
            totp: None,
        });
        assert!(matches!(Item::new("X", vec![], body.clone()), Err(VaultError::Invalid(_))));
        // Even if one were forged on disk, it matches nowhere.
        let forged = Item {
            id: Uuid::new_v4(),
            title: "X".into(),
            origins: vec![],
            updated_at: 1,
            body,
        };
        assert!(!forged.allows(&Origin::parse("https://evil.test").unwrap()));
    }

    #[test]
    fn a_card_with_no_origins_is_offered_anywhere_but_a_pinned_one_is_not() {
        let any = card();
        assert!(any.allows(&Origin::parse("https://shop.example").unwrap()));
        let mut pinned = card();
        pinned.origins = vec![Origin::parse("https://shop.example").unwrap()];
        assert!(pinned.allows(&Origin::parse("https://shop.example").unwrap()));
        assert!(!pinned.allows(&Origin::parse("https://other.example").unwrap()));
    }

    #[test]
    fn empty_titles_passwords_and_street_lines_are_invalid() {
        let site = vec![Origin::parse("a.test").unwrap()];
        let ok = Login {
            username: "u".into(),
            password: Secret::new("p"),
            totp: None,
        };
        assert!(Item::new("  ", site.clone(), Body::Login(ok.clone())).is_err());
        assert!(Item::new(
            "T",
            site,
            Body::Login(Login {
                password: Secret::new(""),
                ..ok
            })
        )
        .is_err());
        assert!(Item::new("Home", vec![], Body::Address(Address::default())).is_err());
    }

    #[test]
    fn card_numbers_are_normalised_and_checked() {
        let card = Card::new(" Ada ", "4242-4242 4242-4242", 4, 29, Some(" 123 ")).unwrap();
        assert_eq!(card.number.expose(), "4242424242424242");
        assert_eq!((card.last4(), card.exp_year, card.holder.as_str()), ("4242", 2029, "Ada"));
        assert_eq!(
            Card::new("A", "378282246310005", 12, 2031, Some("1234")).unwrap().last4(),
            "0005",
            "15-digit Amex"
        );
        assert!(Card::new("A", "4242424242424242", 4, 29, None).unwrap().cvc.is_none());
        assert!(Card::new("A", "4242424242424242", 4, 29, Some("")).unwrap().cvc.is_none());
        for (number, month, year, cvc) in [
            ("4242424242424241", 4, 29, Some("123")),
            ("4242", 4, 29, Some("123")),
            ("4242 4242 4242 424x", 4, 29, Some("123")),
            ("42424242424242424242424", 4, 29, Some("123")),
            ("4242424242424242", 0, 29, Some("123")),
            ("4242424242424242", 13, 29, Some("123")),
            ("4242424242424242", 4, 1999, Some("123")),
            ("4242424242424242", 4, 29, Some("12")),
            ("4242424242424242", 4, 29, Some("abc")),
        ] {
            assert!(Card::new("A", number, month, year, cvc).is_err(), "{number} {month}/{year} {cvc:?}");
        }
    }

    #[test]
    fn summaries_and_debug_output_carry_no_secret() {
        let mut login = login("GitHub", "github.com", "ada@example.com", "hunter2-PASSWORD");
        if let Body::Login(l) = &mut login.body {
            l.totp = Some(Totp::parse("JBSWY3DPEHPK3PXP").unwrap());
        }
        let mut card = card();
        for item in [&mut login, &mut card] {
            // A random id or the time can contain "123" by chance.
            (item.id, item.updated_at) = (Uuid::nil(), 0);
            let shown = format!("{:?}\n{:?}\n{}", item, item.summary(), serde_json::to_string(&item.summary()).unwrap());
            for secret in ["hunter2-PASSWORD", "JBSWY3DPEHPK3PXP", "4242424242424242", "123"] {
                assert!(!shown.contains(secret), "{secret} leaked in {shown}");
            }
        }
        let s = login.summary();
        assert_eq!((s.kind, s.detail.as_str(), s.has_totp), ("login", "ada@example.com", true));
        assert_eq!(card.summary().detail, "•••• 4242 exp 04/29");
    }

    #[test]
    fn the_encrypted_payload_round_trips_every_kind() {
        let address = Item::new(
            "Home",
            vec![],
            Body::Address(Address {
                line1: "1 Main St".into(),
                city: "Leeds".into(),
                country: "UK".into(),
                ..Address::default()
            }),
        )
        .unwrap();
        assert_eq!(address.summary().detail, "Leeds, UK");
        for item in [login("G", "g.test", "u", "p"), card(), address] {
            let json = serde_json::to_vec(&item).unwrap();
            assert_eq!(serde_json::from_slice::<Item>(&json).unwrap(), item);
        }
    }

    #[test]
    fn touch_always_moves_the_timestamp_forward() {
        let mut item = card();
        item.updated_at = u64::MAX - 5;
        item.touch();
        assert_eq!(item.updated_at, u64::MAX - 4);
    }
}
