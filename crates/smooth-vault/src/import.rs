//! Importing a LastPass CSV export.
//!
//! LastPass writes one row per entry with the columns
//! `url,username,password,totp,extra,name,grouping,fav`. Logins are ordinary
//! rows. Everything else (cards, addresses, free-text notes) is a "secure
//! note": the url is the placeholder `http://sn` and the fields are packed
//! into `extra` as `Label:Value` lines under a `NoteType:` header.
//!
//! The export is plaintext, so the caller should tell the user to delete it
//! once imported. Nothing here echoes a secret: a skipped row is reported by
//! line and name only.

use std::collections::HashMap;
use std::io::Read;

use crate::error::{Result, VaultError};
use crate::item::{Address, Body, Card, Item, Login, Secret};
use crate::origin::Origin;
use crate::totp::Totp;

const NOTE_URL: &str = "http://sn";

/// A row that was not imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Line in the file, header being line 1.
    pub line: u64,
    /// The entry's name.
    pub name: String,
    /// Why.
    pub reason: String,
}

/// Result of reading an export. Nothing is stored until the caller `put`s the items.
#[derive(Debug, Default)]
pub struct Imported {
    /// Items ready to store.
    pub items: Vec<Item>,
    /// Rows left out, with reasons.
    pub skipped: Vec<Skipped>,
}

/// Parse a LastPass CSV export.
///
/// # Errors
/// [`VaultError::Import`] when the file isn't a LastPass export (no `url`,
/// `password` and `name` columns) or isn't readable CSV.
pub fn lastpass(reader: impl Read) -> Result<Imported> {
    let mut csv = csv::ReaderBuilder::new().flexible(true).from_reader(reader);
    let headers = csv.headers().map_err(|e| VaultError::Import(e.to_string()))?.clone();
    let column: HashMap<String, usize> = headers.iter().enumerate().map(|(i, h)| (h.trim().to_ascii_lowercase(), i)).collect();
    for required in ["url", "password", "name"] {
        if !column.contains_key(required) {
            return Err(VaultError::Import(format!("not a LastPass export: no `{required}` column")));
        }
    }
    let mut out = Imported::default();
    for record in csv.records() {
        let record = record.map_err(|e| VaultError::Import(e.to_string()))?;
        let field = |name: &str| column.get(name).and_then(|i| record.get(*i)).unwrap_or("").trim();
        let line = record.position().map_or(0, csv::Position::line);
        let name = field("name");
        match row(field("url"), field("username"), field("password"), field("totp"), field("extra"), name) {
            Ok(item) => out.items.push(item),
            Err(reason) => {
                let shown = if name.is_empty() { "(unnamed)" } else { name };
                out.skipped.push(Skipped {
                    line,
                    name: shown.to_owned(),
                    reason,
                });
            }
        }
    }
    Ok(out)
}

fn row(url: &str, username: &str, password: &str, totp: &str, extra: &str, name: &str) -> std::result::Result<Item, String> {
    if url == NOTE_URL {
        return note(name, extra);
    }
    if password.is_empty() {
        return Err("no password".into());
    }
    let origin = Origin::parse_upgrading(url).map_err(|_| "no usable website address".to_owned())?;
    // A bad authenticator seed shouldn't cost the user the password.
    let totp = if totp.is_empty() { None } else { Totp::parse(totp).ok() };
    let title = if name.is_empty() { origin.host_port().to_owned() } else { name.to_owned() };
    Item::new(
        &title,
        vec![origin],
        Body::Login(Login {
            username: username.to_owned(),
            password: Secret::new(password),
            totp,
        }),
    )
    .map_err(|e| e.to_string())
}

