//! Time-based one-time codes (RFC 6238), so a stored authenticator seed can
//! answer a two-factor prompt without a hand-off to the user's phone.
//!
//! The seed is as sensitive as the password it protects, so it lives inside
//! the encrypted item and is synced with it.

use data_encoding::BASE32_NOPAD;
use hmac::Hmac;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use url::Url;

use crate::error::{Result, VaultError};
use crate::item::Secret;

/// HMAC hash a seed was issued for. Nearly every site uses SHA-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Algorithm {
    /// HMAC-SHA-1.
    #[default]
    Sha1,
    /// HMAC-SHA-256.
    Sha256,
    /// HMAC-SHA-512.
    Sha512,
}

/// An authenticator seed and its parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totp {
    /// Base32 seed, uppercase, no padding or spaces.
    seed: Secret,
    /// Hash.
    #[serde(default)]
    pub algorithm: Algorithm,
    /// Code length, 6 to 8.
    pub digits: u8,
    /// Seconds a code is valid for.
    pub period: u32,
}

impl Totp {
    /// Parse what a site shows at enrolment: either the bare base32 seed
    /// (spaces, dashes, lowercase and `=` padding tolerated) or the
    /// `otpauth://totp/...` URI behind the QR code.
    ///
    /// # Errors
    /// [`VaultError::Totp`] for anything else, including HOTP URIs.
    pub fn parse(input: &str) -> Result<Self> {
        let trimmed = input.trim();
        if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
            return Self::from_uri(trimmed);
        }
        Self::new(trimmed, Algorithm::Sha1, 6, 30)
    }

    /// Build from parts, validating each.
    ///
    /// # Errors
    /// [`VaultError::Totp`] when the seed isn't base32 or a parameter is out of range.
    pub fn new(seed: &str, algorithm: Algorithm, digits: u8, period: u32) -> Result<Self> {
        let cleaned: String = seed
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if cleaned.is_empty() {
            return Err(VaultError::Totp("empty seed"));
        }
        let bytes = BASE32_NOPAD.decode(cleaned.as_bytes()).map_err(|_| VaultError::Totp("seed is not base32"))?;
        if bytes.is_empty() {
            return Err(VaultError::Totp("empty seed"));
        }
        if !(6..=8).contains(&digits) {
            return Err(VaultError::Totp("digits must be 6 to 8"));
        }
        if period == 0 || period > 300 {
            return Err(VaultError::Totp("period must be 1 to 300 seconds"));
        }
        Ok(Self {
            seed: Secret::new(cleaned),
            algorithm,
            digits,
            period,
        })
    }

    fn from_uri(uri: &str) -> Result<Self> {
        let url = Url::parse(uri).map_err(|_| VaultError::Totp("malformed otpauth URI"))?;
        if url.host_str() != Some("totp") {
            return Err(VaultError::Totp("only otpauth://totp is supported"));
        }
        let mut seed = None;
        let mut algorithm = Algorithm::Sha1;
        let mut digits = 6_u8;
        let mut period = 30_u32;
        for (key, value) in url.query_pairs() {
            match key.to_ascii_lowercase().as_str() {
                "secret" => seed = Some(value.into_owned()),
                "algorithm" => {
                    algorithm = match value.to_ascii_uppercase().as_str() {
                        "SHA1" => Algorithm::Sha1,
                        "SHA256" => Algorithm::Sha256,
                        "SHA512" => Algorithm::Sha512,
                        _ => return Err(VaultError::Totp("unknown algorithm")),
                    };
                }
                "digits" => digits = value.parse().map_err(|_| VaultError::Totp("digits is not a number"))?,
                "period" => period = value.parse().map_err(|_| VaultError::Totp("period is not a number"))?,
                _ => {}
            }
        }
        Self::new(&seed.ok_or(VaultError::Totp("otpauth URI has no secret"))?, algorithm, digits, period)
    }

    /// The code valid at `unix_seconds`.
    #[must_use]
    pub fn code_at(&self, unix_seconds: u64) -> String {
        // The seed was validated as base32 when the value was built.
        let key = BASE32_NOPAD.decode(self.seed.expose().as_bytes()).unwrap_or_default();
        let counter = (unix_seconds / u64::from(self.period)).to_be_bytes();
        let mac = match self.algorithm {
            Algorithm::Sha1 => mac::<Hmac<Sha1>>(&key, &counter),
            Algorithm::Sha256 => mac::<Hmac<Sha256>>(&key, &counter),
            Algorithm::Sha512 => mac::<Hmac<Sha512>>(&key, &counter),
        };
        // RFC 4226 dynamic truncation.
        let offset = usize::from(mac.last().copied().unwrap_or(0) & 0x0f);
        let word = mac
            .get(offset..offset + 4)
            .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) & 0x7fff_ffff);
        let code = word % 10_u32.pow(u32::from(self.digits));
        format!("{code:0width$}", width = usize::from(self.digits))
    }

    /// Seconds the code at `unix_seconds` remains valid, 1 to `period`.
    #[must_use]
    pub fn seconds_left(&self, unix_seconds: u64) -> u32 {
        let period = u64::from(self.period);
        u32::try_from(period - unix_seconds % period).unwrap_or(self.period)
    }
}

