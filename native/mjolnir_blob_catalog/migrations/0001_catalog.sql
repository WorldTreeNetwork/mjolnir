-- mjolnir-blob-catalog schema version 1.
-- Applied once when PRAGMA user_version is 0. Other versions refuse to open.
-- Everything except receipts and the reservation is derived from the journal.

CREATE TABLE catalog (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  ns BLOB NOT NULL CHECK (length(ns) = 32),
  tip_index INTEGER NOT NULL CHECK (tip_index >= 0),
  tip_digest BLOB CHECK (tip_digest IS NULL OR length(tip_digest) = 32),
  clock_floor INTEGER NOT NULL CHECK (clock_floor >= 0),
  -- Reclaim nothing before this time: receipts may have been lost.
  recovery_hold INTEGER NOT NULL CHECK (recovery_hold >= 0),
  CHECK ((tip_index = 0) = (tip_digest IS NULL))
) STRICT;

-- One row per applied commit marker.
CREATE TABLE records (
  idx INTEGER PRIMARY KEY CHECK (idx >= 1),
  record_id BLOB NOT NULL UNIQUE CHECK (length(record_id) = 32),
  kind TEXT NOT NULL CHECK (kind IN ('authority', 'release', 'head', 'withdrawal')),
  envelope BLOB NOT NULL,
  marker BLOB NOT NULL,
  accepted_at INTEGER NOT NULL
) STRICT;

CREATE TABLE authorities (
  seq INTEGER PRIMARY KEY CHECK (seq >= 1),
  record_id BLOB NOT NULL UNIQUE REFERENCES records (record_id)
) STRICT;

CREATE TABLE releases (
  record_id BLOB PRIMARY KEY REFERENCES records (record_id),
  name TEXT NOT NULL,
  retain_until INTEGER NOT NULL,
  -- Set once when the pins end. A release never becomes live again.
  ended_at INTEGER
) STRICT;
CREATE INDEX releases_by_name ON releases (name, ended_at);

CREATE TABLE pins (
  release_id BLOB NOT NULL REFERENCES releases (record_id),
  root BLOB NOT NULL CHECK (length(root) = 32),
  length INTEGER NOT NULL CHECK (length >= 0),
  sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
  PRIMARY KEY (release_id, root)
) STRICT;
CREATE INDEX pins_by_root ON pins (root);

CREATE TABLE heads (
  name TEXT NOT NULL,
  seq INTEGER NOT NULL CHECK (seq >= 1),
  record_id BLOB NOT NULL UNIQUE REFERENCES records (record_id),
  release_id BLOB NOT NULL REFERENCES releases (record_id),
  expires INTEGER NOT NULL,
  accepted_at INTEGER NOT NULL,
  PRIMARY KEY (name, seq)
) STRICT;
CREATE INDEX heads_by_target ON heads (name, release_id, seq);

CREATE TABLE withdrawals (
  release_id BLOB PRIMARY KEY REFERENCES releases (record_id),
  record_id BLOB NOT NULL UNIQUE REFERENCES records (record_id)
) STRICT;

-- Local only. Lost with the database.
CREATE TABLE receipts (
  intent_id BLOB PRIMARY KEY CHECK (length(intent_id) = 32),
  issuer BLOB NOT NULL CHECK (length(issuer) = 32),
  name TEXT NOT NULL,
  root BLOB NOT NULL CHECK (length(root) = 32),
  length INTEGER NOT NULL CHECK (length >= 0),
  sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
  expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX receipts_by_root ON receipts (root, name);

-- At most one reservation. `marker` is stored before it is first sent.
CREATE TABLE pending (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  record_id BLOB NOT NULL CHECK (length(record_id) = 32),
  envelope BLOB NOT NULL,
  marker BLOB
) STRICT;

CREATE TABLE pending_pins (
  root BLOB PRIMARY KEY CHECK (length(root) = 32),
  length INTEGER NOT NULL CHECK (length >= 0)
) STRICT;