fn note(name: &str, extra: &str) -> std::result::Result<Item, String> {
    let fields: HashMap<String, &str> = extra
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim()))
        .collect();
    let get = |key: &str| fields.get(key).copied().unwrap_or("");
    match get("notetype").to_ascii_lowercase().as_str() {
        "credit card" => {
            let (month, year) = expiry(get("expiration date")).ok_or("card has no readable expiry date")?;
            let card = Card::new(get("name on card"), get("number"), month, year, Some(get("security code"))).map_err(|e| e.to_string())?;
            Item::new(name, vec![], Body::Card(card)).map_err(|e| e.to_string())
        }
        "address" => {
            let full_name = [get("first name"), get("middle name"), get("last name")]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let address = Address {
                full_name,
                line1: get("address 1").to_owned(),
                line2: [get("address 2"), get("address 3")]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(", "),
                city: get("city / town").to_owned(),
                region: get("state").to_owned(),
                postal_code: get("zip / postal code").to_owned(),
                country: get("country").to_owned(),
                phone: phone(get("phone")),
                email: get("email address").to_owned(),
            };
            Item::new(name, vec![], Body::Address(address)).map_err(|e| e.to_string())
        }
        "" => Err("secure note (free text is not imported)".into()),
        other => Err(format!("secure note of type `{other}` is not imported")),
    }
}

/// LastPass writes expiry as `April,2029`; hand-edited notes use `04/29`,
/// `04/2029` or `2029-04`.
fn expiry(text: &str) -> Option<(u8, u16)> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let (a, b) = text.split_once([',', '/', '-'])?;
    let (a, b) = (a.trim(), b.trim());
    let month_of = |s: &str| {
        s.parse::<u8>().ok().or_else(|| {
            let lower = s.to_ascii_lowercase();
            MONTHS.iter().position(|m| lower.starts_with(m)).and_then(|i| u8::try_from(i + 1).ok())
        })
    };
    // `2029-04` puts the year first.
    if a.len() == 4 && a.bytes().all(|c| c.is_ascii_digit()) {
        return Some((month_of(b)?, a.parse().ok()?));
    }
    Some((month_of(a)?, b.parse().ok()?))
}

