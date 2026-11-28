//! Reading a `rustc` command line as Cargo writes it.
//!
//! The parser decides one thing: is this an invocation whose inputs we can
//! account for in full? Anything it does not recognise as such is `Err(reason)`
//! and runs through the real compiler untouched.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Flags whose value is the next argument when not attached with `=`.
const VALUE_FLAGS: &[&str] = &[
    "--cfg",
    "--check-cfg",
    "--cap-lints",
    "-A",
    "-W",
    "-D",
    "-F",
    "--allow",
    "--warn",
    "--deny",
    "--forbid",
    "--force-warn",
    "-Z",
    "--sysroot",
    "--edition",
    "--remap-path-prefix",
    "--error-format",
    "--json",
    "--env-set",
    "-l",
];

/// Flags that only change how diagnostics are drawn for this terminal.
const COSMETIC_FLAGS: &[&str] = &["--diagnostic-width", "--color"];

/// One `--extern`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extern {
    /// Everything before `=`: the name, with any `noprelude:`-style options.
    pub spec: String,
    /// The file, when one is named (`--extern proc_macro` names none).
    pub path: Option<PathBuf>,
}

/// A cacheable `rustc` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub crate_name: String,
    pub crate_types: Vec<String>,
    pub input: PathBuf,
    pub out_dir: PathBuf,
    /// Cargo's `-C extra-filename`, e.g. `-00d71d6ae24f4836`. Empty only for a
    /// unit with a directory of its own ([`Parsed::has_own_dir`]).
    pub extra_filename: String,
    pub externs: Vec<Extern>,
    pub target: Option<String>,
    /// Every argument that goes into the key verbatim (flag and value joined by
    /// a space), in order. Excludes the output directory, `-L dependency=`,
    /// externs (keyed by content) and cosmetic flags.
    pub keyed: Vec<String>,
}

impl Parsed {
    /// Whether this unit runs the linker.
    #[must_use]
    pub fn links(&self) -> bool {
        self.crate_types.iter().any(|t| t == "bin" || t == "proc-macro")
    }

    /// A procedural macro library.
    #[must_use]
    pub fn is_proc_macro(&self) -> bool {
        self.crate_types.iter().any(|t| t == "proc-macro")
    }

    /// Whether this is a build script being compiled.
    #[must_use]
    pub fn is_build_script(&self) -> bool {
        self.crate_types == ["bin"] && self.crate_name.starts_with("build_script_")
    }

    /// `<crate><extra-filename>`: the stem every output file name is built on.
    #[must_use]
    pub fn stem(&self) -> String {
        format!("{}{}", self.crate_name, self.extra_filename)
    }

    /// Whether `file_name` in the output directory is an output of this unit.
    #[must_use]
    pub fn owns(&self, file_name: &str) -> bool {
        let stem = self.stem();
        let rest = file_name
            .strip_prefix("lib")
            .and_then(|n| n.strip_prefix(stem.as_str()))
            .or_else(|| file_name.strip_prefix(stem.as_str()));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }

    /// The target directory this unit builds into, from the layout of its
    /// output directory (see [`profile_dir`]).
    #[must_use]
    pub fn target_root(&self) -> Option<PathBuf> {
        root_above_profile(profile_dir(&self.out_dir)?, self.target.as_deref())
    }

    /// Whether the output directory belongs to this unit alone, as in Cargo's
    /// newer layout (`build/<pkg>/<hash>/out`). There a build script has no
    /// `-C extra-filename`: the directory already tells units apart.
    #[must_use]
    pub fn has_own_dir(&self) -> bool {
        self.out_dir.file_name().is_some_and(|n| n == "out") && self.out_dir.ancestors().nth(3).and_then(Path::file_name).is_some_and(|n| n == "build")
    }
}

/// The profile directory (`<target>[/<triple>]/<profile>`) that an output
/// directory or an `OUT_DIR` sits under. Cargo has two layouts:
///
/// - through 1.9x: `<profile>/deps` for libraries, `<profile>/build/<pkg>-<hash>`
///   for a build script and `…/<pkg>-<hash>/out` for its `OUT_DIR`;
/// - newer: `<profile>/build/<pkg>/<hash>/out` for every unit and `OUT_DIR`.
#[must_use]
pub fn profile_dir(dir: &Path) -> Option<&Path> {
    if dir.file_name()? == "deps" {
        return dir.parent();
    }
    dir.ancestors().skip(1).take(3).find(|a| a.file_name().is_some_and(|n| n == "build"))?.parent()
}

