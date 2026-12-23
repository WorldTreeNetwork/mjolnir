CREATE TABLE IF NOT EXISTS shares (
    digest BLOB PRIMARY KEY CHECK (length(digest) = 32),
    service TEXT NOT NULL,
    issuer TEXT NOT NULL,
    namespace TEXT NOT NULL,
    child TEXT NOT NULL UNIQUE,
    parent TEXT NOT NULL,
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    expires_at INTEGER NOT NULL,
    root BLOB NOT NULL CHECK (length(root) = 32),
    length INTEGER NOT NULL CHECK (length >= 0),
    first INTEGER NOT NULL CHECK (first >= 0),
    last INTEGER NOT NULL CHECK (last <= length),
    CHECK ((length = 0 AND first = 0 AND last = 0) OR first < last)
) STRICT, WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS shares_no_update BEFORE UPDATE ON shares
BEGIN SELECT RAISE(ABORT, 'immutable share'); END;
CREATE TRIGGER IF NOT EXISTS shares_no_delete BEFORE DELETE ON shares
BEGIN SELECT RAISE(ABORT, 'immutable share'); END;