/// LastPass stores a phone as `{"num":"15551234567","ext":"","cc3l":"USA"}`.
fn phone(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| v.get("num").and_then(serde_json::Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| raw.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    const EXPORT: &str = r#"url,username,password,totp,extra,name,grouping,fav
https://github.com/login,ada@example.com,"hunter2,with comma",JBSWY3DPEHPK3PXP,,GitHub,Work,0
http://old-forum.example/login.php,ada,forum-pass,,"a note
on two lines",Old Forum,,0
https://accounts.example.com:8443/signin,ada,p3,not-a-seed!,,,Personal,1
http://sn,,,,"NoteType:Credit Card
Language:en-US
Name on Card:Ada Lovelace
Type:Visa
Number:4242424242424242
Security Code:123
Start Date:,
Expiration Date:April,2029
Notes:",Personal Visa,Cards,0
http://sn,,,,"NoteType:Address
Language:en-US
Title:ms
First Name:Ada
Middle Name:
Last Name:Lovelace
Address 1:1 Main St
Address 2:Flat 2
City / Town:Leeds
State:West Yorkshire
Zip / Postal Code:LS1 1AA
Country:United Kingdom
Email Address:ada@example.com
Phone:{""num"":""441134960000"",""ext"":"""",""cc3l"":""GBR""}",Home,,0
http://sn,,,,just some free text,Wifi notes,,0
http://sn,,,,"NoteType:Bank Account
Account Number:12345678",Savings,,0
http://sn,,,,"NoteType:Credit Card
Number:4242424242424241
Expiration Date:April,2029",Mistyped card,,0
https://nopass.example,ada,,,,No Password,,0
,ada,orphan-pass,,,No Url,,0
"#;

    #[test]
    fn a_real_shaped_export_imports_logins_cards_and_addresses() {
        let got = lastpass(EXPORT.as_bytes()).unwrap();
        let titles: Vec<&str> = got.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["GitHub", "Old Forum", "accounts.example.com:8443", "Personal Visa", "Home"]);

        let Body::Login(github) = &got.items[0].body else { panic!("login") };
        assert_eq!(github.username, "ada@example.com");
        assert_eq!(github.password.expose(), "hunter2,with comma", "quoted commas survive");
        assert_eq!(github.totp, Some(Totp::parse("JBSWY3DPEHPK3PXP").unwrap()));
        assert_eq!(got.items[0].origins[0].as_str(), "https://github.com");

        assert_eq!(got.items[1].origins[0].as_str(), "https://old-forum.example", "old http logins are upgraded");
        assert_eq!(got.items[2].origins[0].as_str(), "https://accounts.example.com:8443");
        let Body::Login(bad_seed) = &got.items[2].body else { panic!("login") };
        assert!(bad_seed.totp.is_none(), "an unreadable seed is dropped, the login kept");

        let Body::Card(card) = &got.items[3].body else { panic!("card") };
        assert_eq!(
            (card.holder.as_str(), card.last4(), card.exp_month, card.exp_year),
            ("Ada Lovelace", "4242", 4, 2029)
        );
        assert_eq!(card.cvc.as_ref().unwrap().expose(), "123");

        let Body::Address(home) = &got.items[4].body else { panic!("address") };
        assert_eq!(
            (home.full_name.as_str(), home.line1.as_str(), home.line2.as_str()),
            ("Ada Lovelace", "1 Main St", "Flat 2")
        );
        assert_eq!(
            (home.city.as_str(), home.postal_code.as_str(), home.phone.as_str()),
            ("Leeds", "LS1 1AA", "441134960000")
        );
    }

    #[test]
    fn skipped_rows_say_why_without_repeating_any_secret() {
        let got = lastpass(EXPORT.as_bytes()).unwrap();
        let skipped: Vec<(&str, &str)> = got.skipped.iter().map(|s| (s.name.as_str(), s.reason.as_str())).collect();
        assert_eq!(
            skipped,
            [
                ("Wifi notes", "secure note (free text is not imported)"),
                ("Savings", "secure note of type `bank account` is not imported"),
                ("Mistyped card", "invalid item: card number fails its check digit (mistyped?)"),
                ("No Password", "no password"),
                ("No Url", "no usable website address"),
            ]
        );
        assert!(got.skipped.iter().all(|s| s.line > 1), "every skip carries its line");
        let report = format!("{:?}", got.skipped);
        for secret in ["orphan-pass", "4242424242424241", "12345678"] {
            assert!(!report.contains(secret), "{secret} leaked into the skip report");
        }
    }

    #[test]
    fn files_that_are_not_lastpass_exports_are_refused() {
        for bad in ["", "name,login,secret\nx,y,z\n", "just some text"] {
            assert!(matches!(lastpass(bad.as_bytes()), Err(VaultError::Import(_))), "{bad:?}");
        }
        let empty = lastpass("url,username,password,totp,extra,name,grouping,fav\n".as_bytes()).unwrap();
        assert!(empty.items.is_empty() && empty.skipped.is_empty());
    }

    #[test]
    fn columns_are_found_by_name_not_position() {
        let reordered = "name,password,url,username\nSite,pw,https://site.test,me\n";
        let got = lastpass(reordered.as_bytes()).unwrap();
        assert_eq!(got.items.len(), 1);
        assert_eq!(got.items[0].summary().detail, "me");
    }

    #[test]
    fn expiry_dates_in_every_common_shape() {
        for (text, want) in [
            ("April,2029", Some((4, 2029))),
            ("Sept,2031", Some((9, 2031))),
            ("04/29", Some((4, 29))),
            ("4/2029", Some((4, 2029))),
            ("2029-04", Some((4, 2029))),
            ("12 / 2030", Some((12, 2030))),
            ("", None),
            (",", None),
            ("Smarch,2029", None),
            ("April", None),
        ] {
            assert_eq!(expiry(text), want, "{text:?}");
        }
    }
}