/// The target directory above a profile directory: one level up, or two when
/// the build is for an explicit `--target` and the level between is its triple.
#[must_use]
pub fn root_above_profile(profile: &Path, triple: Option<&str>) -> Option<PathBuf> {
    let above = profile.parent()?;
    if let (Some(triple), Some(name)) = (triple, above.file_name().and_then(|n| n.to_str())) {
        // `--target` may also be a path to a JSON spec; Cargo uses its stem.
        let triple = Path::new(triple).file_stem().and_then(|s| s.to_str()).unwrap_or(triple);
        if name == triple {
            return above.parent().map(Path::to_path_buf);
        }
    }
    Some(above.to_path_buf())
}

/// Parse the arguments after the compiler path.
///
/// # Errors
/// With the reason, when the invocation is not one we cache.
pub fn parse(args: &[OsString]) -> Result<Parsed, String> {
    let mut crate_name = None;
    let mut crate_types = Vec::new();
    let mut input: Option<PathBuf> = None;
    let mut out_dir = None;
    let mut extra_filename = None;
    let mut externs = Vec::new();
    let mut target = None;
    let mut emit = None;
    let mut keyed = Vec::new();

    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let arg = raw.to_str().ok_or("non-UTF-8 argument")?;
        if arg == "-" {
            return Err("reads stdin".into());
        } else if arg.starts_with('@') {
            return Err("argument file".into());
        } else if arg == "--test" {
            return Err("test harness".into());
        } else if arg == "-o" || arg.starts_with("--print") || arg == "-vV" || arg == "-V" || arg == "--version" {
            return Err("not a compile".into());
        } else if let Some(v) = long_value(arg, "--crate-name", &mut iter)? {
            keyed.push(format!("--crate-name {v}"));
            crate_name = Some(v);
        } else if let Some(v) = long_value(arg, "--crate-type", &mut iter)? {
            keyed.push(format!("--crate-type {v}"));
            crate_types.extend(v.split(',').map(str::to_string));
        } else if let Some(v) = long_value(arg, "--emit", &mut iter)? {
            keyed.push(format!("--emit {v}"));
            emit = Some(v);
        } else if let Some(v) = long_value(arg, "--out-dir", &mut iter)? {
            out_dir = Some(PathBuf::from(v));
        } else if let Some(v) = long_value(arg, "--target", &mut iter)? {
            keyed.push(format!("--target {v}"));
            target = Some(v);
        } else if let Some(v) = long_value(arg, "--extern", &mut iter)? {
            let (spec, path) = v.split_once('=').map_or((v.as_str(), None), |(s, p)| (s, Some(PathBuf::from(p))));
            externs.push(Extern { spec: spec.to_string(), path });
        } else if COSMETIC_FLAGS
            .iter()
            .any(|f| arg == *f || arg.strip_prefix(f).is_some_and(|r| r.starts_with('=')))
        {
            let flag = COSMETIC_FLAGS.iter().find(|f| arg == **f).copied();
            if flag.is_some() {
                iter.next();
            }
        } else if let Some(v) = short_value(arg, "-L", &mut iter)? {
            if !v.starts_with("dependency=") {
                keyed.push(format!("-L {v}"));
            }
        } else if let Some(v) = codegen_value(arg, &mut iter)? {
            if v.starts_with("incremental") {
                return Err("incremental".into());
            }
            if let Some(extra) = v.strip_prefix("extra-filename=") {
                extra_filename = Some(extra.to_string());
            }
            keyed.push(format!("-C {v}"));
        } else if let Some(flag) = VALUE_FLAGS.iter().find(|f| arg == **f) {
            let next = iter.next().ok_or_else(|| format!("{flag} without a value"))?;
            keyed.push(format!("{flag} {}", next.to_str().ok_or("non-UTF-8 argument")?));
        } else if arg.starts_with('-') {
            keyed.push(arg.to_string());
        } else if input.is_none() && Path::new(arg).extension().is_some_and(|e| e == "rs") {
            keyed.push(format!("input {arg}"));
            input = Some(PathBuf::from(arg));
        } else {
            return Err(format!("unexpected argument `{arg}`"));
        }
    }

    let parsed = Parsed {
        crate_name: crate_name.ok_or("no --crate-name")?,
        crate_types,
        input: input.ok_or("no source file")?,
        out_dir: out_dir.ok_or("no --out-dir")?,
        extra_filename: extra_filename.unwrap_or_default(),
        externs,
        target,
        keyed,
    };
    // In a directory shared with other units the suffix is what names this
    // unit's files.
    if parsed.extra_filename.is_empty() && !parsed.has_own_dir() {
        return Err("no -C extra-filename".into());
    }
    let emit = emit.ok_or("no --emit")?;
    if !emit.split(',').any(|kind| kind == "dep-info") {
        return Err("no dep-info".into());
    }
    let library = !parsed.crate_types.is_empty() && parsed.crate_types.iter().all(|t| matches!(t.as_str(), "lib" | "rlib" | "proc-macro"));
    if !library && !parsed.is_build_script() {
        return Err(format!("crate type {}", parsed.crate_types.join(",")));
    }
    Ok(parsed)
}

