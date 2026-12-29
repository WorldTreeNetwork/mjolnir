//! Regression checks for the unit invariant (D16, U1 to U5). They catch a
//! change that breaks the invariant. They do not prove it.

use std::path::Path;

#[test]
fn the_unit_file_stays_within_u3_to_u5() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../systemd/mjolnir-gateway.service");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    for forbidden in [
        "Delegate=",
        "KillMode=",
        "ExecStop=",
        "ExecStartPre=",
        "ExecStartPost=",
        "ExecStopPost=",
        "ExecCondition=",
    ] {
        assert!(!text.contains(forbidden), "{forbidden} is set");
    }
    let starts: Vec<_> = text.lines().filter(|line| line.starts_with("ExecStart=")).collect();
    assert_eq!(starts, ["ExecStart=/usr/local/bin/mjolnir-gateway"]);
    let reloads: Vec<_> = text.lines().filter(|line| line.starts_with("ExecReload=")).collect();
    assert_eq!(reloads, ["ExecReload=/bin/kill -HUP $MAINPID"]);
    assert!(text.contains("RuntimeDirectory=mjolnir-gateway"));
    assert!(text.contains("RuntimeDirectoryMode=0750"));
}

#[test]
fn the_gateway_starts_a_process_only_for_the_owner_lookup() {
    // U1. Allow-list: `src/acme.rs` `Command::new("id")` at the `--owner`
    // path, and the two `Command::new` calls in that file's tests. A new
    // call site, or any `fork`, fails this.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut hits = Vec::new();
    for entry in std::fs::read_dir(&root).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (number, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.contains("Command::new") || trimmed.contains("libc::fork") || trimmed.contains(".fork(") {
                hits.push(format!(
                    "{}:{}:{trimmed}",
                    path.file_name().unwrap().to_string_lossy(),
                    number + 1
                ));
            }
        }
    }
    assert_eq!(
        hits.len(),
        3,
        "process start sites changed (allow-list is the three Command::new in acme.rs): {hits:#?}"
    );
    assert!(hits.iter().all(|hit| hit.starts_with("acme.rs:")), "{hits:#?}");
}
