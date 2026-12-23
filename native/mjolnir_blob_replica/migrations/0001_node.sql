-- SPDX-License-Identifier: AGPL-3.0-or-later
CREATE TABLE node (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    id BLOB NOT NULL CHECK (length(id) = 32),
    authority BLOB NOT NULL CHECK (length(authority) = 32),
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    seq INTEGER NOT NULL CHECK (seq >= 0)
) STRICT;

-- `held` is the receipt: the whole object and its proof index were read back,
-- matched the root and were synced before the row said so.
-- `charged` counts against the quota in every state.
CREATE TABLE object (
    root BLOB PRIMARY KEY CHECK (length(root) = 32),
    len INTEGER NOT NULL CHECK (len >= 0),
    state TEXT NOT NULL CHECK (state IN ('filling', 'held', 'damaged', 'deleting')),
    charged INTEGER NOT NULL CHECK (charged >= 0),
    epoch INTEGER NOT NULL,
    seq INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX object_scrub ON object (state, seq);

-- Local record that this node's files for a tombstoned object were unlinked.
CREATE TABLE erased (
    root BLOB PRIMARY KEY CHECK (length(root) = 32),
    epoch INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
