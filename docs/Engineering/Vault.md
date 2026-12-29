# Vault: agents sign in without seeing the password

#engineering

The vault is in **SmoothFlow Guard**, the small app that comes with SmoothFlow for Mac. Why there: [[../Decisions/ADR-020-vault-in-smoothflow-guard]].

## Set it up

1. SmoothFlow, Settings, Vault, **Open the vault**, then **Make the vault**. Write down the recovery code: it is shown once.
2. **Add a login**: name, site, username, password and, if the site asks for a 6-digit code, the setup key it shows next to its QR code.
3. `th chrome install`, reload the extension, and turn on Agent browsing in its popup.
4. The first time an agent signs in, SmoothFlow asks for the **vault code** from the extension's popup. Take it from the popup only.

## How an agent signs in

| Tool                | Command                              | What it does                                |
| ------------------- | ------------------------------------ | ------------------------------------------- |
| `vault_list`        | `th chrome browse logins github.com` | Names and usernames for one site            |
| `browse_vault_fill` | `th chrome browse sign-in <tab>`     | Asks you, then fills what the page asks for |

You see "ada-agent wants to sign in to github.com" and touch the sensor. The agent hears "Filled in the username and password". It presses the sign-in button itself, and uses the tool again when the next page wants the password or a code.

A yes lasts an hour, for that agent, that login and that site. Locking the Mac ends it.

## From the phone

In the vault's window: **Connect a phone**, scan the code with the iPhone's camera, tap **Connect** there, then touch the sensor on the Mac. The phone has to be paired with the Mac already (Settings, Phones).

From then on the question also comes up in SmoothFlow on the phone while it is open, and Face ID answers it. The first answer counts, on either side. **Disconnect** in the vault's window ends it, and so does **Turn off** in Connect on the phone. Changing the faces on the phone does too: connect it again. Why it is safe to pass through the daemon: [[../Decisions/ADR-021-vault-yes-from-the-phone]].

## What the agent can't do then

- See the password in a snapshot, page text, the console, network addresses, tab titles or an error: it reads `••••`.
- Take a picture, press ⌘C or run code in that page while the password is there.
- Sign in on a site where `browse_eval` ran, until all of that site's tabs are closed.
- Choose the field, or fill a page that asks for a new password.

## Developing

- Swift: `apps/smoothflow/Guard/Vault/`, tests in `apps/smoothflow/GuardTests/VaultTests.swift` with a pretend finger and Keychain.
- Phone: `apps/smoothflow-mobile/ios/App/Approvals/`, and `guard/` in the [Android app](SmoothFlow-Android.md). The protocol is `apps/smoothflow/Guard/Shared/PhoneApproval.swift`, in the Mac and the iPhone app; the mock has its own (`mock/board/vault.mjs`). The daemon only carries it (`vault` in `board_route.rs`).
- Extension: `vault.js` (key, sealed boxes, what is sealed) and `vaultLook`/`vaultFill`/`needEval` in `background.js`. `node scripts/chrome-vault-smoke.mjs` loads the real extension in headless Chrome and tries to get the password out. A new way to read a page needs a line there.
- `scripts/chrome-vault-parcel.json` and `crates/smooth-vault/tests/fixtures/` hold made-up logins with their keys, on purpose.

## Related

- [[Chrome-Extension]]
- [[Computer-Use]]
- [[../Decisions/ADR-015-smooth-vault]]
- [[../Decisions/ADR-021-vault-yes-from-the-phone]]
