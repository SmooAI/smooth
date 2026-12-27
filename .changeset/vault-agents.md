---
'@smooai/smooth': minor
---

Agents can sign in with a login they never see. Keep logins in the vault in SmoothFlow (Settings, Vault); when an agent reaches a sign-in page it uses `browse_vault_fill`, you say yes with Touch ID, and the browser extension fills in the username, password or 6-digit code. The agent is only told what was filled: the page is sealed against snapshots, screenshots, copying and `browse_eval`. Run `th chrome install` and reload the extension. Needs the next SmoothFlow for Mac.
