//! Regression checks for the unit invariant (D16, U1 to U5). They catch a
//! change that breaks the invariant. They do not prove it.

use std::path::Path;

/// The values of `key` in a unit file, comments left out.
fn values<'a>(unit: &'a str, key: &str) -> Vec<&'a str> {
    unit.lines()
        .filter(|line| !line.trim_start().starts_with(['#', ';']))
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
        .collect()
}

#[test]
fn the_unit_file_stays_within_u3_to_u5() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../systemd/mjolnir-gateway.service");
    let unit = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    for forbidden in [
        "Delegate",
        "KillMode",
        "ExecStop",
        "ExecStartPre",
        "ExecStartPost",
        "ExecStopPost",
        "ExecCondition",
    ] {
        assert!(values(&unit, forbidden).is_empty(), "{forbidden} is set");
    }
    assert_eq!(
        values(&unit, "ExecStart"),
        ["/usr/local/bin/mjolnir-gateway"]
    );
    assert_eq!(values(&unit, "ExecReload"), ["/bin/kill -HUP $MAINPID"]);
    assert_eq!(values(&unit, "RuntimeDirectory"), ["mjolnir-gateway"]);
    assert_eq!(values(&unit, "RuntimeDirectoryMode"), ["0750"]);
}

/// `function` or `tests::function` around each line of `source` that starts a
/// process.
fn process_starts(source: &str) -> Vec<String> {
    const STARTS: [&str; 7] = [
        "Command::new",
        "fork(",
        "posix_spawn",
        "libc::exec",
        "libc::system",
        "libc::clone",
        "SYS_clone",
    ];
    let mut found = Vec::new();
    let mut function = "";
    let mut tests = "";
    for line in source.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        if line == "mod tests {" {
            tests = "tests::";
        }
        if let Some((before, after)) = line.split_once("fn ") {
            // `fn` as a keyword, not the end of a word.
            if before.is_empty() || before.ends_with(' ') {
                function = after.split(['(', '<']).next().unwrap();
            }
        }
        if STARTS.iter().any(|start| line.contains(start)) {
            found.push(format!("{tests}{function}"));
        }
    }
    found
}

fn sources(dir: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let source = std::fs::read_to_string(&path).unwrap();
            let sites = process_starts(&source).into_iter();
            found.extend(sites.map(|site| format!("{name} {site}")));
        }
    }
}

/// U1: the serving gateway starts no process. The one call outside tests is
/// the `id` of the `--owner` subcommand, in `lookup_unix_user`.
#[test]
fn the_gateway_starts_a_process_only_for_the_owner_lookup() {
    let mut found = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    found.sort();
    let (tests, serving): (Vec<_>, Vec<_>) =
        found.iter().partition(|site| site.contains(" tests::"));
    assert_eq!(
        serving,
        ["acme.rs id_flag"],
        "a process is started in the gateway"
    );
    assert_eq!(tests.len(), 2, "{tests:?}");
    assert!(
        tests.iter().all(|site| site.starts_with("acme.rs ")),
        "{tests:?}"
    );

    let acme = include_str!("../src/acme.rs");
    let lookup = acme.find("fn lookup_unix_user(").unwrap();
    let flag = acme.find("fn id_flag(").unwrap();
    let next = lookup + acme[lookup..].find("\n}\n").unwrap();
    assert!(
        lookup < flag && flag < next,
        "id_flag left the owner lookup"
    );
    assert_eq!(
        acme.matches("lookup_unix_user(").count(),
        2,
        "one definition, one caller"
    );
}

#[test]
fn the_source_check_sees_a_process_start() {
    let source = "fn serve() {\n    // Command::new in a comment\n    tokio::process::Command::new(\"id\");\n}\nunsafe fn b() { libc::fork(); }\nmod tests {\n    fn c() { Command::new(\"id\"); }\n}\n";
    assert_eq!(process_starts(source), ["serve", "b", "tests::c"]);
}
