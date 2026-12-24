//! Builds the embedded syntax set: `two-face`'s bat syntaxes (newline variant) plus the vendored
//! definitions in `syntaxes/` (TextWithComment, see `syntaxes/README.md`), serialised to
//! `$OUT_DIR/syntaxes.bin` and embedded by `src/highlight/assets.rs`.
//!
//! The dump is written *uncompressed*: loading it is a plain `bincode` deserialisation without
//! inflating (see the measurements in `src/highlight/assets.rs`).
//!
//! It also sets `AFFE_VERSION` (`affe -v`, see `src/cli.rs`): the `AFFE_VERSION` environment
//! variable when it is set (release builds pass the tag), else `git describe --tags` (`1.1.6` on
//! a release tag, `1.1.6-2-g149165e` two commits after it), else `dev` (no git, or a source tree
//! without history). Uncommitted changes are not reflected: the script only reruns when `HEAD`,
//! the current branch or the tags change.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use syntect::dumps::dump_to_uncompressed_file;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=syntaxes");

    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rustc-env=AFFE_VERSION={}", version(&manifest_dir));

    let mut builder = two_face::syntax::extra_newlines().into_builder();
    builder
        .add_from_folder(manifest_dir.join("syntaxes"), true)
        .expect("the vendored syntaxes in crates/affe/syntaxes are valid .sublime-syntax files");
    let syntaxes = builder.build();

    dump_to_uncompressed_file(&syntaxes, out_dir.join("syntaxes.bin"))
        .expect("the syntax set can be written to OUT_DIR");
}

/// The version `affe -v` reports (see the module docs).
fn version(dir: &Path) -> String {
    println!("cargo:rerun-if-env-changed=AFFE_VERSION");
    if let Some(version) = env::var("AFFE_VERSION").ok().filter(|v| !v.is_empty()) {
        return version;
    }
    let Some(described) = git(
        dir,
        &[
            "describe",
            "--tags",
            "--always",
            "--match",
            "[0-9]*.[0-9]*.[0-9]*",
        ],
    ) else {
        return "dev".to_owned();
    };
    // Rerun when a commit, checkout or tag changes what `git describe` prints. Only paths that
    // exist: cargo reruns the script on every build for a missing one.
    let mut watched = vec![
        "HEAD".to_owned(),
        "packed-refs".to_owned(),
        "refs/tags".to_owned(),
    ];
    watched.extend(git(dir, &["symbolic-ref", "-q", "HEAD"]));
    for name in watched {
        if let Some(path) = git(dir, &["rev-parse", "--git-path", &name]) {
            let path = dir.join(path);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    described
}

/// The trimmed standard output of `git <args>` run in `dir`, or `None` if it fails.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}
