# ADR-015: Smooth Vault — credentials an agent can use but never read

#decision

**Date**: 2026-11
**Status**: Accepted

---

## Context

The Smooth Chrome extension drives the user's real browser, so an agent can do most of an errand: find the product, fill the cart, reach the sign-in page. It then stops, because finishing needs a password, a one-time code or a card number, and the only way to supply one today is for the user to paste it into the conversation. That puts the secret in the model's context, in the transcript, in tool logs and in the command line of `th chrome browse fill`.

Nothing in the repo stores credentials for this. Fills have no check on which site the tab is showing, and the only redaction is `••••` over password inputs in the page snapshot: page text, `eval`, console output and screenshots return a filled value as-is.

Other agent projects have converged on one pattern: the agent names a stored item, and a trusted component outside the model fills it into the page (Hermes Agent, OpenKeylet, 1Password's agentic autofill, OpenCode's experimental password manager). The model learns that a fill happened, not what was filled.

The use is one person and their own accounts. This is not built for running many accounts or buying at scale.

---

## Decision

We will build **Smooth Vault**: a local, encrypted store of logins, authenticator seeds, cards and addresses, filled into a browser tab **by reference** after a human approves, with no path that returns a stored secret to a model.

It is built in this repo rather than on top of an existing password manager or secrets tool.

### What it protects against, and what it does not

- **Protects:** the model reading a secret; a secret reaching a transcript, log or argv; a page that has prompt-injected the agent steering a fill onto the wrong site; an unattended run spending money.
- **Does not protect:** against a hostile process already running as the user. Such a process can read the browser's own memory and key-log the passphrase. The vault is not a sandbox.

### The parts

1. **`crates/smooth-vault`** — the store. Portable, no `unsafe`, no network.
2. **A broker in `smooth-daemon`** — holds the unlocked key, checks the tab's origin, asks for approval, sends the values to the extension, and returns only a receipt (`filled`, field names, origin). It has no reveal operation.
3. **An approver raised by the daemon, never by the harness** — Touch ID on the Mac and an approval on the paired phone, raised together; the first answer wins and a timeout is a refusal. The localhost web app and the CLI confirm channel are not accepted, because a local agent with a shell can reach both.
4. **`vault.fill` in the Chrome extension** — re-checks origin, tab, frame and field immediately before writing, never submits the form, and seals the tab (masks the values in snapshots, refuses `eval` and screenshots) while a filled field remains.
5. **Surfaces** — `th vault` for people; `vault_list` and `browse_vault_fill` as MCP tools for every harness; the same two as Big Smooth tools. Because the broker and approver live in the daemon, every harness gets the same approval.

### Approval rule

Ask the first time an item is used on a site, and on **every** card fill. A site that is not already on the item is never offered as an approval choice: a person adds it with `th vault`.

### Storage

```
<vault dir>/
  vault.toml          format, vault id, Argon2id parameters, salt, wrapped key, check value
  items/<uuid>.enc    one item each
```

- A random 256-bit vault key encrypts items. The passphrase, through Argon2id (64 MiB, 3 passes), derives a key that wraps the vault key. Changing the passphrase rewrites `vault.toml` only.
- Each file is XChaCha20-Poly1305 with a random 24-byte nonce. The associated data binds the vault id and the item id, so a file renamed onto another item, or copied in from another vault, fails to open.
- File names are random ids, so a sync provider sees how many items exist and when they change, not which sites they are for.
- A login is filled only on an exact origin it lists (scheme, host, port). No suffix or wildcard matching. Parsing uses the `url` crate, the same algorithm browsers use.
- An authenticator seed is a field of the login, so it syncs with it.

### Sync

There is no sync service. `vault.path` points the vault at a folder that Dropbox, Google Drive, iCloud Drive or Syncthing already syncs. One file per item means two machines editing different items never collide, and when they edit the same one the provider leaves a "conflicted copy" that `th vault doctor` finds and settles (newest wins; a copy that cannot be read is left alone).

