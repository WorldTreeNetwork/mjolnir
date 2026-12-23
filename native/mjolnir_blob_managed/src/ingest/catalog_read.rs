// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;
use mjolnir_blob_catalog::ReadError;
use mjolnir_blob_public_read::{LookupError, PublicationLookup, PublicationSnapshot};
use mjolnir_blob_publication::{BlobRoot, PublicationName, Release};

fn status(err: ReadError) -> LookupError {
    match err {
        ReadError::NotFound => LookupError::Absent,
        ReadError::Withdrawn | ReadError::Ended => LookupError::Gone,
        _ => LookupError::Unavailable,
    }
}

impl PublicationCatalog {
    async fn lookup<T: Send + 'static>(
        &self,
        ns: NamespaceId,
        f: impl FnOnce(&Durable) -> Result<T, ReadError> + Send + 'static,
    ) -> Result<T, LookupError> {
        let entry = self.0.get(&ns).ok_or(LookupError::Absent)?;
        let catalog = entry.catalog.clone();
        let permit = entry
            .reads
            .clone()
            .try_acquire_owned()
            .map_err(|_| LookupError::Unavailable)?;
        spawn_blocking(move || {
            let _slot = permit;
            f(&catalog).map_err(status)
        })
        .await
        .map_err(|_| LookupError::Unavailable)?
    }
}

#[async_trait]
impl PublicationLookup for PublicationCatalog {
    async fn current(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
    ) -> Result<PublicationSnapshot, LookupError> {
        let name = name.clone();
        let snapshot = self
            .lookup(ns, move |catalog| catalog.resolve(&name))
            .await?;
        Ok(PublicationSnapshot {
            authority: snapshot.authority,
            head: snapshot.head,
            release: snapshot.release,
        })
    }
    async fn pinned_release(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
        id: RecordId,
    ) -> Result<Signed<Release>, LookupError> {
        let name = name.clone();
        self.lookup(ns, move |catalog| {
            catalog.pinned(&name, id).map(|r| r.release)
        })
        .await
    }
    async fn live_public_root(
        &self,
        root: BlobRoot,
        exact: Option<RecordId>,
    ) -> Result<Signed<Release>, LookupError> {
        let mut failure = LookupError::Absent;
        for ns in self.0.keys().copied() {
            match self
                .lookup(ns, move |catalog| catalog.public_member(root, exact))
                .await
            {
                Ok(record) => return Ok(record),
                Err(LookupError::Absent) => {}
                Err(LookupError::Gone) if exact.is_some() => return Err(LookupError::Gone),
                Err(_) => failure = LookupError::Unavailable,
            }
        }
        Err(failure)
    }
}
