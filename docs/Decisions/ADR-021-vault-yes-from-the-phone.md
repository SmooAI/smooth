# ADR-021: Yes to a sign-in from the phone, with Face ID

#decision

**Date**: 2026-12
**Status**: Accepted
**Extends**: [[ADR-020-vault-in-smoothflow-guard]]

---

## Context

Agents work while their user is away from the Mac, and a sign-in then waits for a finger that isn't there. The phone app already talks to the Mac: through the daemon, over a connection sealed between phone and daemon. The daemon is within reach of every agent, so a plain "approved" that passes through it could be an agent's own.

## Decision

**The phone and SmoothFlow Guard speak to each other directly, and the daemon only carries it.** `flow.board` with `ask: "vault"` goes to the Guard's socket unread. The daemon passes on four requests (`hello`, `questions`, `yes`, `no`) and nothing else.

1. **Connecting.** The vault's window shows a QR code with the Guard's public signing key and a random secret, good for one phone and five minutes. The phone makes a P-256 key in its Secure Enclave that needs a face for every use and dies when the enrolled faces change. It sends the public half with an HMAC under the secret. Then the person reads the phone's name on the Mac and touches the sensor.
2. **A yes is a key, not a word.** The vault key is sealed a second time, to the phone's key. Without the face there is nothing the Guard could open the vault with, whoever claims what.
3. **Questions are signed.** The phone shows only what the Guard signed: agent, site, login names, never a password. Each question has its own answer key, and what the phone sends is sealed to it and bound to the exact text that was shown.
4. **Once.** After every yes the Guard seals the vault key with a fresh half, so an old answer opens nothing.
5. **A new key for every connection.** A phone that is talked into scanning a stranger's code gets a new key for it, so its answers there open nothing here.
6. **No needs no face.** It is proven with a key both kept from the code, so that one agent can't refuse for another.

Whoever answers first, Mac or phone, counts. The rest is as in ADR-020: an hour, for that agent, login and site. Locking the Mac ends every yes; a yes from the phone after that starts a new one.

## What it does not stop

- What ADR-020 lists, and a hostile program that keeps questions from reaching the phone. Then nobody says yes.
- Agent names are still what a session says they are.

## Consequences

- The phone hears of a question only while SmoothFlow is open there. Since SMOODEV-4340 a notification says that something waits, not what ([[../Engineering/SmoothFlow-iOS]]).
- `apps/smoothflow/Guard/Shared/PhoneApproval.swift` is compiled into both apps. `apps/smoothflow-mobile/mock/board/vault.mjs` is a second implementation on purpose, and the UI test runs one against the other.

## Alternatives considered

- **A signature from the phone instead of a sealed key.** The vault key would then have to lie on the Mac openable without a finger.
- **Trusting the daemon's sealed phone connection.** It ends in the daemon.
- **iCloud Keychain or a push service with actions.** Both put a third party into the yes, and a push button needs no face.

## Related

- [[ADR-020-vault-in-smoothflow-guard]]
- [[../Engineering/Vault]]
