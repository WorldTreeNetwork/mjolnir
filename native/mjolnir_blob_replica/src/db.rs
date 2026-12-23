// SPDX-License-Identifier: AGPL-3.0-or-later

//! SQLite open rules shared by the policy store and the nodes.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::error::Error;

const SCHEMA_VERSION: i32 = 1;

pub(crate) struct Schema {
    pub application_id: i32,
    pub migration: &'static str,
}

/// Create the file. `fill` inserts the first rows in the same transaction as
/// the schema, so a crash leaves either nothing usable or all of it.
pub(crate) fn create(
    path: &Path,
    schema: &Schema,
    fill: impl FnOnce(&Transaction<'_>) -> Result<(), Error>,
) -> Result<Connection, Error> {
    // Exclusive creation: never adopt a file somebody else left here.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(crate::error::at("create database"))?;
    let conn = connect(path)?;
    let tx = immediate(&conn)?;
    tx.execute_batch(schema.migration)?;
    tx.pragma_update(None, "application_id", schema.application_id)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    fill(&tx)?;
    tx.commit()?;
    let parent = path.parent().ok_or(Error::Invalid("database path"))?;
    std::fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(crate::error::at("sync database directory"))?;
    Ok(conn)
}

/// Open an initialized file. A missing or empty one is an error, because an
/// unmounted SSD must not look like a fresh node.
pub(crate) fn open(path: &Path, schema: &Schema) -> Result<Connection, Error> {
    if !path
        .try_exists()
        .map_err(crate::error::at("find database"))?
    {
        return Err(Error::Uninitialized);
    }
    let conn = connect(path)?;
    let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let app: i32 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    match (version, app == schema.application_id) {
        (0, _) => Err(Error::Uninitialized),
        (SCHEMA_VERSION, true) => {
            // A receipt read from a damaged database is worth nothing.
            let ok: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
            if ok == "ok" {
                Ok(conn)
            } else {
                Err(Error::Invalid("database failed its integrity check"))
            }
        }
        (other, _) => Err(Error::UnsupportedSchema(other)),
    }
}

fn connect(path: &Path) -> Result<Connection, Error> {
    // NOFOLLOW refuses a symlink anywhere in the path. Only the last component
    // matters here, so resolve the parent first.
    let real = path
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .zip(path.file_name())
        .map(|(parent, name)| parent.join(name))
        .ok_or(Error::Uninitialized)?;
    let conn = Connection::open_with_flags(
        real,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::ZERO)?;
    // EXCLUSIVE before WAL: one process owns the file and needs no shared memory.
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    if mode != "wal" {
        return Err(Error::Invalid("WAL is not available"));
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    // macOS needs these for a flush that reaches the disk. No effect elsewhere.
    conn.pragma_update(None, "fullfsync", true)?;
    conn.pragma_update(None, "checkpoint_fullfsync", true)?;
    conn.pragma_update(None, "trusted_schema", false)?;
    conn.pragma_update(None, "cache_size", -1024)?;
    conn.pragma_update(None, "wal_autocheckpoint", 256)?;
    // Take the exclusive lock now instead of at the first change.
    immediate(&conn)?.commit()?;
    Ok(conn)
}

/// The owners never nest transactions. They hold the connection alone.
pub(crate) fn immediate(conn: &Connection) -> Result<Transaction<'_>, Error> {
    Ok(Transaction::new_unchecked(
        conn,
        TransactionBehavior::Immediate,
    )?)
}