fn mac<M: hmac::Mac + hmac::digest::KeyInit>(key: &[u8], counter: &[u8]) -> Vec<u8> {
    // HMAC accepts a key of any length, so this cannot fail.
    <M as hmac::Mac>::new_from_slice(key).map_or_else(
        |_| Vec::new(),
        |mut m| {
            m.update(counter);
            m.finalize().into_bytes().to_vec()
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    fn seed(ascii: &str) -> String {
        BASE32_NOPAD.encode(ascii.as_bytes())
    }

    #[test]
    fn rfc_6238_appendix_b_vectors() {
        // (time, SHA1, SHA256, SHA512), each with the RFC's own seed per hash.
        let cases = [
            (59_u64, "94287082", "46119246", "90693936"),
            (1_111_111_109, "07081804", "68084774", "25091201"),
            (1_111_111_111, "14050471", "67062674", "99943326"),
            (1_234_567_890, "89005924", "91819424", "93441116"),
            (2_000_000_000, "69279037", "90698825", "38618901"),
            (20_000_000_000, "65353130", "77737706", "47863826"),
        ];
        let s1 = Totp::new(&seed("12345678901234567890"), Algorithm::Sha1, 8, 30).unwrap();
        let s256 = Totp::new(&seed("12345678901234567890123456789012"), Algorithm::Sha256, 8, 30).unwrap();
        let s512 = Totp::new(
            &seed("1234567890123456789012345678901234567890123456789012345678901234"),
            Algorithm::Sha512,
            8,
            30,
        )
        .unwrap();
        for (t, a, b, c) in cases {
            assert_eq!(s1.code_at(t), a, "sha1 @ {t}");
            assert_eq!(s256.code_at(t), b, "sha256 @ {t}");
            assert_eq!(s512.code_at(t), c, "sha512 @ {t}");
        }
    }

    #[test]
    fn six_digit_codes_keep_leading_zeros_and_change_each_period() {
        let totp = Totp::parse(&seed("12345678901234567890")).unwrap();
        assert_eq!(totp.code_at(59), "287082");
        assert_eq!(totp.code_at(1_111_111_109), "081804", "leading zero kept");
        assert_eq!(totp.code_at(30), totp.code_at(59));
        assert_ne!(totp.code_at(59), totp.code_at(60));
        assert_eq!(totp.seconds_left(0), 30);
        assert_eq!(totp.seconds_left(59), 1);
    }

    #[test]
    fn seeds_are_normalised_from_how_sites_display_them() {
        let canonical = Totp::parse("JBSWY3DPEHPK3PXP").unwrap();
        for shown in ["jbsw y3dp ehpk 3pxp", "JBSW-Y3DP-EHPK-3PXP", " JBSWY3DPEHPK3PXP== ", "jbswy3dpehpk3pxp"] {
            assert_eq!(Totp::parse(shown).unwrap(), canonical, "{shown}");
        }
    }

    #[test]
    fn otpauth_uris_carry_their_parameters() {
        let totp = Totp::parse("otpauth://totp/Example:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example&algorithm=SHA256&digits=8&period=60").unwrap();
        assert_eq!((totp.algorithm, totp.digits, totp.period), (Algorithm::Sha256, 8, 60));
        let plain = Totp::parse("OTPAUTH://totp/x?secret=jbswy3dpehpk3pxp").unwrap();
        assert_eq!(plain, Totp::parse("JBSWY3DPEHPK3PXP").unwrap());
    }

    #[test]
    fn bad_input_is_refused() {
        for bad in [
            "",
            "   ",
            "not base32 !!!",
            "01189998",
            "otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP&counter=1",
            "otpauth://totp/x",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&algorithm=MD5",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=nine",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=12",
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=0",
        ] {
            assert!(Totp::parse(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn debug_output_never_shows_the_seed() {
        let printed = format!("{:?}", Totp::parse("JBSWY3DPEHPK3PXP").unwrap());
        assert!(!printed.contains("JBSWY3DPEHPK3PXP"), "{printed}");
    }
}
