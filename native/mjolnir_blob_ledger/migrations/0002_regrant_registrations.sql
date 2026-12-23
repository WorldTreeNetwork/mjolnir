-- Schema version 2. Existing grants keep their original lineage and counters.

CREATE TABLE regrant_registrations (
  issuer TEXT NOT NULL,
  namespace TEXT NOT NULL,
  grant_id TEXT NOT NULL,
  parent_grant_id TEXT NOT NULL,
  signed_parent_grant_id TEXT,
  parent_ceiling INTEGER NOT NULL CHECK (parent_ceiling > 0),
  parent_expires_at INTEGER NOT NULL,
  holder_fingerprint BLOB NOT NULL CHECK (length(holder_fingerprint) = 32),
  recipient_fingerprint BLOB NOT NULL CHECK (length(recipient_fingerprint) = 32),
  session_id BLOB NOT NULL CHECK (length(session_id) = 32),
  nonce BLOB NOT NULL CHECK (length(nonce) = 32),
  parent_token_identity BLOB NOT NULL CHECK (length(parent_token_identity) = 32),
  scope_digest BLOB NOT NULL CHECK (length(scope_digest) = 32),
  PRIMARY KEY (issuer, namespace, grant_id),
  UNIQUE (issuer, namespace, parent_grant_id, nonce),
  FOREIGN KEY (issuer, namespace, grant_id)
    REFERENCES grants (issuer, namespace, grant_id),
  FOREIGN KEY (issuer, namespace, parent_grant_id)
    REFERENCES grants (issuer, namespace, grant_id),
  FOREIGN KEY (issuer, namespace, signed_parent_grant_id)
    REFERENCES grants (issuer, namespace, grant_id)
);
