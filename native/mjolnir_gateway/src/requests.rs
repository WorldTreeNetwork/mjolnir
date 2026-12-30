//! The requests file: names the controller asks the gateway to obtain
//! certificates for. It sits beside the base configuration, only the
//! controller writes it, and the gateway reads `version` and each `name`
//! under `names` and nothing else.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub const FILE_NAME: &str = "cert-requests.json";
pub const MAX_BYTES: u64 = 1024 * 1024;
pub const MAX_NAMES: usize = 1000;

/// Beside the base configuration, found from its path.
pub fn path_beside(base: &Path) -> PathBuf {
    base.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(FILE_NAME)
}

/// Why a file that is there was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Io,
    NotRegular,
    TooLarge,
    Parse,
    Version,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Io => "io",
            Self::NotRegular => "not_regular",
            Self::TooLarge => "too_large",
            Self::Parse => "parse",
            Self::Version => "version",
        }
    }
}

/// The names of one accepted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// Of the accepted bytes.
    pub sha256: String,
    /// In file order.
    pub names: Vec<String>,
    /// Rows that are not a canonical hostname, or repeat one.
    pub skipped: usize,
    /// Valid rows after the thousandth.
    pub over_limit: usize,
}

/// One read of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// There is no file. This is a value: the list is empty.
    Missing,
    Accepted(Accepted),
    /// The digest is there when the bytes were read.
    Refused {
        kind: Refusal,
        sha256: Option<String>,
    },
}

/// Lowercase ASCII, at most 253 bytes, no wildcard, no trailing dot, no empty
/// label. The name becomes a directory, so nothing else may pass.
pub fn is_canonical_host(name: &str) -> bool {
    crate::config::is_ascii_fqdn(name) && !name.bytes().any(|b| b.is_ascii_uppercase())
}

/// A file an operator named, wherever it is and whoever owns it.
pub fn read(path: &Path) -> Read {
    from_bytes(crate::files::read_regular(path, MAX_BYTES))
}

/// The file the daemon acts on. A name in it is ordered on the operator's
/// account, so it has to be the controller's file: not a link, of root or of
/// the gateway's own user, and writable by nobody else.
pub fn read_live(path: &Path) -> Read {
    // SAFETY: no arguments, no failure.
    read_live_as(path, unsafe { libc::geteuid() })
}

/// The same read by another process, for a gateway that runs as user `own`.
pub fn read_live_as(path: &Path, own: u32) -> Read {
    let read = crate::files::read_record(path, MAX_BYTES, |meta| {
        use std::os::unix::fs::MetadataExt;
        check_owner(meta.uid(), own, meta.mode())
    });
    if let Err(err) = &read {
        if err.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), error = %err, "certificate requests were not read");
        }
    }
    from_bytes(read)
}

fn check_owner(owner: u32, own: u32, mode: u32) -> std::io::Result<()> {
    if owner != 0 && owner != own {
        return Err(std::io::Error::other(format!(
            "it belongs to user {owner}, not to root or the gateway's user"
        )));
    }
    if mode & 0o022 != 0 {
        return Err(std::io::Error::other(format!(
            "its mode {:o} lets others write it",
            mode & 0o7777
        )));
    }
    Ok(())
}

fn from_bytes(read: std::io::Result<Vec<u8>>) -> Read {
    let refused = |kind| Read::Refused { kind, sha256: None };
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(err) => {
            return match err.kind() {
                std::io::ErrorKind::NotFound => Read::Missing,
                std::io::ErrorKind::InvalidInput => refused(Refusal::NotRegular),
                std::io::ErrorKind::InvalidData => refused(Refusal::TooLarge),
                _ => refused(Refusal::Io),
            };
        }
    };
    parse(&bytes)
}

pub fn parse(bytes: &[u8]) -> Read {
    let sha256 = hex::encode(Sha256::digest(bytes));
    let refused = |kind| Read::Refused {
        kind,
        sha256: Some(sha256.clone()),
    };
    // A key written twice keeps its last value, as in the controller's reader.
    let Ok(document) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return refused(Refusal::Parse);
    };
    let Some(document) = document.as_object() else {
        return refused(Refusal::Parse);
    };
    if document.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return refused(Refusal::Version);
    }
    let Some(rows) = document.get("names").and_then(|names| names.as_array()) else {
        return refused(Refusal::Parse);
    };
    let mut names: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut skipped = 0;
    let mut over_limit = 0;
    for row in rows {
        let name = row
            .get("name")
            .and_then(|name| name.as_str())
            .filter(|name| is_canonical_host(name));
        match name {
            Some(name) if seen.insert(name) => {
                if names.len() < MAX_NAMES {
                    names.push(name.to_owned());
                } else {
                    over_limit += 1;
                }
            }
            _ => skipped += 1,
        }
    }
    Read::Accepted(Accepted {
        sha256,
        names,
        skipped,
        over_limit,
    })
}

