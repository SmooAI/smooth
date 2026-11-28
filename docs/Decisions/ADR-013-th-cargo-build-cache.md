---
status: Accepted
date: 2026-11-27
jira: SMOODEV-4275
pearl: th-553e7d
---

# ADR-013 — `th cargo`: a machine-wide Rust build cache behind Cargo

## Status

Accepted (2026-11-27, SMOODEV-4275).

## Context

Agents work in git worktrees, and a machine runs dozens at once. Cargo gives
two ways to build them, and both are bad at that scale:

- **A `target/` per worktree.** Every new worktree compiles the same few
  hundred dependencies again, and keeps its own multi-gigabyte copy of them.
- **One shared `target-dir`** (what this machine did, in `~/.cargo/config.toml`).
  Nothing is recompiled, but every build on the machine waits on that
  directory's single build lock, binaries from different branches overwrite
  each other, and nothing ever prunes it. It had reached 554 GB.

[Mitts](https://github.com/alex09x/mitts) showed the third way: a per-machine,
content-addressed store of compiled crates, restored into each `target/` by
reflink. Mitts gets there by replacing Cargo's executor (resolver, planner,
build-script runner), and pays for it in parity bugs with Cargo. Its key also
leaves out the linker and uses dependency keys rather than dependency content.

## Decision

Keep Cargo as the planner and executor. Put `th` in front of the compiler.

### Shape

- `th cargo <any cargo command>` runs Cargo with `RUSTC_WRAPPER` set to
  `th-rustc`, a link to a copy of `th` kept inside the store. `th` decides it is
  the wrapper from the **name it was started under**, as the first statement of
  `main()`, before the runtime exists. An environment variable would also
  capture a `th` that a test or build script starts inside the build.
- Each checkout builds into its own `<workspace root>/target` unless the caller
  chose a directory (`--target-dir`, `CARGO_TARGET_DIR`) or set
  `buildcache.target = inherit`. Builds in two worktrees no longer share a lock.
- The store is one directory (`buildcache.dir`, default `~/.smooth/buildcache`):
  immutable objects published by rename, restored by `clonefile`/`FICLONE` with
  a copy fallback. It should be on the same volume as the checkouts.
- The cache is new code in `crates/smooth-buildcache`. No `unsafe`, no async.

### What is cached

A `rustc` call is cached when it compiles one source file to a `lib`, `rlib` or
`proc-macro`, or to a build-script binary, emits dep-info, and is not
incremental. Everything else runs the real compiler untouched: Cargo's probes,
incremental workspace crates in dev builds, final binaries, tests, and anything
whose arguments the parser does not recognise.

### The key

Two stages, so no extra compiler run is needed to learn the inputs:

1. **Pre-key**, from what is known before compiling: the compiler's `-vV`, the
   arguments (minus the output directory), the **content hash** of every
   `--extern` file, the working directory, an allowlist of environment, the
   whole `OUT_DIR` tree, the build script's saved output, and, for units that
   link, the C compiler, linker and SDK.
2. **Manifest**, under the pre-key: the source files and `env!` variables an
   earlier compile reported in its dep-info, with hashes. A lookup re-hashes
   exactly those. The first entry that matches names the object.

Hashing `--extern` by content means a dependent can only hit against the bytes
it would actually compile against, however they got there.

### Paths

The target directory is the one path that differs between checkouts.

- In arguments, text outputs and recorded compiler messages it is replaced by a
  token and written back on restore.
- `OUT_DIR` is remapped (`--remap-path-prefix`) so generated-source paths do
  not reach metadata or debug info.
- A binary output that still names the target directory is stored **bound** to
  it: only that directory can reuse it. Proc-macro libraries are exempt. They
  name their own install path, which nothing downstream reads, and binding
  them would give every checkout different bytes and so miss every crate that
  uses a derive.

### Build-script runs

For packages from the registry or a git checkout (immutable sources), the
wrapper leaves a small shell stand-in where the build script was built and
keeps the real binary beside it (`*.th-real`). Cargo runs the stand-in. Inside
a `th cargo` build it hands the run to `th-build-script`, which keys it on the
real binary, the environment Cargo gives build scripts, the compiler and the
linker, and reuses a stored `OUT_DIR` and output while every
`rerun-if-changed` path and `rerun-if-env-changed` variable the script declared
is unchanged. Anywhere else the stand-in executes the real script, so plain
`cargo` keeps working in the same target directory, with any `th` version or
none.

The stand-in is a script rather than a copy of `th` because a copy per build
script made a target directory look 12 GB larger, and a link into the store
would dangle once that `th` was pruned.

This matters beyond the run itself: restoring identical `OUT_DIR` bytes is what
lets the crate that includes them, and everything downstream, hit.

### Rule for uncertainty

An input that cannot be accounted for means the real tool runs. A failed
restore is a miss. A cache error after a successful compile only loses the
store entry, never the build.

### Concurrency and pruning

A per-key file lock makes concurrent builds of one unit single-flight: one
compiles, the others restore. The store has a size cap (`buildcache.max_size`,
default 100 GiB), checked at most hourly after a build; least recently used
objects go first, and nothing used in the last ten minutes is removed.

## Consequences

- A second checkout restores its dependencies instead of compiling them, and
  `th cargo cache explain` says why any unit did not hit.
- All of Cargo keeps working (rust-analyzer, clippy, nextest, every flag),
  because Cargo still runs the build. Not typing `th` turns the cache off.
- The cache trusts what build scripts declare, exactly as Cargo does. A script
  that reads an undeclared file can be stale here in a second checkout where
  Cargo would have run it once per checkout. `TH_BUILDCACHE_SCRIPTS=0` turns
  build-script run caching off.
- A proc macro that reads a file or variable at expansion time without telling
  the compiler is invisible to dep-info, as it is to sccache. Only
  non-incremental crates are cached, so this needs a dependency whose macros
  read the environment; none in this workspace do.
- The store holds code that builds execute (proc macros, build scripts). It is
  created under the user's home and must stay writable by that user only.
- Clippy (`RUSTC_WORKSPACE_WRAPPER`) and `cargo check` (metadata only) pass
  through today; their dependencies still hit.
- Workspace members in dev builds are incremental and stay per checkout.
- Windows builds and runs it; build-script stand-ins are Unix only.

## Alternatives considered

- **Replace Cargo's executor (Mitts).** More can be cached (it sees the whole
  graph), at the cost of reimplementing Cargo and inheriting every divergence.
- **sccache.** Also a wrapper, but it re-runs the compiler for dep-info on
  every call, stores archives it must unpack, does not cache proc macros or
  build scripts, and lets two builds compile the same miss.
- **Keep the shared target directory.** No recompiles, but one lock for the
  machine and no pruning.

## Related

- [[../Engineering/Rust-Build-Cache]]
- [[../Architecture/Workspace-Crates]]
