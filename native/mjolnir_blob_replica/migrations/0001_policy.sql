-- SPDX-License-Identifier: AGPL-3.0-or-later
CREATE TABLE policy (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    id BLOB NOT NULL CHECK (length(id) = 32),
    epoch INTEGER NOT NULL CHECK (epoch >= 0)
) STRICT;

CREATE TABLE member (
    id BLOB PRIMARY KEY CHECK (length(id) = 32),
    kind TEXT NOT NULL CHECK (kind IN ('node', 'source')),
    domain TEXT NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1))
) STRICT, WITHOUT ROWID;

-- A tombstone is a row with `deleted_epoch`. It is never removed.
CREATE TABLE object (
    root BLOB PRIMARY KEY CHECK (length(root) = 32),
    len INTEGER NOT NULL CHECK (len >= 0),
    copies INTEGER NOT NULL CHECK (copies > 0),
    deleted_epoch INTEGER UNIQUE
) STRICT, WITHOUT ROWID;
