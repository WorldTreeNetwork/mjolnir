// SPDX-License-Identifier: MIT
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("mjolnir");
        fs::copy(env!("CARGO_BIN_EXE_mjolnir"), &bin).unwrap();
        symlink("mjolnir", dir.path().join("mj")).unwrap();
        Self { dir }
    }

    fn stub(&self, name: &str, exit: i32) {
        write_stub(&self.dir.path().join(name), exit);
    }

    fn run(&self, name: &str, args: &[&str]) -> Output {
        Command::new(self.dir.path().join(name))
            .args(args)
            .current_dir(self.dir.path())
            .env_clear()
            .env("HOME", self.dir.path())
            .env("MJOLNIR_PROFILE", "disposable-missing-profile")
            .env("PATH", self.dir.path().join("path"))
            .output()
            .unwrap()
    }
}

fn write_stub(path: &Path, exit: i32) {
    fs::write(
        path,
        format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >&2\nexit {exit}\n"),
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn json(output: &Output) -> Value {
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn local_hash_and_verify_work_through_both_names() {
    let fixture = Fixture::new();
    fs::write(fixture.dir.path().join("blob"), b"abc").unwrap();
    let hash = json(&fixture.run("mj", &["blob", "hash", "blob", "--json", "--offline"]));
    let root = hash["root"].as_str().unwrap();
    assert_eq!(hash["length"], 3);
    assert_eq!(
        hex::encode(bs58::decode(root).into_vec().unwrap()),
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
    );
    let args = [
        "blob", "verify", "--root", root, "--length", "3", "blob", "--json",
    ];
    assert_eq!(json(&fixture.run("mjolnir", &args))["verified"], true);
    fs::write(fixture.dir.path().join("blob"), b"xyz").unwrap();
    let mismatch = fixture.run("mjolnir", &args);
    assert_eq!(mismatch.status.code(), Some(1));
    assert!(stderr(&mismatch).contains("does not match"));
}

#[test]
fn fetch_modes_forward_and_block_offline_before_starting_the_companion() {
    let fixture = Fixture::new();
    fixture.stub("mjolnir-blob", 0);
    for (mode, action, options) in [
        (None, "fetch", ["--range", "0:16384"]),
        (
            Some("mesh"),
            "fetch-mesh",
            ["--provider", "direct,peer,127.0.0.1:7"],
        ),
        (
            Some("publication"),
            "fetch-publication",
            ["--role", "image"],
        ),
    ] {
        let mut args = vec!["blob", "get"];
        args.extend(mode);
        args.extend(options);
        args.push("--json");
        let fetched = fixture.run("mj", &args);
        assert_eq!(json(&fetched)["mode"], action);
        assert_eq!(
            stderr(&fetched),
            format!("{action}\n{}\n{}\n", options[0], options[1])
        );
        args.push("--offline");
        let offline = fixture.run("mj", &args);
        assert_eq!(offline.status.code(), Some(1));
        assert!(stderr(&offline).contains("requires network access"));
        assert!(!stderr(&offline).starts_with(action));
        args.push("--dry-run");
        let preview = fixture.run("mj", &args);
        assert_eq!(json(&preview)["dry_run"], true);
        assert!(preview.stderr.is_empty());
    }
    let help = fixture.run("mj", &["blob", "get", "mesh", "--", "--help"]);
    assert!(help.status.success(), "{help:?}");
    assert_eq!(stderr(&help), "fetch-mesh\n--help\n");
}

#[test]
fn pin_abandonment_is_available_offline() {
    let fixture = Fixture::new();
    fixture.stub("mjolnir-blob", 0);
    let result = fixture.run(
        "mj",
        &[
            "blob",
            "abandon-pin",
            "--name",
            "edgebox-image",
            "--offline",
            "--json",
        ],
    );
    assert_eq!(json(&result)["abandoned"], true);
    assert_eq!(stderr(&result), "abandon-pin\n--name\nedgebox-image\n");
}

#[test]
fn publisher_forwards_identity_and_preserves_exit_status() {
    let fixture = Fixture::new();
    fixture.stub("mjolnir-blob-publish", 2);

    let plan = fixture.run(
        "mj",
        &[
            "publish",
            "plan",
            "--offline",
            "--identity",
            "file:seed dir/key",
        ],
    );
    assert_eq!(plan.status.code(), Some(2));
    assert_eq!(stderr(&plan), "plan\n--identity\nfile:seed dir/key\n");

    let release = fixture.run(
        "mj",
        &["publish", "release", "--identity=wallet:CI", "--dry-run"],
    );
    assert_eq!(release.status.code(), Some(2));
    assert_eq!(stderr(&release), "publish\n--identity=wallet:CI\n");

    for args in [
        ["plan", "--execute", "--json"],
        ["release", "--execute", "--offline"],
        ["renew", "--dry-run", "--execute"],
    ] {
        let mut command = vec!["publish"];
        command.extend(args);
        let blocked = fixture.run("mj", &command);
        assert_eq!(blocked.status.code(), Some(1));
        assert!(stderr(&blocked).contains("--execute conflicts"));
    }
}

#[test]
fn server_maps_supported_companion_actions() {
    let fixture = Fixture::new();
    fixture.stub("mjolnir-blob-managed", 0);
    for (action, companion_action) in [
        ("status", "frontier"),
        ("init", "provision"),
        ("serve", "serve"),
        ("inventory", "inventory"),
        ("backup", "backup"),
        ("restore", "stage-restore"),
    ] {
        let normal = fixture.run("mj", &["server", "blob", action]);
        assert!(normal.status.success(), "{normal:?}");
        assert_eq!(stderr(&normal), format!("{companion_action}\n"));

        let dry = fixture.run("mj", &["server", "blob", action, "--dry-run", "--json"]);
        assert_eq!(json(&dry)["action"], companion_action);
        assert!(dry.stderr.is_empty());
    }
    let blocked = fixture.run("mj", &["server", "blob", "backup", "--offline"]);
    assert_eq!(blocked.status.code(), Some(1));
    assert!(stderr(&blocked).contains("may use network access"));
}

#[test]
fn missing_sibling_does_not_fall_back_to_path() {
    let fixture = Fixture::new();
    let path_dir: PathBuf = fixture.dir.path().join("path");
    fs::create_dir(&path_dir).unwrap();
    write_stub(&path_dir.join("mjolnir-blob"), 0);
    let output = fixture.run("mj", &["blob", "get", "--wire-budget", "42"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("install the companion beside mjolnir"));
}

#[test]
fn apply_previews_without_opening_input_and_refuses_offline() {
    let fixture = Fixture::new();
    let dry = fixture.run(
        "mj",
        &[
            "server",
            "blob",
            "apply",
            "missing",
            "--offline",
            "--dry-run",
            "--json",
        ],
    );
    let report = json(&dry);
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["url"], "http://127.0.0.1:7225/ingest/v1/records");
    let offline = fixture.run("mj", &["server", "blob", "apply", "missing", "--offline"]);
    assert_eq!(offline.status.code(), Some(1));
    assert!(stderr(&offline).contains("requires network access"));
}

#[test]
fn apply_rejects_oversized_and_nonregular_inputs_before_ingest() {
    let fixture = Fixture::new();
    fs::write(fixture.dir.path().join("large"), vec![0; 64 * 1024 + 257]).unwrap();
    fs::create_dir(fixture.dir.path().join("directory")).unwrap();
    symlink("large", fixture.dir.path().join("link")).unwrap();

    for (file, expected_error) in [
        ("large", "signed record exceeds"),
        ("directory", "must be a regular file"),
        ("link", "open blob file"),
    ] {
        let output = fixture.run("mj", &["server", "blob", "apply", file]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains(expected_error), "{output:?}");
    }
}

#[test]
fn rejects_unsafe_companions() {
    let fixture = Fixture::new();
    let helper = fixture.dir.path().join("mjolnir-blob");
    let args = ["blob", "get", "--", "--help"];

    fixture.stub("target", 0);
    symlink("target", &helper).unwrap();
    for directory in [false, true] {
        if directory {
            fs::remove_file(&helper).unwrap();
            fs::create_dir(&helper).unwrap();
        }
        let result = fixture.run("mj", &args);
        assert_eq!(result.status.code(), Some(1));
        assert!(stderr(&result).contains("must be a regular companion file"));
    }

    fs::remove_dir(&helper).unwrap();
    fixture.stub("mjolnir-blob", 0);
    for mode in [0o720, 0o702] {
        fs::set_permissions(&helper, fs::Permissions::from_mode(mode)).unwrap();
        let result = fixture.run("mj", &args);
        assert_eq!(result.status.code(), Some(1));
        assert!(stderr(&result).contains("group- or other-writable"));
    }
}

#[test]
fn companion_help_cannot_bypass_offline_or_dry_run() {
    let fixture = Fixture::new();
    fixture.stub("mjolnir-blob", 90);
    fixture.stub("mjolnir-blob-publish", 90);
    for command in [["blob", "get"], ["publish", "release"]] {
        let mut args = command.to_vec();
        args.extend(["--offline", "--", "--help"]);
        let offline = fixture.run("mj", &args);
        assert_eq!(offline.status.code(), Some(1));
        assert!(!stderr(&offline).contains("\n--help\n"));

        let mut args = command.to_vec();
        args.extend(["--dry-run", "--json", "--", "--help"]);
        let dry = fixture.run("mj", &args);
        assert_eq!(json(&dry)["dry_run"], true);
        assert!(dry.stderr.is_empty());
    }
}
