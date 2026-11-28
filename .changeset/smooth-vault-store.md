---
'@smooai/smooth': minor
---

SMOODEV-4277: `th vault` is a local, encrypted vault for logins, authenticator (2FA) seeds, cards and addresses, the first part of letting an agent sign in and pay without ever reading your credentials. Secrets are typed at a prompt, never passed as flags, and no command prints one back. Each item is its own encrypted file, so the vault folder can live in Dropbox, Google Drive or iCloud Drive (`th settings set vault.path <dir>`), and `th vault doctor` settles sync conflicts. `th vault import lastpass` brings a LastPass export across. Agents cannot fill from the vault yet; that arrives with approvals in a later release.
