//! `mj spawn` for a base of kind `bun-microkernel` (add-bun-microkernel-guest).
//!
//! The client selects the entry and every `--files` match under `--path`,
//! packs only those as a gzipped tar, and sends it base64 in
//! `app_tar_gz_b64` on `POST /api/vms`. The host extracts, validates again,
//! resolves the pin, and either packs and boots the image or (with
//! `dry_run`) answers the file list and the kernel command line.
//!
//! Env values are sent to the host and never printed: the dry run and every
//! error show env keys only.

use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The catalog alias. Used only to guess whether a `[targets.<name>]` with
/// none of the microkernel-only keys is a microkernel target; the host
/// decides the kind from the base's `guest.json` either way.
pub const ALIAS: &str = "bun-microkernel";

/// Above this the JSON body passes the host's 8 MB request limit once base64
/// has grown it by a third.
pub const MAX_UPLOAD_BYTES: usize = 5_800_000;

const RESERVED_ENV_KEYS: &[&str] = &[
    "BUN_APP",
    "PATH",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
];

/// One microkernel spawn, from flags or from a target. Two specs that are
/// equal produce the same request and so the same dry-run output.
#[derive(Clone, PartialEq, Eq)]
pub struct MkSpawn {
    pub base: String,
    pub runtime: Option<String>,
    pub command: String,
    pub files: Vec<String>,
    pub port: Option<u16>,
    pub memory_mb: Option<u32>,
    pub env: BTreeMap<String, String>,
    pub path: PathBuf,
}

impl std::fmt::Debug for MkSpawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MkSpawn")
            .field("base", &self.base)
            .field("runtime", &self.runtime)
            .field("command", &self.command)
            .field("files", &self.files)
            .field("port", &self.port)
            .field("memory_mb", &self.memory_mb)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .field("path", &self.path)
            .finish()
    }
}

/// The flag form's inputs, as clap hands them over.
pub struct MkFlags<'a> {
    pub base: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub runtime: Option<&'a str>,
    pub command: Option<&'a str>,
    pub files: &'a [String],
    pub port: Option<u16>,
    pub memory_mb: Option<u32>,
    pub env: &'a [String],
    pub path: &'a str,
}

impl MkFlags<'_> {
    /// Any flag that only a microkernel spawn takes.
    pub fn wants_microkernel(&self) -> bool {
        self.kind == Some("bun-microkernel")
            || self.runtime.is_some()
            || self.command.is_some()
            || !self.files.is_empty()
            || self.port.is_some()
            || !self.env.is_empty()
    }
}

pub fn from_flags(f: &MkFlags<'_>) -> Result<MkSpawn> {
    if let Some(kind) = f.kind {
        if kind != "bun-microkernel" {
            bail!("--runtime, --command, --files, --port and --env are for a base of kind bun-microkernel, not --kind {kind}");
        }
    }
    let Some(command) = f.command else {
        bail!("a bun-microkernel spawn needs --command \"bun <file>\"");
    };
    let mut env = BTreeMap::new();
    for pair in f.env {
        let (k, v) = parse_env_flag(pair)?;
        if env.insert(k.clone(), v).is_some() {
            bail!("--env {k} given twice");
        }
    }
    let spec = MkSpawn {
        base: f.base.unwrap_or(ALIAS).to_string(),
        runtime: f.runtime.map(str::to_string),
        command: command.to_string(),
        files: f.files.to_vec(),
        port: f.port,
        memory_mb: f.memory_mb,
        env,
        path: PathBuf::from(f.path),
    };
    check(&spec)?;
    Ok(spec)
}

/// Is `[targets.<name>]` a microkernel target? True when it uses a key only
/// microkernel targets have (`runtime`, `files`), or its base is the alias or
/// one of its pins. Otherwise the Linux target path runs, and the host
/// refuses it if the base turns out to be bun-microkernel.
pub fn is_microkernel_target(raw: &str, name: &str) -> Result<bool> {
    let t = target_table(raw, name)?;
    let base = t.get("base").and_then(|v| v.as_str()).unwrap_or("");
    Ok(t.contains_key("runtime")
        || t.contains_key("files")
        || base == ALIAS
        || base.starts_with("bun-microkernel-"))
}

