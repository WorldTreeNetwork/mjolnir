//! Stamps `mjolnir --version` with the commit the client was built from:
//! `0.1.0 (7bb8fb55 2026-12-26)`, or `7bb8fb55-dirty` when the client's own
//! sources differ from that commit.
//!
//! Without git (a source tarball, a vendored copy) it uses
//! `MJOLNIR_BUILD_COMMIT`, then `unknown`. It never fails the build.

use std::path::{Path, PathBuf};
use std::process::Command;

/// What goes into the binary, relative to this crate. Both the dirty check and
/// cargo's change tracking use this list, so editing one of these files updates
/// the marker and edits elsewhere in the repository do not cause a rebuild.
const SOURCES: &[&str] = &[
    "build.rs",
    "Cargo.toml",
    "src",
    "../mjolnir_api/Cargo.toml",
    "../mjolnir_api/src",
    "../mjolnir_protocol/Cargo.toml",
    "../mjolnir_protocol/src",
    "../Cargo.toml",
    "../Cargo.lock",
];

fn main() {
    let krate = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    println!("cargo:rerun-if-env-changed=MJOLNIR_BUILD_COMMIT");
    for source in SOURCES {
        watch(&krate.join(source));
    }

    let build = from_git(&krate)
        .or_else(from_env)
        .unwrap_or_else(|| "unknown".into());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    println!("cargo:rustc-env=MJOLNIR_VERSION={version} ({build})");
}

fn from_git(krate: &Path) -> Option<String> {
    // Unpacked inside some other repository, git would answer with that
    // repository's commit. Only trust it if it tracks this crate.
    git(krate, &["ls-files", "--error-unmatch", "Cargo.toml"])?;

    let head = git(
        krate,
        &[
            "log",
            "-1",
            "--no-show-signature",
            "--abbrev=8",
            "--format=%h %cs",
        ],
    )?;
    let (commit, date) = head.split_once(' ')?;
    watch_head(krate);

    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(SOURCES);
    let dirty = match git(krate, &status) {
        Some(changes) if changes.is_empty() => "",
        _ => "-dirty",
    };
    Some(format!("{commit}{dirty} {date}"))
}

fn from_env() -> Option<String> {
    let commit = std::env::var("MJOLNIR_BUILD_COMMIT").ok()?;
    let commit = commit.trim();
    // A newline here would be read by cargo as another build directive.
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    if commit.is_empty() || !commit.chars().all(plain) {
        return None;
    }
    let full_hash = commit.len() >= 40 && commit.chars().all(|c| c.is_ascii_hexdigit());
    Some(if full_hash { &commit[..8] } else { commit }.to_string())
}

/// Re-run when HEAD moves. `--git-path` resolves each file for a linked
/// worktree, where `.git` is a file and refs live in the main checkout.
fn watch_head(krate: &Path) {
    let git_path = |name: &str| git(krate, &["rev-parse", "--git-path", name]);
    let watch_git = |name: &str| {
        git_path(name).is_some_and(|path| {
            let path = krate.join(path);
            watch(&path);
            path.exists()
        })
    };

    watch_git("HEAD");
    // The reflog grows on every commit, checkout, reset and rebase. HEAD itself
    // only changes when another branch is checked out.
    if watch_git("logs/HEAD") {
        return;
    }
    // No reflog: follow the branch, which is a loose file or a packed-refs line.
    if let Some(branch) = git(krate, &["symbolic-ref", "-q", "HEAD"]) {
        if !watch_git(&branch) {
            watch_git("packed-refs");
            watch_git("refs/heads");
        }
    }
}

/// Cargo treats a watched path that does not exist as always changed, which
/// would rebuild the client on every invocation.
fn watch(path: &Path) {
    if path.exists() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// Trimmed stdout, or `None` if git is missing or refuses.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        // `status` would otherwise rewrite the index under a concurrent git.
        .arg("--no-optional-locks")
        .args(args)
        .current_dir(dir)
        // Set when cargo runs from a git hook; they would override `dir`.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}