/// The value of a long flag given as `--flag value` or `--flag=value`.
fn long_value<'a>(arg: &str, flag: &str, iter: &mut impl Iterator<Item = &'a OsString>) -> Result<Option<String>, String> {
    if arg == flag {
        let next = iter.next().ok_or_else(|| format!("{flag} without a value"))?;
        return Ok(Some(next.to_str().ok_or("non-UTF-8 argument")?.to_string()));
    }
    Ok(arg.strip_prefix(flag).and_then(|rest| rest.strip_prefix('=')).map(str::to_string))
}

/// A codegen option: `-C opt`, `-Copt` or `--codegen opt`.
fn codegen_value<'a>(arg: &str, iter: &mut impl Iterator<Item = &'a OsString>) -> Result<Option<String>, String> {
    short_value(arg, "-C", iter)?.map_or_else(|| long_value(arg, "--codegen", iter), |v| Ok(Some(v)))
}

/// The value of a short flag given as `-X value` or `-Xvalue`.
fn short_value<'a>(arg: &str, flag: &str, iter: &mut impl Iterator<Item = &'a OsString>) -> Result<Option<String>, String> {
    if arg == flag {
        let next = iter.next().ok_or_else(|| format!("{flag} without a value"))?;
        return Ok(Some(next.to_str().ok_or("non-UTF-8 argument")?.to_string()));
    }
    Ok(arg.strip_prefix(flag).filter(|rest| !rest.is_empty()).map(str::to_string))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    /// A registry library as Cargo 1.98 invokes it.
    fn lib_args() -> Vec<&'static str> {
        vec![
            "--crate-name",
            "typenum",
            "--edition=2018",
            "/home/u/.cargo/registry/src/idx/typenum-1.20.1/src/lib.rs",
            "--error-format=json",
            "--json=diagnostic-rendered-ansi,artifacts,future-incompat",
            "--diagnostic-width=120",
            "--crate-type",
            "lib",
            "--emit=dep-info,metadata,link",
            "-C",
            "embed-bitcode=no",
            "-C",
            "debuginfo=line-tables-only",
            "--cfg",
            "feature=\"default\"",
            "--check-cfg",
            "cfg(docsrs,test)",
            "-C",
            "metadata=0573ffc47d397bab",
            "-C",
            "extra-filename=-00d71d6ae24f4836",
            "--out-dir",
            "/w/a/target/debug/deps",
            "-L",
            "dependency=/w/a/target/debug/deps",
            "--extern",
            "serde=/w/a/target/debug/deps/libserde-11.rmeta",
            "--extern",
            "proc_macro",
            "--cap-lints",
            "allow",
        ]
    }

    #[test]
    fn parses_a_registry_library() {
        let p = parse(&os(&lib_args())).expect("cacheable");
        assert_eq!(p.crate_name, "typenum");
        assert_eq!(p.crate_types, ["lib"]);
        assert_eq!(p.extra_filename, "-00d71d6ae24f4836");
        assert_eq!(p.out_dir, Path::new("/w/a/target/debug/deps"));
        assert_eq!(p.externs.len(), 2);
        assert_eq!(p.externs[0].spec, "serde");
        assert_eq!(
            p.externs[1],
            Extern {
                spec: "proc_macro".into(),
                path: None
            }
        );
        assert_eq!(p.target_root().as_deref(), Some(Path::new("/w/a/target")));
        assert!(!p.links() && !p.is_build_script() && !p.is_proc_macro());
        let pm: Vec<&str> = lib_args().into_iter().map(|a| if a == "lib" { "proc-macro" } else { a }).collect();
        assert!(parse(&os(&pm)).expect("proc macro").is_proc_macro());
    }

    #[test]
    fn key_ignores_where_the_build_lives_and_how_wide_the_terminal_is() {
        let a = parse(&os(&lib_args())).expect("a");
        let moved: Vec<String> = lib_args()
            .iter()
            .map(|s| s.replace("/w/a/", "/w/b/").replace("width=120", "width=80"))
            .collect();
        let b = parse(&moved.iter().map(OsString::from).collect::<Vec<_>>()).expect("b");
        assert_eq!(a.keyed, b.keyed);
        assert!(a.keyed.iter().all(|k| !k.contains("/w/a/")));
        assert!(a.keyed.contains(&"--cfg feature=\"default\"".to_string()));
        assert!(a.keyed.contains(&"-C metadata=0573ffc47d397bab".to_string()));
    }

    #[test]
    fn every_flag_change_changes_the_key() {
        let base = parse(&os(&lib_args())).expect("base").keyed;
        for (from, to) in [
            ("--edition=2018", "--edition=2021"),
            ("feature=\"default\"", "feature=\"other\""),
            ("debuginfo=line-tables-only", "debuginfo=2"),
            ("typenum", "typenum2"),
        ] {
            let changed: Vec<String> = lib_args().iter().map(|s| if *s == from { to.to_string() } else { (*s).to_string() }).collect();
            let parsed = parse(&changed.iter().map(OsString::from).collect::<Vec<_>>()).expect("parsed");
            assert_ne!(parsed.keyed, base, "{from} → {to}");
        }
    }

    #[test]
    fn attached_and_split_forms_agree() {
        let split = parse(&os(&lib_args())).expect("split");
        let attached: Vec<String> = {
            let args = lib_args();
            let mut out = Vec::new();
            let mut i = 0;
            while i < args.len() {
                match args[i] {
                    "-C" | "-L" => {
                        out.push(format!("{}{}", args[i], args[i + 1]));
                        i += 2;
                    }
                    "--out-dir" | "--crate-name" | "--extern" => {
                        out.push(format!("{}={}", args[i], args[i + 1]));
                        i += 2;
                    }
                    other => {
                        out.push(other.to_string());
                        i += 1;
                    }
                }
            }
            out
        };
        let attached = parse(&attached.iter().map(OsString::from).collect::<Vec<_>>()).expect("attached");
        assert_eq!(split, attached);
    }

    #[test]
    fn build_scripts_are_cacheable_and_link() {
        let p = parse(&os(&[
            "--crate-name",
            "build_script_build",
            "/reg/libc-0.2.191/build.rs",
            "--crate-type",
            "bin",
            "--emit=dep-info,link",
            "-C",
            "extra-filename=-f6573390390f0fc6",
            "--out-dir",
            "/w/a/target/debug/build/libc-f6573390390f0fc6",
        ]))
        .expect("cacheable");
        assert!(p.is_build_script() && p.links());
        assert_eq!(p.target_root().as_deref(), Some(Path::new("/w/a/target")));
        assert!(p.owns("build_script_build-f6573390390f0fc6"));
        assert!(p.owns("build_script_build-f6573390390f0fc6.d"));
        assert!(!p.owns("build_script_build-f6573390390f0fc6x"));
        assert!(!p.owns("build-script-build"));
    }

    #[test]
    fn output_ownership_for_libraries() {
        let p = parse(&os(&lib_args())).expect("lib");
        for name in [
            "libtypenum-00d71d6ae24f4836.rlib",
            "libtypenum-00d71d6ae24f4836.rmeta",
            "typenum-00d71d6ae24f4836.d",
            "typenum-00d71d6ae24f4836.1abc.rcgu.o",
        ] {
            assert!(p.owns(name), "{name}");
        }
        for name in [
            "libtypenum-11111111.rlib",
            "libtypenum_x-00d71d6ae24f4836.rlib",
            "libserde-00d71d6ae24f4836.rlib",
        ] {
            assert!(!p.owns(name), "{name}");
        }
    }

    #[test]
    fn cross_builds_find_the_root_above_the_triple() {
        let mut args = lib_args();
        let at = args.iter().position(|a| *a == "/w/a/target/debug/deps").expect("out dir");
        args[at] = "/w/a/target/aarch64-apple-ios/debug/deps";
        args.extend(["--target", "aarch64-apple-ios"]);
        assert_eq!(parse(&os(&args)).expect("cross").target_root().as_deref(), Some(Path::new("/w/a/target")));
        // A host unit in the same build keeps the plain layout.
        let mut host = lib_args();
        host.extend(["--target", "aarch64-apple-ios"]);
        assert_eq!(parse(&os(&host)).expect("host").target_root().as_deref(), Some(Path::new("/w/a/target")));
    }

    #[test]
    fn everything_else_passes_through() {
        let rejected: &[(&[&str], &str)] = &[
            (&["-vV"], "not a compile"),
            (&["-", "--crate-name", "___", "--print=file-names"], "reads stdin"),
            (&["@/tmp/args"], "argument file"),
            (&["--crate-name", "x", "src/lib.rs", "--print=cfg"], "not a compile"),
        ];
        for (args, why) in rejected {
            assert_eq!(parse(&os(args)).expect_err("rejected"), *why, "{args:?}");
        }
        let with = |extra: &[&str], drop: &[&str]| {
            let mut args: Vec<&str> = lib_args().into_iter().filter(|a| !drop.contains(a)).collect();
            args.extend_from_slice(extra);
            parse(&os(&args))
        };
        assert_eq!(
            with(&["-C", "incremental=/w/a/target/debug/incremental"], &[]).expect_err("incremental"),
            "incremental"
        );
        assert_eq!(with(&["-Cincremental=/x"], &[]).expect_err("incremental"), "incremental");
        assert_eq!(with(&["--test"], &[]).expect_err("test"), "test harness");
        let no_extra: Vec<&str> = lib_args()
            .into_iter()
            .map(|a| if a.starts_with("extra-filename=") { "opt-level=0" } else { a })
            .collect();
        assert_eq!(parse(&os(&no_extra)).expect_err("no extra"), "no -C extra-filename");
        assert_eq!(with(&[], &["--emit=dep-info,metadata,link"]).expect_err("no emit"), "no --emit");
        assert_eq!(with(&["second.rs"], &[]).expect_err("two inputs"), "unexpected argument `second.rs`");
        assert!(with(&["--crate-type", "cdylib"], &[]).expect_err("cdylib").starts_with("crate type"));
        // A final binary is not a build script.
        let bin: Vec<&str> = lib_args().into_iter().map(|a| if a == "lib" { "bin" } else { a }).collect();
        assert!(parse(&os(&bin)).expect_err("bin").starts_with("crate type"));
    }

    #[test]
    fn metadata_only_emit_without_dep_info_is_refused() {
        let args: Vec<&str> = lib_args()
            .into_iter()
            .map(|a| if a == "--emit=dep-info,metadata,link" { "--emit=metadata" } else { a })
            .collect();
        assert_eq!(parse(&os(&args)).expect_err("no dep-info"), "no dep-info");
    }

    #[test]
    fn the_newer_layout_gives_every_unit_its_own_directory() {
        let lib: Vec<&str> = lib_args()
            .into_iter()
            .map(|a| {
                if a == "/w/a/target/debug/deps" {
                    "/w/a/target/debug/build/serde/00d71d6ae24f4836/out"
                } else {
                    a
                }
            })
            .collect();
        let p = parse(&os(&lib)).expect("library");
        assert!(p.has_own_dir());
        assert_eq!(p.target_root().as_deref(), Some(Path::new("/w/a/target")));

        // A build script there has no extra-filename, and its file is just the crate name.
        let script = [
            "--crate-name",
            "build_script_build",
            "/reg/libc-0.2.191/build.rs",
            "--crate-type",
            "bin",
            "--emit=dep-info,link",
            "--out-dir",
            "/w/a/target/x86_64-unknown-linux-gnu/debug/build/libc/b1fc7e89983e640d/out",
            "--target",
            "x86_64-unknown-linux-gnu",
        ];
        let p = parse(&os(&script)).expect("build script");
        assert!(p.is_build_script() && p.has_own_dir());
        assert_eq!(p.stem(), "build_script_build");
        assert_eq!(p.target_root().as_deref(), Some(Path::new("/w/a/target")));
        assert!(p.owns("build_script_build") && p.owns("build_script_build.d"));
    }

    #[test]
    fn profile_dir_reads_both_layouts() {
        for (dir, profile) in [
            ("/t/debug/deps", Some("/t/debug")),
            ("/t/debug/build/libc-1", Some("/t/debug")),
            ("/t/debug/build/libc-1/out", Some("/t/debug")),
            ("/t/debug/build/libc/1/out", Some("/t/debug")),
            // A target directory that is itself under a `build` directory.
            ("/build/t/debug/build/libc/1/out", Some("/build/t/debug")),
            ("/t/debug/examples", None),
            ("/t/debug", None),
        ] {
            assert_eq!(profile_dir(Path::new(dir)), profile.map(Path::new), "{dir}");
        }
    }

    #[test]
    fn an_odd_out_dir_has_no_target_root() {
        let args: Vec<&str> = lib_args()
            .into_iter()
            .map(|a| if a == "/w/a/target/debug/deps" { "/w/a/somewhere/else" } else { a })
            .collect();
        assert_eq!(parse(&os(&args)).expect("parsed").target_root(), None);
    }
}