fn target_table(raw: &str, name: &str) -> Result<toml::map::Map<String, toml::Value>> {
    let value: toml::Value = toml::from_str(raw).context("mjolnir.toml is not valid TOML")?;
    let t = value
        .get("targets")
        .and_then(|t| t.get(name))
        .with_context(|| format!("mjolnir.toml has no [targets.{name}]"))?;
    t.as_table()
        .cloned()
        .with_context(|| format!("[targets.{name}] must be a table"))
}

/// Read `base`, `runtime`, `files`, `command`, `port`, `memory_mb` and `env`
/// from `[targets.<name>]`. Flags given alongside `--target` override.
pub fn from_target(raw: &str, name: &str, path: &Path, overrides: &MkFlags<'_>) -> Result<MkSpawn> {
    let t = target_table(raw, name)?;
    let str_key = |k: &str| -> Result<Option<String>> {
        match t.get(k) {
            None => Ok(None),
            Some(toml::Value::String(s)) => Ok(Some(s.clone())),
            Some(other) => bail!("[targets.{name}] {k} must be a string, got {other}"),
        }
    };
    let base = str_key("base")?.unwrap_or_else(|| ALIAS.to_string());
    let runtime = str_key("runtime")?;
    let command = str_key("command")?
        .with_context(|| format!("[targets.{name}] needs command = \"bun <file>\""))?;
    let files = match t.get("files") {
        None => Vec::new(),
        Some(toml::Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .with_context(|| format!("[targets.{name}] files must be strings"))
            })
            .collect::<Result<_>>()?,
        Some(other) => bail!("[targets.{name}] files must be an array, got {other}"),
    };
    let port = match t.get("port") {
        None => None,
        Some(toml::Value::Integer(n)) if (1..=65_535).contains(n) => Some(*n as u16),
        Some(other) => bail!("[targets.{name}] port must be 1-65535, got {other}"),
    };
    let memory_mb = match t.get("memory_mb") {
        None => None,
        Some(toml::Value::Integer(n)) if (1..=32_768).contains(n) => Some(*n as u32),
        Some(other) => bail!("[targets.{name}] memory_mb must be an integer, got {other}"),
    };
    let mut env = BTreeMap::new();
    if let Some(e) = t.get("env") {
        let e = e
            .as_table()
            .with_context(|| format!("[targets.{name}.env] must be a table"))?;
        for (k, v) in e {
            let toml::Value::String(s) = v else {
                bail!("[targets.{name}.env] {k} must be a string");
            };
            env.insert(k.clone(), s.clone());
        }
    }
    for pair in overrides.env {
        let (k, v) = parse_env_flag(pair)?;
        env.insert(k, v);
    }
    let spec = MkSpawn {
        base: overrides.base.map(str::to_string).unwrap_or(base),
        runtime: overrides.runtime.map(str::to_string).or(runtime),
        command: overrides.command.map(str::to_string).unwrap_or(command),
        files: if overrides.files.is_empty() {
            files
        } else {
            overrides.files.to_vec()
        },
        port: overrides.port.or(port),
        memory_mb: overrides.memory_mb.or(memory_mb),
        env,
        path: path.to_path_buf(),
    };
    check(&spec)?;
    Ok(spec)
}

/// The same refusals the host makes, made before anything is read or sent.
pub fn check(spec: &MkSpawn) -> Result<()> {
    let entry = parse_command(&spec.command)?;
    validate_rel(&entry)?;
    for g in &spec.files {
        validate_rel(g)?;
    }
    if let Some(mb) = spec.memory_mb {
        if mb < 64 {
            bail!("--memory {mb} is below the bun-microkernel floor of 64 MB");
        }
    }
    if let Some(r) = &spec.runtime {
        let ok = r
            .strip_prefix("bun@")
            .map(|v| {
                let parts: Vec<&str> = v.split('.').collect();
                parts.len() == 3
                    && parts
                        .iter()
                        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
            })
            .unwrap_or(false);
        if !ok {
            bail!("runtime must be an exact bun@X.Y.Z, got {r}");
        }
    }
    for (k, v) in &spec.env {
        validate_env_key(k)?;
        if v.contains('\0') {
            bail!("env {k} contains NUL");
        }
    }
    if spec.env.len() > 128 {
        bail!("at most 128 env keys");
    }
    Ok(())
}

