# ADR-020: The vault lives in SmoothFlow Guard, and Touch ID opens it

#decision

**Date**: 2026-12
**Status**: Accepted
**Supersedes**: parts 2 and 3 of [[ADR-015-smooth-vault]] (the broker in the daemon, the approver in the menu bar) and its "Touch ID and the Keychain" section. The threat model, the item format, exact-origin matching and "fill, never reveal" stand.

---

## Context

ADR-015 put the vault's open key in `smooth-daemon`. Agents run as the same user as the daemon, start from it, and can read its token, so the one process they are closest to would have held every password. The `th` binary also couldn't have a Keychain item or a Secure Enclave key of its own, which made a passphrase the root of trust.

SmoothFlow for Mac is signed and notarized. SmoothFlow Guard, the small separate app that uses other apps for agents, starts nothing and lends nothing: agents don't inherit its rights, the hardened runtime keeps other programs from loading code into it, and it has a panel that only it can answer.

What we measured before deciding, with a signed test app: the Secure Enclave makes a key that needs a finger for every use; a signed app's Keychain item can't be read by another program without macOS asking the person, and stays readable after an update of the same app; a copy of the key's blob in a file could be used by another program, so it must never be in a file.

## Decision

**The Guard holds the vault.** It keeps the key, asks the person, and fills. The daemon, `th` and the agent never have a password in memory.

1. **Key.** A random vault key encrypts the items, as in ADR-015. On this Mac it is wrapped to a Secure Enclave key that needs Touch ID for every use and dies when the enrolled fingerprints change. The wrapped key is in the Guard's Keychain, not in a file.
2. **Recovery code.** The other way in is a code of 160 random bits, shown once. Because it is random and long, HKDF-SHA256 derives the wrapping key (`algorithm = "hkdf-sha256"` in `vault.toml`). `th vault` opens both that and a passphrase; the Guard opens only the code, so far.
3. **Yes is a finger.** The question names the agent, the site and the login. A yes lets that agent use that login on that site for an hour. Only that login stays decrypted, and locking the screen or sleep ends every yes. A no holds for ten minutes.
4. **The browser gets a sealed box.** The extension has a P-256 key that can't be exported. The Guard encrypts the values for that key (ECDH, HKDF, AES-GCM), so `th` and the native-messaging socket, which agents can reach, carry something they can't open. A new browser is connected once by typing the code its popup shows into the Guard's window, plus a finger.
5. **The extension picks the fields and seals the page.** An agent names a tab, not a field: it could name a comment box. The box is good for one document, once, for three minutes. Before the values are written the tab is marked; from then on every answer has them blotted out, and screenshots, key combinations and `browse_eval` are refused while they could show them.
6. **Code first, no login.** `browse_eval` could leave a listener behind, so a site where it ran gets no login until every tab of it was closed.

## What it does not stop

- A hostile program already running as the user. It can read the browser's memory, change the unpacked extension on disk or drive a terminal that has Accessibility. Publishing the extension in the Chrome Web Store closes the second.
- **What an agent does once signed in.** The question says so. Purchases will need their own approval.
- Another browser extension, or another agent tool attached to the same browser: neither goes through ours.
- A careless site that stores the password and shows it later on a page in another tab, after the tab that got it was closed.
- Agent names are what a session says they are.

## Consequences

- Vault use by agents needs a Mac with SmoothFlow. `th vault` still works everywhere for making and filling a vault.
- A vault made by `th vault init` (passphrase, Argon2id) can't be opened by the Guard yet, and `vault.path` is ignored by it.
- Two programs read one format. `crates/smooth-vault/tests/guard_format.rs` and `GuardTests/VaultTests.swift` open each other's vaults, and `scripts/chrome-vault-smoke.mjs` opens a box the Swift side sealed.

## Alternatives considered

- **SmoothFlow itself.** Agents run under it, and macOS gives them what it has.
- **The daemon, with the Guard only asking.** The daemon would then see every password.
- **Redacting `browse_eval` output instead of refusing.** Code can encode a value in ways no filter knows.

## Related

- [[ADR-015-smooth-vault]]
- [[../Engineering/Vault]]
- [[../Engineering/Computer-Use]]
