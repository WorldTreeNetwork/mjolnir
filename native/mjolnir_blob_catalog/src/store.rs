// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ordered commit journal, as the catalog needs it from managed B2.

use mjolnir_blob_publication::{BlobRoot, NamespaceId};

/// Identifies one writer's turn. Higher epochs replace lower ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WriterEpoch(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Created {
    /// The object is durable.
    New,
    /// The key already held an object. Its content was not changed.
    Exists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The request had no effect and never will. Use this only with proof,
    /// for example a refused connection.
    #[error("the store did not accept the request")]
    NotWritten,
    /// Any other failure, including a timeout. A create may still take effect.
    #[error("the store did not answer")]
    Unavailable,
    /// A newer writer holds the journal.
    #[error("the writer epoch is no longer current")]
    Fenced,
    /// One key has more than one content, or an object is over the read limit.
    #[error("the store holds conflicting content for a key")]
    Conflicting,
}

/// Object storage with create-only keys and writer fencing.
///
/// Safety depends on every rule here. An adapter that cannot keep one must
/// return an error instead of guessing.
///
/// - `create` never replaces an object, even against a concurrent `create`.
/// - After `claim_writer` returns, no `create` with an earlier epoch takes
///   effect, **including one already in flight**. This is what turns "not found"
///   into confirmed absence.
/// - `read` and `list` see every completed `create`.
///
/// Calls block. Run the catalog on a blocking thread, and give every call a
/// deadline.
pub trait JournalStore: Send + Sync {
    /// Start a new writer epoch.
    ///
    /// `None` takes over from whoever held it. `Some(held)` succeeds only while
    /// `held` is still current, and returns [`StoreError::Fenced`] otherwise.
    fn claim_writer(&self, held: Option<WriterEpoch>) -> Result<WriterEpoch, StoreError>;

    fn create(&self, epoch: WriterEpoch, key: &str, bytes: &[u8]) -> Result<Created, StoreError>;

    /// The whole object, or `None` if the key is certainly absent. An object
    /// longer than `limit` is [`StoreError::Conflicting`].
    fn read(&self, key: &str, limit: usize) -> Result<Option<Vec<u8>>, StoreError>;

    /// Up to `limit` keys under `prefix`, in byte order, strictly after `after`.
    /// An empty page is the end.
    fn list(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, StoreError>;
}

/// `publication/v1/{ns}/commits/`
pub fn commit_prefix(ns: NamespaceId) -> String {
    format!("publication/v1/{ns}/commits/")
}

/// `publication/v1/{ns}/commits/{20-digit-index}`
pub fn commit_key(ns: NamespaceId, index: u64) -> String {
    format!("{}{index:020}", commit_prefix(ns))
}

/// `publication/v1/{ns}/envelopes/{digest}`, keyed by BLAKE3 of the envelope.
pub fn envelope_key(ns: NamespaceId, digest: BlobRoot) -> String {
    format!("publication/v1/{ns}/envelopes/{digest}")
}