/// `bun <file>` or `bun run <file>` → `<file>`.
pub fn parse_command(cmd: &str) -> Result<String> {
    let words: Vec<&str> = cmd.split(' ').filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        ["bun", "run", file] => Ok(file.to_string()),
        ["bun", file] if *file != "run" => Ok(file.to_string()),
        _ => bail!("command must be `bun <file>` or `bun run <file>`, got `{cmd}`"),
    }
}

/// Relative, no `..`, not empty, no NUL. Same rule as the host's.
pub fn validate_rel(path: &str) -> Result<()> {
    if path.is_empty()
        || path.contains('\0')
        || path.starts_with('/')
        || path.split('/').any(|s| s == "..")
    {
        bail!("`{path}` must be a relative path inside --path (no leading / and no ..)");
    }
    Ok(())
}

/// `K=V` → (K, V). The value may hold `=` and may be empty. Errors name the
/// key, never the value.
pub fn parse_env_flag(pair: &str) -> Result<(String, String)> {
    let Some((k, v)) = pair.split_once('=') else {
        bail!("--env takes KEY=VALUE");
    };
    validate_env_key(k)?;
    Ok((k.to_string(), v.to_string()))
}

fn validate_env_key(k: &str) -> Result<()> {
    let mut chars = k.chars();
    let first_ok = chars
        .next()
        .map(|c| c.is_ascii_alphabetic() || c == '_')
        .unwrap_or(false);
    if !first_ok || k.len() > 128 || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!(
            "env key `{}` is not an environment identifier",
            k.chars().take(128).collect::<String>()
        );
    }
    if RESERVED_ENV_KEYS.contains(&k) {
        bail!("env key {k} is reserved");
    }
    Ok(())
}

/// Select the entry and every match of `globs` under `root`: entry first,
/// then the rest sorted, without duplicates. A symlink is followed only when
/// it resolves inside `root`; one that escapes is refused. Directories are
/// not matched themselves, only the files in them.
pub fn select(root: &Path, entry: &str, globs: &[String]) -> Result<Vec<String>> {
    validate_rel(entry)?;
    let canon_root = root
        .canonicalize()
        .with_context(|| format!("--path {} does not exist", root.display()))?;

    let entry_path = root.join(entry);
    if std::fs::symlink_metadata(&entry_path).is_err() {
        bail!("entry {entry} is not in {}", root.display());
    }
    inside(&canon_root, &entry_path, entry)?;
    if !entry_path.is_file() {
        bail!("entry {entry} is not a file");
    }

    let mut set = globset::GlobSetBuilder::new();
    for g in globs {
        validate_rel(g)?;
        let glob = globset::GlobBuilder::new(g)
            .literal_separator(true)
            .build()
            .with_context(|| format!("bad --files pattern `{g}`"))?;
        set.add(glob);
    }
    let set = set.build().context("bad --files patterns")?;

    let mut rest = std::collections::BTreeSet::new();
    if !globs.is_empty() {
        let walker = ignore::WalkBuilder::new(root)
            .standard_filters(false)
            .follow_links(false)
            .build();
        for item in walker {
            let item = item.context("failed to walk --path")?;
            let path = item.path();
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel_s = rel.to_string_lossy().replace('\\', "/");
            if rel_s.is_empty() || rel_s == ".git" || rel_s.starts_with(".git/") {
                continue;
            }
            let ft = item.file_type();
            if ft.map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            // A glob that names a directory takes the files under it, as on
            // the host (`Image.select/3`).
            let matched = set.is_match(&rel_s)
                || rel_s
                    .match_indices('/')
                    .any(|(i, _)| set.is_match(&rel_s[..i]));
            if !matched {
                continue;
            }
            inside(&canon_root, path, &rel_s)?;
            if !path.is_file() {
                continue;
            }
            if rel_s != entry {
                rest.insert(rel_s);
            }
        }
    }
    let mut out = vec![entry.to_string()];
    out.extend(rest);
    Ok(out)
}

