// SPDX-License-Identifier: MIT

//! Named publications from `[publish.<name>]` in `mjolnir.toml`.
//!
//! The file supplies nonsecret metadata and artifact locations. The signer,
//! provenance, origins and `--execute` come from the command line only.

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;

const MANIFEST: &str = "mjolnir.toml";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publication {
    /// Publication name sent to the publisher, not the project name.
    name: Option<String>,
    namespace: Option<String>,
    authority: Option<String>,
    artifacts: Option<Artifacts>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifacts {
    image: String,
    checksum: String,
    manifest: String,
}

/// Replace a leading project name with its publisher options. Arguments that
/// do not start with a positional name are returned unchanged.
pub(super) fn expand(action: &str, args: Vec<OsString>) -> Result<Vec<OsString>> {
    if !names_project(&args) {
        return Ok(args);
    }
    let dir = std::env::current_dir().context("locate the project directory")?;
    expand_in(&dir, action, args)
}

fn names_project(args: &[OsString]) -> bool {
    args.first()
        .is_some_and(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
}

fn expand_in(dir: &Path, action: &str, mut args: Vec<OsString>) -> Result<Vec<OsString>> {
    if !names_project(&args) {
        return Ok(args);
    }
    let bundled = match action {
        "plan" | "publish" => true,
        "renew" | "rollback" => false,
        _ => bail!("unknown publication action {action}"),
    };
    let project = args.remove(0);
    let project = project
        .to_str()
        .filter(|name| valid_project(name))
        .context("project name must use ASCII letters, digits, '-' and '_'")?;
    if args == [OsStr::new("--help")] || args == [OsStr::new("-h")] {
        return Ok(args);
    }

    ensure!(
        has_option(&args, "--key-file") || has_option(&args, "--identity") || has_short_i(&args),
        "name the signer on the command line with -i or --key-file"
    );
    let provenance: &[&str] = if bundled {
        &["--version", "--build", "--commit"]
    } else {
        &["--build", "--commit"]
    };
    for flag in provenance {
        ensure!(
            has_option(&args, flag),
            "a named publication needs {flag} on the command line"
        );
    }

    let publication = load(dir, project)?;
    ensure!(
        publication.name.is_some() || has_option(&args, "--name"),
        "[publish.{project}] needs name, or pass --name"
    );
    let mut options = Vec::new();
    if let Some(name) = publication.name {
        options.push(("--name", OsString::from(name)));
    }
    if let Some(namespace) = publication.namespace {
        options.push(("--namespace", OsString::from(namespace)));
    }
    if let Some(authority) = publication.authority {
        let path = resolve(dir, &authority, false).context("resolve authority")?;
        options.push(("--authority", path.into()));
    }
    if bundled {
        let artifacts = publication
            .artifacts
            .with_context(|| format!("{MANIFEST} has no [publish.{project}.artifacts]"))?;
        for (flag, key, value) in [
            ("--image", "image", artifacts.image),
            ("--checksum", "checksum", artifacts.checksum),
            ("--record", "manifest", artifacts.manifest),
        ] {
            let path =
                resolve(dir, &value, true).with_context(|| format!("resolve artifact {key}"))?;
            options.push((flag, path.into()));
        }
    }

    let mut expanded = Vec::with_capacity(options.len() + args.len());
    for (flag, value) in options {
        ensure!(
            !has_option(&args, flag),
            "{flag} conflicts with the value in [publish.{project}]"
        );
        // One argument per option, so a value can never be read as a flag.
        let mut option = OsString::from(flag);
        option.push("=");
        option.push(value);
        expanded.push(option);
    }
    expanded.append(&mut args);
    Ok(expanded)
}

fn valid_project(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// The publisher takes no hyphen-leading values, so each such argument is a
/// flag. Bytes keep options with non-UTF-8 values visible.
fn has_option(args: &[OsString], flag: &str) -> bool {
    args.iter()
        .any(|arg| arg.as_encoded_bytes().split(|b| *b == b'=').next() == Some(flag.as_bytes()))
}

fn has_short_i(args: &[OsString]) -> bool {
    args.iter()
        .any(|arg| arg.as_encoded_bytes().starts_with(b"-i"))
}

fn load(dir: &Path, project: &str) -> Result<Publication> {
    let (file, length) = super::open_regular_file(&dir.join(MANIFEST))
        .with_context(|| format!("read {MANIFEST} in the current directory"))?;
    ensure!(length <= MAX_MANIFEST_BYTES, "{MANIFEST} is too large");
    let mut raw = String::new();
    file.take(MAX_MANIFEST_BYTES)
        .read_to_string(&mut raw)
        .with_context(|| format!("read {MANIFEST}"))?;
    // The full parser error quotes source lines. Print only its message.
    let value: toml::Value = toml::from_str(&raw)
        .map_err(|error| anyhow!("{MANIFEST} is not valid TOML: {}", error.message()))?;
    value
        .get("publish")
        .and_then(|publish| publish.get(project))
        .with_context(|| format!("{MANIFEST} has no [publish.{project}]"))?
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| {
            anyhow!(
                "invalid [publish.{project}]: {}. Pass signer, build, origin and execution options on the command line",
                error.message()
            )
        })
}

/// Resolve a regular file below `dir` without following symlinks. With `glob`,
/// the basename may use `*` and `?` and must match exactly one entry.
fn resolve(dir: &Path, value: &str, glob: bool) -> Result<PathBuf> {
    let mut parts = Vec::new();
    for component in Path::new(value).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str().context("path is not UTF-8")?),
            Component::CurDir => {}
            _ => bail!("{value:?} must be a relative path without '..'"),
        }
    }
    let basename = parts.pop().context("path is empty")?;
    let special = |part: &str| part.contains(['*', '?', '[', ']', '{', '}', '\\']);
    ensure!(
        !parts.iter().any(|part| special(part)),
        "{value:?} may use a glob only in its basename"
    );

    let mut path = dir.to_path_buf();
    for part in parts {
        path.push(part);
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("inspect directory {}", path.display()))?;
        ensure!(
            metadata.is_dir(),
            "{} must be a directory, without symlinks",
            path.display()
        );
    }

    if special(basename) {
        ensure!(glob, "{value:?} must be a concrete path");
        ensure!(
            !basename.contains(['[', ']', '{', '}', '\\']),
            "{value:?} may use only '*' and '?' as wildcards"
        );
        path.push(single_match(&path, basename)?);
    } else {
        path.push(basename);
    }
    let metadata =
        fs::symlink_metadata(&path).with_context(|| format!("inspect {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "{} must be a regular file, without symlinks",
        path.display()
    );
    Ok(path)
}