### Touch ID and the Keychain

Touch ID lives in `crates/smooth-menubar`, the one crate allowed macOS FFI, through LocalAuthentication. The Keychain is used through the `security-framework` crate's safe API. We do not shell out to `security`, which would put the key in argv and stdout.

The released `th` binary is not signed with a Developer ID, so it cannot create Keychain items locked to biometrics by the OS. The **passphrase is therefore the root of trust**. Touch ID is a quick unlock and the approval dialog, enforced by the daemon.

---

## Reasoning

### Fill by reference, not "redact afterwards"

A secret the model never receives cannot leak through a path nobody thought to redact. Redaction stays as a second layer (sealing, Narc), not the guarantee.

### Approval the agent cannot give itself

An approval is only worth something if the thing asking cannot also answer. A harness-level prompt can be auto-approved by the harness's permission mode; a localhost endpoint can be called with `curl`. Touch ID and a paired phone need the person.

### One file per item

A single database file in a synced folder is the classic way to lose data: two machines write, the provider keeps one. Per-item files make the common case conflict-free and the rare case visible and repairable.

### In-house

The store is small (standard constructions, about a thousand lines), the hard part is the broker, approver and extension, and none of the existing tools has a "fill, never reveal" mode we could rely on. Owning the format also keeps `th` a single binary with no runtime dependency.

---

## Implementation

Delivered in phases, one PR each, under epic SMOODEV-4276:

1. `smooth-vault` and the offline `th vault` commands (`init`, `add`, `list`, `show`, `rm`, `import lastpass`, `doctor`, `passwd`, `status`, `path`), the `vault.path` setting, and the kernel sandbox denying `~/.smooth/vault`. **SMOODEV-4277.**
2. Extension `vault.fill` and sealing; the native-host socket client moves to a shared crate.
3. Daemon broker, grants, Touch ID approver, Keychain quick unlock, the MCP tools, `th vault unlock|lock|fill`.
4. Big Smooth tools, browser tools for the daemon, a runtime literal registry in Narc.
5. Phone approval (the approve screen is in the `smooai` repo's phone apps).
6. Second-device enrolment and sync polish.

`th vault` rules, enforced by tests: no flag carries a secret (prompt or `--stdin` only), and no verb prints one.

---

## Consequences

### Positive

- An agent can sign in, pass two-factor and check out without the user pasting a secret.
- The same vault, approval and guarantees in Claude Code, Codex, OpenCode, Cursor and Big Smooth.
- Multi-device with no service to run.

### Negative

- We own a credential store. Mistakes here cost more than elsewhere; the crate gets exhaustive tests, and stays on standard constructions.
- A lost passphrase is unrecoverable.
- Until phase 3, the vault can be filled and inspected but not used by an agent.
- The sandbox deny covers the default folder. A vault moved with `vault.path` is protected by its encryption only.

### Neutral

- Cards and addresses may list no site, meaning "any site": a card is always approved by a person, who sees the site in the prompt. A login must list at least one.
- macOS gets Touch ID; Linux uses the passphrase plus phone approval. Windows is out of scope for v1.

---

## Alternatives Considered

### Bridge to LastPass, 1Password or Bitwarden

LastPass has no agent interface. The CLIs that exist return the secret to the caller, which is the thing we are avoiding, and each would be a runtime dependency.

### Build on an existing secrets tool (fnox, `pass`, age)

Useful ideas (age-style wrapping, a file per secret), but they are built to hand a secret to a process. We would still write the broker, approver, origin matching and extension side, and take on a dependency for the easy part.

### One SQLite database

Rejected for sync, as above.

### Let the harness ask for approval

Rejected: the harness is the party being constrained.

---

## Related

- [[Decisions/ADR-Index]]
- [[../Architecture/Security-Model]]
- [[../Architecture/Data-Layout]]
- [[../Engineering/Using-th-CLI]]
