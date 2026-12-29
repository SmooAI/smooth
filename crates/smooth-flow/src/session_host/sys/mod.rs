//! What the session host needs from the operating system, in one form.
//!
//! | here              | Unix                                | Windows                                   |
//! | ----------------- | ----------------------------------- | ----------------------------------------- |
//! | [`Listener`]      | a socket at mode 0600               | a named pipe only this user can open      |
//! | [`is_mine`]       | the peer's uid                      | the user (SID) of the peer's process      |
//! | [`private_dir`]   | mode 0700                           | an access list with only this user in it  |
//! | [`Child`]         | `waitpid`, `killpg`                 | the process handle, a job object          |
//! | [`detach`]        | `setsid`                            | detached process flags at the spawn       |
//!
//! The rules are the same on both: nobody but this user reaches a host, and a
//! check that can't be made counts as failed.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

/// Only this user may talk to the host. An unknown peer is refused.
#[must_use]
pub fn peer_allowed<T: PartialEq>(peer: Option<&T>, me: &T) -> bool {
    peer == Some(me)
}

/// Whether an access list, as Windows writes it (SDDL), lets `sid` in and
/// nobody else.
///
/// Anything it doesn't fully understand is an error: an entry of another kind,
/// for somebody else, or inherited from the folder above.
///
/// # Errors
/// With what is wrong with it.
#[cfg(any(windows, test))]
pub fn only_for(sddl: &str, sid: &str) -> Result<(), String> {
    let list = sddl.trim().strip_prefix("D:").ok_or("it has no access list")?;
    let start = list.find('(').ok_or("its access list is empty or missing")?;
    let (flags, entries) = list.split_at(start);
    // P: protected, so nothing from the folder above is ever added.
    if !matches!(flags, "P" | "PAI" | "PAR" | "PARAI") {
        return Err(format!("it takes over the access of the folder above ({flags:?})"));
    }
    let entries = entries
        .strip_prefix('(')
        .and_then(|e| e.strip_suffix(')'))
        .ok_or("its access list can't be read")?;
    for entry in entries.split(")(") {
        let fields: Vec<&str> = entry.split(';').collect();
        let [kind, _, _, "", "", who] = fields[..] else {
            return Err(format!("it has an entry this can't judge ({entry})"));
        };
        // `LA` is how Windows shortens the SID of the built-in administrator.
        let is_builtin_admin = who == "LA" && sid.starts_with("S-1-5-21-") && sid.ends_with("-500");
        if kind != "A" || !(who == sid || is_builtin_admin) {
            return Err(format!("somebody else has access to it ({entry})"));
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn only_this_user_is_allowed() {
        assert!(peer_allowed(Some(&501), &501));
        assert!(!peer_allowed(Some(&0), &501), "not even root");
        assert!(!peer_allowed(Some(&502), &501));
        assert!(!peer_allowed(None, &501), "an unknown peer is refused");
    }

    #[test]
    fn an_access_list_for_one_user_only() {
        const ME: &str = "S-1-5-21-1-2-3-1001";
        for ok in [
            "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)",
            "D:PAI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)\r\n",
            "D:PAI(A;;FA;;;S-1-5-21-1-2-3-1001)(A;OICIIO;GA;;;S-1-5-21-1-2-3-1001)",
        ] {
            assert_eq!(only_for(ok, ME), Ok(()), "{ok}");
        }
        for bad in [
            "",
            "D:",
            "D:P",
            "D:NO_ACCESS_CONTROL",
            "O:BAD:P(A;;FA;;;S-1-5-21-1-2-3-1001)",
            // Not protected: the folder above can add somebody.
            "D:(A;OICI;FA;;;S-1-5-21-1-2-3-1001)",
            "D:AI(A;OICIID;FA;;;S-1-5-21-1-2-3-1001)",
            // Somebody else too.
            "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FR;;;WD)",
            "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;S-1-5-21-1-2-3-1001)",
            "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-10010)",
            "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-100)",
            "D:P(A;OICI;FA;;;LA)",
            // Kinds of entry this doesn't judge.
            "D:P(XA;;FA;;;S-1-5-21-1-2-3-1001;(@User.x==1))",
            "D:P(D;;FA;;;S-1-5-21-1-2-3-1001)",
            "D:P(OA;;FA;x;;S-1-5-21-1-2-3-1001)",
            // More after the list.
            "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)S:(ML;;NW;;;LW)",
        ] {
            assert!(only_for(bad, ME).is_err(), "{bad}");
        }
        assert_eq!(only_for("D:P(A;OICI;FA;;;LA)", "S-1-5-21-1-2-3-500"), Ok(()));
    }
}