fn single_match(dir: &Path, pattern: &str) -> Result<OsString> {
    let matcher = globset::Glob::new(pattern)
        .context("invalid glob")?
        .compile_matcher();
    let mut found = None;
    for entry in fs::read_dir(dir).with_context(|| format!("list {}", dir.display()))? {
        let name = entry
            .with_context(|| format!("list {}", dir.display()))?
            .file_name();
        let hidden = name.as_encoded_bytes().starts_with(b".") && !pattern.starts_with('.');
        if hidden || !matcher.is_match(&name) {
            continue;
        }
        ensure!(
            found.replace(name).is_none(),
            "{pattern:?} matches more than one entry in {}",
            dir.display()
        );
    }
    found.with_context(|| format!("{pattern:?} matches nothing in {}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
        runtime = "node@20"
        [publish.edgebox]
        name = "edgebox-image"
        namespace = "--execute"
        authority = "release/authority-1"
        [publish.edgebox.artifacts]
        image = "dist/*.img.xz"
        checksum = "dist/*.img.xz.sha256"
        manifest = "./dist/box.img.xz.manifest"
    "#;
    const PLAN: &[&str] = &[
        "edgebox",
        "-i",
        "file:seed",
        "--version",
        "1.0",
        "--build",
        "7",
        "--commit",
        "abc",
    ];
    const RENEW: &[&str] = &["edgebox", "--key-file=seed", "--build=7", "--commit=abc"];

    fn project(config: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(MANIFEST), config).unwrap();
        for sub in ["dist", "release"] {
            fs::create_dir(dir.path().join(sub)).unwrap();
        }
        for file in [
            "release/authority-1",
            "dist/box.img.xz",
            "dist/box.img.xz.sha256",
            "dist/box.img.xz.manifest",
            "dist/.old.img.xz",
        ] {
            fs::write(dir.path().join(file), "fixture").unwrap();
        }
        dir
    }

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn fails(dir: &Path, action: &str, args: &[&str], expected: &str) {
        let error = format!("{:#}", expand_in(dir, action, os(args)).unwrap_err());
        assert!(error.contains(expected), "{error}");
    }

    #[test]
    fn arguments_without_a_project_are_unchanged() {
        for args in [
            &[][..],
            &["--build", "7"],
            &["-i", "me"],
            &["--", "edgebox"],
        ] {
            assert_eq!(expand("plan", os(args)).unwrap(), os(args));
        }
    }

    #[test]
    fn plan_and_publish_expand_metadata_and_artifacts() {
        let dir = project(CONFIG);
        let at = |flag: &str, path: &str| {
            let mut arg = OsString::from(flag);
            arg.push(dir.path().join(path));
            arg
        };
        let mut expected = os(&["--name=edgebox-image", "--namespace=--execute"]);
        expected.extend([
            at("--authority=", "release/authority-1"),
            at("--image=", "dist/box.img.xz"),
            at("--checksum=", "dist/box.img.xz.sha256"),
            at("--record=", "dist/box.img.xz.manifest"),
        ]);
        expected.extend(os(&PLAN[1..]));
        for action in ["plan", "publish"] {
            assert_eq!(expand_in(dir.path(), action, os(PLAN)).unwrap(), expected);
        }
        assert!(!expected.contains(&OsString::from("--execute")));
    }

    #[test]
    fn renew_and_rollback_do_not_touch_artifacts() {
        let dir = project(CONFIG);
        fs::remove_dir_all(dir.path().join("dist")).unwrap();
        for action in ["renew", "rollback"] {
            let args = expand_in(dir.path(), action, os(RENEW)).unwrap();
            assert_eq!(args.len(), 6);
            assert!(!has_option(&args, "--image"));
        }
    }

    #[test]
    fn caller_must_supply_signer_and_provenance() {
        let dir = project(CONFIG);
        fails(dir.path(), "plan", &["edgebox"], "name the signer");
        for (index, flag) in [(3, "--version"), (5, "--build"), (7, "--commit")] {
            let mut args = PLAN.to_vec();
            args.drain(index..index + 2);
            fails(dir.path(), "plan", &args, flag);
        }
    }

    #[test]
    fn conflicting_options_are_refused() {
        let dir = project(CONFIG);
        for flag in [
            "--name",
            "--namespace",
            "--authority",
            "--image",
            "--checksum",
            "--record",
        ] {
            let joined = format!("{flag}=x");
            for extra in [&[flag, "x"][..], &[joined.as_str()]] {
                fails(dir.path(), "publish", &[PLAN, extra].concat(), "conflicts");
            }
        }
    }

    #[test]
    fn config_cannot_supply_caller_options() {
        for key in [
            "identity", "key_file", "wallet", "execute", "ingest", "public", "build", "commit",
            "version", "audience", "loopback", "args", "command",
        ] {
            let dir = project(&format!(
                "[publish.edgebox]\nname = 'x'\n{key} = 'secret'\n"
            ));
            fails(dir.path(), "renew", RENEW, "unknown field");
        }
        let dir = project("[publish.edgebox]\nkey = secret-value\n");
        let error = expand_in(dir.path(), "renew", os(RENEW)).unwrap_err();
        assert!(!format!("{error:?}").contains("secret-value"));
    }

    #[test]
    fn missing_configuration_is_refused() {
        let dir = project("[publish.edgebox]\nname = 'x'\n");
        fails(dir.path(), "plan", PLAN, "artifacts");
        let other = [&["other"], &RENEW[1..]].concat();
        fails(dir.path(), "renew", &other, "no [publish.other]");
        let bad = [&["../edgebox"], &RENEW[1..]].concat();
        fails(dir.path(), "renew", &bad, "project name");
        let dir = project("[publish.edgebox]\nnamespace = 'x'\n");
        fails(dir.path(), "renew", RENEW, "needs name");
    }

    #[test]
    fn unsafe_paths_and_globs_are_refused() {
        let dir = project(CONFIG);
        for (path, expected) in [
            ("", "empty"),
            ("/etc/hosts", "relative path"),
            ("dist/../dist/box.img.xz", "relative path"),
            ("*/box.img.xz", "only in its basename"),
            ("dist/**", "more than one"),
            ("dist/box*", "more than one"),
            ("dist/{box}.img.xz", "wildcards"),
            ("dist/*.zip", "matches nothing"),
            ("dist", "regular file"),
        ] {
            let error = format!("{:#}", resolve(dir.path(), path, true).unwrap_err());
            assert!(error.contains(expected), "{path}: {error}");
        }
        assert!(resolve(dir.path(), "release/*", false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_refused() {
        use std::os::unix::fs::symlink;
        let dir = project(CONFIG);
        let root = dir.path();
        symlink(root.join("dist"), root.join("linked")).unwrap();
        symlink(root.join("dist/box.img.xz"), root.join("dist/link.zip")).unwrap();
        for path in ["linked/box.img.xz", "dist/link.zip", "dist/*.zip"] {
            let error = resolve(root, path, true).unwrap_err().to_string();
            assert!(error.contains("without symlinks"), "{error}");
        }
        fs::rename(root.join(MANIFEST), root.join("real.toml")).unwrap();
        symlink(root.join("real.toml"), root.join(MANIFEST)).unwrap();
        fails(root, "renew", RENEW, "read mjolnir.toml");
    }
}
