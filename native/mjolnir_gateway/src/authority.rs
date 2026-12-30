//! `cert authority show | set`: who may replace a name's certificate, for the
//! operator. `set` is another process than the gateway, so it takes the store
//! lock from reading the old word to the sync after the new one.

use std::path::Path;
use std::time::Duration;

use crate::declare::{Declaration, Declared, Issuer};
use crate::store::{self, Authority, AuthorityRead, StoreLock};

/// A commit section is a few file writes. A lock held longer than this has
/// something wrong with it.
const LOCK_LIMIT: Duration = Duration::from_secs(30);

fn check_name(root: &Path, name: &str) -> Result<(), String> {
    let bare = name.strip_prefix("*.").unwrap_or(name);
    if !crate::requests::is_canonical_host(bare) {
        return Err(format!("{name:?} is not a canonical lowercase hostname"));
    }
    match std::fs::symlink_metadata(store::name_dir(root, name)) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(format!("the store entry of {name} is not a directory")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("the store has no directory for {name}"))
        }
        Err(err) => Err(format!("the store cannot be read for {name}: {err}")),
    }
}

fn describe(read: &AuthorityRead) -> String {
    match read {
        AuthorityRead::Unclaimed => "unclaimed".into(),
        AuthorityRead::Word(word) => word.as_str().into(),
        AuthorityRead::Blocked(err) => format!("unusable ({err})"),
    }
}

fn describe_declaration(declaration: Option<&Declaration>) -> String {
    let Some(declaration) = declaration else {
        return "none".into();
    };
    let word = |value: serde_json::Value| value.as_str().unwrap_or("-").to_owned();
    let by = word(serde_json::json!(declaration.declared_by));
    match (declaration.issuer, declaration.reason) {
        (Some(issuer), _) => format!("{} (declared by {by})", word(serde_json::json!(issuer))),
        (None, reason) => format!("reserved ({})", word(serde_json::json!(reason))),
    }
}

/// What the issuer will do with the name.
fn outlook(read: &AuthorityRead, declaration: Option<&Declaration>, enabled: bool) -> String {
    let Some(declaration) = declaration else {
        return "no order: nothing declares the name".into();
    };
    let Some(word) = declaration.word() else {
        return match declaration.issuer {
            Some(Issuer::Manual) => "no order: a [[cert]] block serves the name".into(),
            _ => "no order: the name is reserved".into(),
        };
    };
    if !enabled {
        return "no order: ACME is off".into();
    }
    match read {
        AuthorityRead::Blocked(_) => "blocked: no order until the record is repaired".into(),
        AuthorityRead::Unclaimed => format!("claim as {} and order when due", word.as_str()),
        AuthorityRead::Word(found) if *found == word => "order as owner when due".into(),
        AuthorityRead::Word(found) if declaration.by_request() => format!(
            "held: the record says {}; release it with `cert authority set <name> request`",
            found.as_str()
        ),
        AuthorityRead::Word(found) => format!(
            "transfer from {} to {} when due, then order",
            found.as_str(),
            word.as_str()
        ),
    }
}

/// The record, the declaration on disk, and what follows from them.
pub fn show(root: &Path, declared: &Declared, enabled: bool, name: &str) -> Result<String, String> {
    check_name(root, name)?;
    let read = store::read_authority(root, name);
    let declaration = declared.get(name);
    Ok(format!(
        "name:        {name}\nrecord:      {}\ndeclaration: {}\nissuer:      {}\n",
        describe(&read),
        describe_declaration(declaration),
        outlook(&read, declaration, enabled),
    ))
}

/// Replace the record. The certificate is not touched.
pub fn set(root: &Path, name: &str, word: &str) -> Result<String, String> {
    let word = Authority::parse(word)
        .ok_or_else(|| format!("{word:?} is not dns-01, http-01 or request"))?;
    check_name(root, name)?;
    // Another user would leave files behind that the gateway cannot open.
    let owner = std::fs::metadata(root)
        .map(|meta| std::os::unix::fs::MetadataExt::uid(&meta))
        .map_err(|err| format!("{}: {err}", root.display()))?;
    if owner != unsafe { libc::geteuid() } {
        return Err(format!(
            "run this as the gateway's user (uid {owner}), the owner of {}",
            root.display()
        ));
    }
    let lock = StoreLock::take(root, LOCK_LIMIT)
        .map_err(|err| format!("the store lock cannot be taken: {err}"))?
        .ok_or("the store lock is held by another process; nothing was changed")?;
    // The directory may have been removed while this waited.
    check_name(root, name)?;
    let before = store::read_authority(root, name);
    store::write_authority(&lock, root, name, word)
        .map_err(|err| format!("the record was not written: {err}"))?;
    let after = store::read_authority(root, name);
    drop(lock);
    Ok(format!(
        "{name}: {} -> {}\nThe running gateway reads the record in its next turn for the name. \
         To act at once: systemctl reload mjolnir-gateway\n",
        describe(&before),
        describe(&after),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declare::{Base, Certificates, Yielded};

    #[test]
    fn show_says_what_the_issuer_will_do() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let yielded = |name: &str, apex: &str| Yielded {
            name: name.into(),
            apex: apex.into(),
        };
        let base = Base::new(
            None,
            &["block.example".into()],
            &[
                yielded("web.example", "web.example"),
                yielded("off.example", "off.example"),
            ],
            &[
                ("web.example".into(), Certificates::Http01),
                ("off.example".into(), Certificates::None),
            ],
        );
        let declared = Declared::new(&base, &["asked.example".into()]);
        for (name, record, wants) in [
            ("asked.example", "", "claim as request"),
            ("asked.example", "request", "order as owner"),
            ("asked.example", "http-01", "held"),
            ("asked.example", "nonsense", "blocked"),
            ("web.example", "", "claim as http-01"),
            ("web.example", "dns-01", "transfer from dns-01 to http-01"),
            ("block.example", "dns-01", "no order: a [[cert]]"),
            ("off.example", "dns-01", "no order: the name is reserved"),
            ("gone.example", "request", "no order: nothing declares"),
        ] {
            let path = store::authority_path(root, name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&path);
            if !record.is_empty() {
                std::fs::write(&path, format!("{record}\n")).unwrap();
            }
            let text = show(root, &declared, true, name).unwrap();
            assert!(text.contains(&format!("issuer:      {wants}")), "{text}");
        }
        let off = show(root, &declared, false, "web.example").unwrap();
        assert!(off.contains("no order: ACME is off"), "{off}");
    }
}
