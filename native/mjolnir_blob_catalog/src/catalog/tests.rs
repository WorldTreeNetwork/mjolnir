//! Faults that need the private connection.

use std::sync::OnceLock;

use mjolnir_blob_publication::SoftwareSigner;

use super::*;
use crate::local::LocalStore;

const NOW: u64 = 1_800_000_000;

#[test]
fn a_confirmed_commit_that_sqlite_cannot_apply_stops_reads_until_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
    let owner_key = PublicKey::from_identikey(
        &mjolnir_blob_publication::Signer::classical_public_key(&owner),
    )
    .unwrap();
    let catalog: Arc<OnceLock<Arc<Catalog>>> = Arc::default();
    let seen = catalog.clone();
    let config = Config {
        state_dir: dir.path().to_owned(),
        namespace: owner_key.namespace(),
        policy: Policy::default(),
        history_policy: Policy::default(),
        limits: Limits::with_bytes(1 << 20),
        store: Arc::new(LocalStore::open(dir.path().join("store")).unwrap()),
        clock: Arc::new(|| NOW),
        on_step: Some(Arc::new(move |step| {
            if step == Step::MarkerWritten {
                let inner = seen.get().unwrap().inner().unwrap();
                inner.conn.pragma_update(None, "query_only", true).unwrap();
            }
        })),
    };
    catalog
        .set(Arc::new(Catalog::open(config).unwrap()))
        .ok()
        .unwrap();
    let catalog = catalog.get().unwrap();
    catalog.reconcile().unwrap();

    let authority = Authority::first(&owner_key, NOW, NOW + 1000, vec![]);
    let authority = Signed::sign(&authority, &owner).unwrap();
    let error = catalog.commit(authority.envelope()).unwrap_err();
    assert!(matches!(error, Error::Database(_)), "{error:?}");
    assert_eq!(catalog.unready(), Some(Unready::Stale));
    let name = PublicationName::new("image").unwrap();
    assert!(matches!(
        catalog.resolve(&name),
        Err(ReadError::Unavailable(Error::Unready(Unready::Stale)))
    ));

    let inner = catalog.inner().unwrap();
    inner.conn.pragma_update(None, "query_only", false).unwrap();
    drop(inner);
    assert_eq!(
        catalog.reconcile().unwrap().reservation,
        Some(Reservation::Committed(authority.id()))
    );
    assert_eq!(
        catalog.commit(authority.envelope()).unwrap().outcome,
        Outcome::Unchanged
    );
}

#[test]
fn sqlite_runs_with_wal_full_sync_and_an_exclusive_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let ns = NamespaceId::from_bytes([1; 32]);
    let conn = db::open(&path, ns, || 0).unwrap();
    let text = |name| conn.pragma_query_value(None, name, |r| r.get::<_, String>(0));
    let number = |name| conn.pragma_query_value(None, name, |r| r.get::<_, i64>(0));
    assert_eq!(text("journal_mode").unwrap(), "wal");
    assert_eq!(text("locking_mode").unwrap(), "exclusive");
    assert_eq!(number("synchronous").unwrap(), 2);
    assert_eq!(number("foreign_keys").unwrap(), 1);
    assert!(db::open(&path, ns, || 0).is_err());

    conn.pragma_update(None, "user_version", 2).unwrap();
    drop(conn);
    assert!(matches!(
        db::open(&path, ns, || 0),
        Err(Error::UnsupportedSchema(2))
    ));
}
