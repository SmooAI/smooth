# Rust build cache — `th cargo`

`th cargo` runs any Cargo command with a machine-wide cache of compiled crates
in front of the compiler. A dependency is compiled once per machine and cloned
into every checkout that needs it. Design and trade-offs:
[[../Decisions/ADR-015-th-cargo-build-cache]].

## Use

```bash
th cargo build                 # any Cargo command, unchanged
th cargo test -p smooth-policy
th cargo build --release

th cargo cache stats           # where the store is, its size, the last build
th cargo cache explain         # why each unit hit, missed or was not cacheable
th cargo cache explain serde   # …only units whose name contains "serde"
th cargo cache gc              # prune to the size cap now
th cargo cache gc --max-size 20G
```

A build ends with one line:

```
th cache: 412 restored, 3 compiled, 14 not cacheable · saved ~3m 10s
```

Plain `cargo` still works in the same checkout. It just does not read or fill
the store.

## Where things go

| What                     | Where                                       | Change it                                                                                    |
| ------------------------ | ------------------------------------------- | -------------------------------------------------------------------------------------------- |
| The store                | `~/.smooth/buildcache`                      | `th settings set buildcache.dir <dir>`                                                       |
| Its size cap             | 100 GiB, least recently used pruned first   | `th settings set buildcache.max_size 50G`                                                    |
| Build output             | `<workspace root>/target`, one per checkout | `th settings set buildcache.target inherit`, or pass `--target-dir` / set `CARGO_TARGET_DIR` |
| Build-script run caching | on                                          | `TH_BUILDCACHE_SCRIPTS=0 th cargo …`                                                         |

Put the store on the **same volume** as your checkouts. On APFS (and on Linux
filesystems with reflinks) a restore is then a clone that takes no extra space
until a file changes. Across volumes it is a copy, and `th cargo` says so.

`buildcache.target = worktree` (the default) overrides a `target-dir` set in
Cargo's config file. That is the point: a directory shared by every checkout
has one build lock for the whole machine.

## Reading `explain`

```
miss  rustc  smooth_policy       1.2s  changed: crates/smooth-policy/src/settings.rs
miss  script ring                4.1s  env: CC
pass  rustc  smooth_cli            0ms  incremental
hit   rustc  serde                 8ms
```

| Reason                                             | Meaning                                                                   |
| -------------------------------------------------- | ------------------------------------------------------------------------- |
| `new`                                              | Nothing stored for these arguments, dependencies and environment.         |
| `changed: <file>`                                  | A source file (or a `rerun-if-changed` path) differs.                     |
| `env: <VAR>`                                       | A variable read with `env!`, or declared `rerun-if-env-changed`, differs. |
| `output is bound to another target dir`            | The stored output names its target directory, so only that one reuses it. |
| `pruned from the store`                            | It was stored, then removed by the size cap.                              |
| `incremental`, `crate type bin`, `test harness`, … | Not cacheable: the real compiler ran, as with plain Cargo.                |

`new` on a crate you expected to hit usually means a dependency of it missed,
because dependencies are keyed by content. Start from the misses that have a
`changed:` or `env:` reason.

## What is and is not cached

Cached: library crates and proc macros that are not built incrementally (every
registry and git dependency; workspace crates in release builds), build-script
binaries, and the runs of build scripts that belong to registry or git
packages.

Not cached: workspace crates in dev builds (Cargo builds them incrementally),
final binaries and test executables (linking), `cargo check` and `cargo clippy`
units. These run exactly as they do without `th`.

Both of Cargo's target layouts are understood: `deps/` (through 1.9x) and one
`build/<pkg>/<hash>/out` directory per unit (1.100). A Cargo that lays its
output out some other way shows up as `unrecognised output directory` on every
unit in `explain`, and the build runs uncached.

## Trouble

- **A unit is wrong after a restore.** Run `th cargo cache explain <crate>`,
  rebuild without `th` to confirm, and file a pearl with both. `cargo clean -p
<crate>` plus a plain `cargo build` gets you unblocked.
- **A build script must always run.** `TH_BUILDCACHE_SCRIPTS=0`. A script that
  reads files or variables it does not declare with `rerun-if-*` is the usual
  cause; Cargo has the same blind spot within one checkout.
- **`th-build-script: expected the real build script`**: something removed the
  `*.th-real` file beside a stand-in. `cargo clean -p <package>` and rebuild.
- **Start over.** Delete the store directory. Nothing else refers to it.

## Code

`crates/smooth-buildcache`: `args` (which `rustc` calls are cacheable),
`wrapper` (keys, lookup, compile, publish), `script` (build-script stand-in),
`store` (objects, manifests, locks, pruning), `driver` (what `th cargo` does
around Cargo). The command is `crates/smooth-cli/src/cargo_cmd.rs`; end-to-end
tests are `crates/smooth-cli/tests/cargo_cache.rs`.
