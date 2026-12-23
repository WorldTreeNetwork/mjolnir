-- mjolnir-blob-ledger schema version 1.
-- Applied once when PRAGMA user_version is 0. Later versions refuse to open.

CREATE TABLE epochs (
  issuer TEXT NOT NULL,
  namespace TEXT NOT NULL,
  epoch INTEGER NOT NULL CHECK (epoch >= 0),
  PRIMARY KEY (issuer, namespace)
);

CREATE TABLE grants (
  issuer TEXT NOT NULL,
  namespace TEXT NOT NULL,
  grant_id TEXT NOT NULL,
  parent_issuer TEXT,
  parent_namespace TEXT,
  parent_grant_id TEXT,
  ceiling INTEGER NOT NULL CHECK (ceiling > 0),
  epoch INTEGER NOT NULL CHECK (epoch >= 0),
  expires_at INTEGER NOT NULL,
  revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1)),
  created_at INTEGER NOT NULL,
  PRIMARY KEY (issuer, namespace, grant_id),
  CHECK (
    (parent_grant_id IS NULL AND parent_issuer IS NULL AND parent_namespace IS NULL)
    OR (parent_grant_id IS NOT NULL AND parent_issuer IS NOT NULL AND parent_namespace IS NOT NULL)
  ),
  FOREIGN KEY (parent_issuer, parent_namespace, parent_grant_id)
    REFERENCES grants (issuer, namespace, grant_id)
);

CREATE TABLE counters (
  issuer TEXT NOT NULL,
  namespace TEXT NOT NULL,
  grant_id TEXT NOT NULL,
  charged INTEGER NOT NULL CHECK (charged >= 0),
  outstanding INTEGER NOT NULL CHECK (outstanding >= 0),
  PRIMARY KEY (issuer, namespace, grant_id),
  FOREIGN KEY (issuer, namespace, grant_id)
    REFERENCES grants (issuer, namespace, grant_id)
);

CREATE TABLE reservations (
  reservation_id TEXT PRIMARY KEY,
  issuer TEXT NOT NULL,
  namespace TEXT NOT NULL,
  grant_id TEXT NOT NULL,
  bytes INTEGER NOT NULL CHECK (bytes > 0),
  state TEXT NOT NULL CHECK (state IN ('reserved', 'settled')),
  completion TEXT CHECK (
    completion IS NULL
    OR completion IN ('delivered', 'disconnected', 'ambiguous')
  ),
  created_at INTEGER NOT NULL,
  settled_at INTEGER,
  CHECK (
    (state = 'reserved' AND completion IS NULL AND settled_at IS NULL)
    OR (state = 'settled' AND completion IS NOT NULL AND settled_at IS NOT NULL)
  ),
  FOREIGN KEY (issuer, namespace, grant_id)
    REFERENCES grants (issuer, namespace, grant_id)
);

CREATE INDEX reservations_open ON reservations (state);

CREATE TABLE leases (
  lease_id TEXT PRIMARY KEY,
  issuer TEXT NOT NULL,
  namespace TEXT NOT NULL,
  grant_id TEXT NOT NULL,
  scope_digest TEXT NOT NULL,
  holder_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  audience TEXT NOT NULL,
  expires_at INTEGER NOT NULL,
  FOREIGN KEY (issuer, namespace, grant_id)
    REFERENCES grants (issuer, namespace, grant_id)
);