fn inside(canon_root: &Path, path: &Path, rel: &str) -> Result<()> {
    let real = path
        .canonicalize()
        .with_context(|| format!("{rel} is a dangling symlink"))?;
    if !real.starts_with(canon_root) {
        bail!("{rel} is a symlink out of --path");
    }
    Ok(())
}

/// Gzipped tar of `files` (relative to `root`), regular files only: a
/// symlink inside the root is stored as the file it points at.
pub fn build_tar_gz(root: &Path, files: &[String]) -> Result<Vec<u8>> {
    use flate2::write::GzEncoder;
    use flate2::Compression;

    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    tar.follow_symlinks(true);
    tar.mode(tar::HeaderMode::Deterministic);
    for rel in files {
        let bytes = std::fs::read(root.join(rel)).with_context(|| format!("read {rel}"))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        tar.append_data(&mut header, rel, bytes.as_slice())
            .with_context(|| format!("add {rel} to the upload"))?;
    }
    let gz = tar.into_inner().context("finalize tar")?;
    gz.finish().context("finalize gzip")
}

/// The `POST /api/vms` body. `env` values are in it; never print it.
pub fn request_body(spec: &MkSpawn, tar_gz: &[u8], dry_run: bool) -> serde_json::Value {
    use base64::Engine;
    let mut body = serde_json::json!({
        "base_image": spec.base,
        "kind": "bun-microkernel",
        "command": spec.command,
        "files": spec.files,
        "env": spec.env,
        "app_tar_gz_b64": base64::engine::general_purpose::STANDARD.encode(tar_gz),
    });
    if let Some(r) = &spec.runtime {
        body["runtime"] = serde_json::json!(r);
    }
    if let Some(p) = spec.port {
        body["port"] = serde_json::json!(p);
    }
    if let Some(m) = spec.memory_mb {
        body["memory_mb"] = serde_json::json!(m);
    }
    if dry_run {
        body["dry_run"] = serde_json::json!(true);
    }
    body
}

/// Select, check the size, and build the request body.
pub fn prepare(spec: &MkSpawn, dry_run: bool) -> Result<(Vec<String>, serde_json::Value)> {
    let entry = parse_command(&spec.command)?;
    let files = select(&spec.path, &entry, &spec.files)?;
    let tar = build_tar_gz(&spec.path, &files)?;
    if tar.len() > MAX_UPLOAD_BYTES {
        bail!(
            "the selected files compress to {} bytes; a spawn upload is limited to {} bytes. Narrow --files",
            tar.len(),
            MAX_UPLOAD_BYTES
        );
    }
    Ok((files.clone(), request_body(spec, &tar, dry_run)))
}