/// Where the list the issuer holds came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum InForce {
    /// Nothing was accepted in this process.
    #[default]
    None,
    Missing,
    File(Accepted),
}

impl InForce {
    /// The list after one read. A refused read keeps the previous list.
    pub fn after(&self, read: &Read) -> Self {
        match read {
            Read::Missing => Self::Missing,
            Read::Accepted(accepted) => Self::File(accepted.clone()),
            Read::Refused { .. } => self.clone(),
        }
    }

    pub fn names(&self) -> &[String] {
        match self {
            Self::File(accepted) => &accepted.names,
            Self::None | Self::Missing => &[],
        }
    }

    pub fn source(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Missing => "missing",
            Self::File(_) => "file",
        }
    }

    pub fn sha256(&self) -> Option<&str> {
        match self {
            Self::File(accepted) => Some(&accepted.sha256),
            Self::None | Self::Missing => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(bytes: &[u8]) -> Accepted {
        match parse(bytes) {
            Read::Accepted(accepted) => accepted,
            other => panic!("{other:?}"),
        }
    }

    fn refusal(read: Read) -> (Refusal, bool) {
        match read {
            Read::Refused { kind, sha256 } => (kind, sha256.is_some()),
            other => panic!("{other:?}"),
        }
    }

    fn listing(names: &[String]) -> String {
        let rows: Vec<serde_json::Value> = names
            .iter()
            .map(|name| serde_json::json!({ "name": name }))
            .collect();
        serde_json::json!({"version": 1, "names": rows}).to_string()
    }

    #[test]
    fn hostile_names_are_skipped_and_the_valid_ones_stay_in_order() {
        let long = format!("{}.example.com", "a".repeat(300));
        // 254 bytes in labels of legal length.
        let label = "b".repeat(61);
        let over = format!("{label}.{label}.{label}.{label}.example");
        assert_eq!(over.len(), 255);
        let at_limit = over[2..].to_owned();
        assert_eq!(at_limit.len(), 253);
        let names: Vec<String> = [
            "first.example.com",
            "../x",
            "a/b",
            "UPPER.example.com",
            "*.example.com",
            "a.example.com.",
            "a..example.com",
            "",
            "under_score.example.com",
            &long,
            &over,
            &at_limit,
            "second.example.com",
        ]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
        let read = accepted(listing(&names).as_bytes());
        assert_eq!(
            read.names,
            ["first.example.com", &at_limit, "second.example.com"]
        );
        assert_eq!((read.skipped, read.over_limit), (10, 0));
    }

    #[test]
    fn the_thousandth_name_is_taken_and_the_next_is_counted() {
        let names: Vec<String> = (0..1002).map(|n| format!("n{n}.example.com")).collect();
        let exact = accepted(listing(&names[..1000]).as_bytes());
        assert_eq!(exact.names, names[..1000]);
        assert_eq!((exact.skipped, exact.over_limit), (0, 0));
        let over = accepted(listing(&names).as_bytes());
        assert_eq!(over.names, names[..1000]);
        assert_eq!((over.skipped, over.over_limit), (0, 2));
    }

    #[test]
    fn a_file_of_one_mebibyte_is_accepted_and_one_byte_more_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut bytes = listing(&["a.example.com".to_owned()]).into_bytes();
        bytes.resize(1_048_576, b' ');
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(read(&path), Read::Accepted(_)));
        bytes.push(b' ');
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(refusal(read(&path)), (Refusal::TooLarge, false));
    }

    /// Every file of the corpus has the outcome its index says. The files are
    /// for the controller's reader too: `about` in the index says what has to
    /// hold between the two.
    #[test]
    fn tg60_the_corpus_of_malformed_files() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let index = std::fs::read(fixtures.join("cert-requests.expected.json")).unwrap();
        let index: serde_json::Value = serde_json::from_slice(&index).unwrap();
        let rows = index["files"].as_array().unwrap();
        let mut listed: Vec<&str> = rows
            .iter()
            .map(|row| row["file"].as_str().unwrap())
            .collect();
        for row in rows {
            let path = fixtures
                .join("cert-requests")
                .join(row["file"].as_str().unwrap());
            let got = match read(&path) {
                Read::Missing => panic!("{row}: no such file"),
                Read::Refused { kind, sha256 } => {
                    assert!(sha256.is_some(), "{row}");
                    serde_json::json!({"file": row["file"], "refused": kind.as_str()})
                }
                Read::Accepted(file) => serde_json::json!(
                    {"file": row["file"], "names": file.names, "skipped": file.skipped}
                ),
            };
            assert_eq!(&got, row);
        }
        let mut there: Vec<String> = std::fs::read_dir(fixtures.join("cert-requests"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        listed.sort();
        there.sort();
        assert_eq!(there, listed, "every file is in the index");
        assert!(there.len() >= 30);
    }

    #[test]
    fn what_is_refused_and_what_is_only_skipped() {
        let refused = |bytes: &[u8]| refusal(parse(bytes));
        assert_eq!(refused(b""), (Refusal::Parse, true));
        assert_eq!(refused(b"not json"), (Refusal::Parse, true));
        assert_eq!(refused(b"[]"), (Refusal::Parse, true));
        assert_eq!(refused(b"{\"version\":1}"), (Refusal::Parse, true));
        assert_eq!(
            refused(b"{\"version\":1,\"names\":{}}"),
            (Refusal::Parse, true)
        );
        assert_eq!(
            refused(b"{\"version\":1,\"names\":[]} x"),
            (Refusal::Parse, true)
        );
        assert_eq!(refused(b"{\"names\":[]}"), (Refusal::Version, true));
        for version in ["2", "\"1\"", "null", "-1", "1.5"] {
            let text = format!("{{\"version\":{version},\"names\":[]}}");
            assert_eq!(refused(text.as_bytes()), (Refusal::Version, true), "{text}");
        }
        let nested = format!(
            "{{\"version\":1,\"names\":{}{}}}",
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        assert_eq!(refused(nested.as_bytes()), (Refusal::Parse, true));

        let rows = accepted(
            br#"{"version":1,"names":[7,null,"a.example.com",[],{"name":7},{"name":null},{},
                {"name":"b.example.com","binding":[1]}]}"#,
        );
        assert_eq!(rows.names, ["b.example.com"]);
        assert_eq!(rows.skipped, 7);

        let twice = accepted(
            br#"{"version":1,"names":[{"name":"a.example.com"},{"name":"a.example.com"},
                {"name":"b.example.com","name":"c.example.com"}]}"#,
        );
        assert_eq!(twice.names, ["a.example.com", "c.example.com"]);
        assert_eq!(twice.skipped, 1);
    }

    #[test]
    fn members_the_gateway_does_not_know_are_ignored() {
        let read = accepted(
            br#"{"version":1,"write":"00112233445566778899aabbccddeeff",
                "names":[{"name":"ok.example.com","binding":"app","binding_ref":"shop",
                "requested_by":"u","requested_unix":1}],
                "withdrawing":["gone.example.com"],"later":{"names":["x.example.com"]}}"#,
        );
        assert_eq!(read.names, ["ok.example.com"]);
        assert_eq!((read.skipped, read.over_limit), (0, 0));
    }

    #[test]
    fn a_file_that_gives_no_bytes_has_no_digest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        assert_eq!(read(&path), Read::Missing);
        std::fs::create_dir(&path).unwrap();
        assert_eq!(refusal(read(&path)), (Refusal::NotRegular, false));
        std::fs::remove_dir(&path).unwrap();
        let fifo = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert_eq!(refusal(read(&path)), (Refusal::NotRegular, false));
        std::fs::remove_file(&path).unwrap();
        // A symlink to itself cannot be opened by any user, root included.
        std::os::unix::fs::symlink(&path, &path).unwrap();
        assert_eq!(refusal(read(&path)), (Refusal::Io, false));
        // The daemon does not follow a link, wherever it leads.
        assert_eq!(refusal(read_live(&path)), (Refusal::NotRegular, false));
    }

    #[test]
    fn tg60_the_daemon_reads_only_the_controllers_own_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let put = |mode| {
            std::fs::write(&path, listing(&["a.example.com".into()])).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        assert_eq!(read_live(&path), Read::Missing);
        for mode in [0o600, 0o640, 0o644] {
            put(mode);
            assert!(matches!(read_live(&path), Read::Accepted(_)), "{mode:o}");
        }
        for mode in [0o660, 0o666, 0o646] {
            put(mode);
            assert_eq!(refusal(read_live(&path)), (Refusal::Io, false), "{mode:o}");
            assert!(
                matches!(read(&path), Read::Accepted(_)),
                "an operator's own"
            );
        }
        put(0o640);
        let kept = dir.path().join("kept");
        std::fs::rename(&path, &kept).unwrap();
        for target in [kept, dir.path().join("nowhere")] {
            std::os::unix::fs::symlink(&target, &path).unwrap();
            let read = refusal(read_live(&path));
            assert_eq!(read, (Refusal::NotRegular, false), "{target:?}");
            std::fs::remove_file(&path).unwrap();
        }
        assert!(check_owner(0, 700, 0o100640).is_ok());
        assert!(check_owner(700, 700, 0o100640).is_ok());
        assert!(check_owner(701, 700, 0o100640).is_err());
    }

    #[test]
    fn a_refused_read_keeps_the_list_and_a_missing_file_empties_it() {
        let first = InForce::None.after(&parse(listing(&["a.example.com".into()]).as_bytes()));
        assert_eq!(first.names(), ["a.example.com"]);
        assert_eq!(first.after(&parse(b"junk")), first);
        assert_eq!(first.after(&Read::Missing), InForce::Missing);
        assert!(first.after(&Read::Missing).names().is_empty());
        assert_eq!(InForce::None.after(&parse(b"junk")), InForce::None);
    }
}
