---
'@smooai/smooth': minor
---

`th cargo <any cargo command>` runs Cargo through a machine-wide build cache. Cargo still plans and runs the build; `th` sits in front of each `rustc` call and restores a compiled dependency from one content-addressed store shared by every checkout, instead of compiling it again. Build-script runs of registry and git packages are cached too. Each checkout builds into its own `target/`, so builds in different worktrees no longer wait on one lock. `th cargo cache stats | explain [crate] | gc` shows the store, why each unit of the last build hit or missed, and prunes it. New settings: `buildcache.dir`, `buildcache.max_size` (default 100G), `buildcache.target` (`worktree` or `inherit`).