/// Text for a dry-run response. The host returns env keys only.
pub fn format_dry_run(resp: &serde_json::Value) -> String {
    let s = |k: &str| {
        resp.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let mut out = String::new();
    let alias = s("alias");
    if alias.is_empty() {
        out.push_str(&format!("guest: {}\n", s("pin")));
    } else {
        out.push_str(&format!("guest: {alias} → {}\n", s("pin")));
    }
    out.push_str(&format!("bun: {}\n", s("bun_version")));
    out.push_str(&format!("entry: {}\n", s("entry")));
    if let Some(p) = resp.get("port").and_then(|v| v.as_u64()) {
        out.push_str(&format!("port: {p}\n"));
    }
    if let Some(m) = resp.get("memory_mb").and_then(|v| v.as_u64()) {
        out.push_str(&format!("memory: {m} MB\n"));
    }
    let keys: Vec<String> = resp
        .get("env_keys")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !keys.is_empty() {
        out.push_str(&format!("env: {}\n", keys.join(", ")));
    }
    out.push_str("files:\n");
    if let Some(files) = resp.get("files").and_then(|v| v.as_array()) {
        for f in files {
            if let Some(f) = f.as_str() {
                out.push_str(&format!("  /app/{f}\n"));
            }
        }
    }
    out.push_str(&format!("cmdline: {}\n", s("cmdline")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "mj-mk-{tag}-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn flags<'a>(
        command: Option<&'a str>,
        files: &'a [String],
        env: &'a [String],
        path: &'a str,
    ) -> MkFlags<'a> {
        MkFlags {
            base: Some("bun-microkernel"),
            kind: None,
            runtime: None,
            command,
            files,
            port: Some(3000),
            memory_mb: None,
            env,
            path,
        }
    }

    #[test]
    fn command_forms() {
        assert_eq!(
            parse_command("bun dist/server.js").unwrap(),
            "dist/server.js"
        );
        assert_eq!(
            parse_command("bun run dist/server.js").unwrap(),
            "dist/server.js"
        );
        assert!(parse_command("node dist/server.js").is_err());
        assert!(parse_command("bun run").is_err());
        assert!(parse_command("bun a b").is_err());
    }

    #[test]
    fn relative_paths_only() {
        assert!(validate_rel("dist/server.js").is_ok());
        assert!(validate_rel("public/**").is_ok());
        assert!(validate_rel("/etc/passwd").is_err());
        assert!(validate_rel("../x").is_err());
        assert!(validate_rel("a/../../x").is_err());
        assert!(validate_rel("").is_err());
    }

    #[test]
    fn env_flag_parsing() {
        assert_eq!(parse_env_flag("A=b=c").unwrap(), ("A".into(), "b=c".into()));
        assert_eq!(parse_env_flag("A=").unwrap(), ("A".into(), "".into()));
        assert!(parse_env_flag("A").is_err());
        assert!(parse_env_flag("1A=x").is_err());
        let err = parse_env_flag("PATH=s3cr3t-value").unwrap_err().to_string();
        assert!(err.contains("PATH"));
        assert!(!err.contains("s3cr3t-value"));
        let err = parse_env_flag("BAD-KEY=s3cr3t-value")
            .unwrap_err()
            .to_string();
        assert!(!err.contains("s3cr3t-value"));
    }

    #[test]
    fn flags_need_command_and_reject_other_kinds() {
        let none: Vec<String> = vec![];
        assert!(from_flags(&flags(None, &none, &none, ".")).is_err());
        let mut f = flags(Some("bun x.js"), &none, &none, ".");
        f.kind = Some("unikernel");
        assert!(from_flags(&f).is_err());
        let mut f = flags(Some("bun x.js"), &none, &none, ".");
        f.memory_mb = Some(32);
        assert!(from_flags(&f).unwrap_err().to_string().contains("64"));
        let mut f = flags(Some("bun x.js"), &none, &none, ".");
        f.runtime = Some("bun@latest");
        assert!(from_flags(&f).is_err());
        let abs = vec!["/etc/**".to_string()];
        assert!(from_flags(&flags(Some("bun x.js"), &abs, &none, ".")).is_err());
        assert!(from_flags(&flags(Some("bun ../x.js"), &none, &none, ".")).is_err());
    }

    #[test]
    fn select_entry_first_sorted_deduped() {
        let root = tmp("sel");
        write(&root, "dist/server.js", "x");
        write(&root, "public/hello.txt", "hi");
        write(&root, "public/a/b.css", "b");
        write(&root, "node_modules/hono/index.js", "nm");
        let globs = vec!["public/**".to_string(), "dist/*.js".to_string()];
        let files = select(&root, "dist/server.js", &globs).unwrap();
        assert_eq!(
            files,
            vec!["dist/server.js", "public/a/b.css", "public/hello.txt"]
        );
        // A glob naming a directory takes the files under it.
        let dir = vec!["public".to_string()];
        assert_eq!(
            select(&root, "dist/server.js", &dir).unwrap(),
            vec!["dist/server.js", "public/a/b.css", "public/hello.txt"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn select_entry_missing() {
        let root = tmp("miss");
        let err = select(&root, "dist/server.js", &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("dist/server.js"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn select_refuses_symlink_escape_and_follows_inner() {
        let root = tmp("sym");
        let outside = tmp("outside");
        write(&outside, "secret.txt", "s");
        write(&root, "dist/server.js", "x");
        write(&root, "real/ok.txt", "ok");
        std::fs::create_dir_all(root.join("public")).unwrap();
        std::os::unix::fs::symlink(root.join("real/ok.txt"), root.join("public/ok.txt")).unwrap();
        let globs = vec!["public/**".to_string()];
        assert_eq!(
            select(&root, "dist/server.js", &globs).unwrap(),
            vec!["dist/server.js", "public/ok.txt"]
        );
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("public/leak.txt"))
            .unwrap();
        let err = select(&root, "dist/server.js", &globs)
            .unwrap_err()
            .to_string();
        assert!(err.contains("public/leak.txt"), "{err}");
        // An entry that is itself an escaping symlink.
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("evil.js")).unwrap();
        assert!(select(&root, "evil.js", &[]).is_err());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn tarball_holds_regular_files_at_relative_paths() {
        let root = tmp("tar");
        write(&root, "dist/server.js", "console.log(1)");
        write(&root, "public/hello.txt", "hi");
        let gz =
            build_tar_gz(&root, &["dist/server.js".into(), "public/hello.txt".into()]).unwrap();
        let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(gz.as_slice()));
        let names: Vec<String> = ar
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["dist/server.js", "public/hello.txt"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    const TOML: &str = r#"
start_command = "bun dist/server.js"
port = 3000
[targets.edge]
base = "bun-microkernel"
command = "bun dist/server.js"
files = ["public/**"]
port = 3000
[targets.edge.env]
GREETING = "hush-value"
[targets.dev]
base = "ubuntu-24.04"
command = "bun run dev"
"#;

    #[test]
    fn target_and_flags_make_the_same_request() {
        let root = tmp("eq");
        write(&root, "dist/server.js", "x");
        write(&root, "public/hello.txt", "hi");
        let path = root.to_str().unwrap();
        let none: Vec<String> = vec![];
        let no_override = MkFlags {
            base: None,
            kind: None,
            runtime: None,
            command: None,
            files: &none,
            port: None,
            memory_mb: None,
            env: &none,
            path,
        };
        let from_t = from_target(TOML, "edge", &root, &no_override).unwrap();

        let files = vec!["public/**".to_string()];
        let env = vec!["GREETING=hush-value".to_string()];
        let from_f = from_flags(&flags(Some("bun dist/server.js"), &files, &env, path)).unwrap();
        assert_eq!(from_t, from_f);

        let (lt, bt) = prepare(&from_t, true).unwrap();
        let (lf, bf) = prepare(&from_f, true).unwrap();
        assert_eq!(lt, lf);
        assert_eq!(bt, bf);
        assert_eq!(bt["dry_run"], serde_json::json!(true));
        assert_eq!(bt["env"]["GREETING"], serde_json::json!("hush-value"));
        // Debug never shows a value.
        assert!(!format!("{from_t:?}").contains("hush-value"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn target_detection() {
        assert!(is_microkernel_target(TOML, "edge").unwrap());
        assert!(!is_microkernel_target(TOML, "dev").unwrap());
        assert!(is_microkernel_target(
            "[targets.p]\nbase = \"bun-microkernel-1.4.5-20261205\"\ncommand = \"bun a.js\"\n",
            "p"
        )
        .unwrap());
    }

    #[test]
    fn dry_run_text_is_the_same_for_the_same_response_and_has_no_values() {
        let resp = serde_json::json!({
            "dry_run": true,
            "kind": "bun-microkernel",
            "alias": "bun-microkernel",
            "pin": "bun-microkernel-1.4.5-20261208",
            "bun_version": "1.4.5",
            "entry": "dist/server.js",
            "files": ["dist/server.js", "public/hello.txt"],
            "cmdline": "console=ttyS0 ip=<guest-ip>::10.200.0.1:255.255.0.0::eth0:off MJ_ENV=vsock BUN_APP=/app/dist/server.js",
            "port": 3000,
            "memory_mb": 128,
            "env_keys": ["GREETING"]
        });
        let text = format_dry_run(&resp);
        assert!(text.contains("guest: bun-microkernel → bun-microkernel-1.4.5-20261208"));
        assert!(text.contains("  /app/public/hello.txt"));
        assert!(text.contains("cmdline: console=ttyS0"));
        assert!(text.contains("env: GREETING"));
        assert!(!text.contains("hush-value"));
        assert_eq!(text, format_dry_run(&resp));
    }
}
