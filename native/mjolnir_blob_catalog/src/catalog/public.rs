// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;
use mjolnir_blob_publication::Visibility;

impl Catalog {
    /// Resolve membership and liveness under one catalog lock. With an exact
    /// release, never substitute a different live pin for the same root.
    pub fn public_member(
        &self,
        root: BlobRoot,
        exact: Option<RecordId>,
    ) -> Result<Signed<Release>, ReadError> {
        let mut inner = self.inner()?;
        inner.readable()?;
        let now = self.now(&mut inner);
        let conn = &inner.conn;
        let mut statement = conn
            .prepare_cached(
                "SELECT l.name,l.record_id FROM pins p JOIN releases l ON l.record_id=p.release_id
             WHERE p.root=?1 AND (?2 IS NULL OR l.record_id=?2)
             AND (?2 IS NOT NULL OR l.ended_at IS NULL)",
            )
            .map_err(Error::from)?;
        let rows = statement
            .query_map(
                params![root.as_bytes(), exact.map(|id| *id.as_bytes())],
                |row| Ok((row.get::<_, String>(0)?, RecordId::from_bytes(row.get(1)?))),
            )
            .map_err(Error::from)?;
        for row in rows {
            let (name, id) = row.map_err(Error::from)?;
            let name =
                PublicationName::new(name).map_err(|_| Error::Corrupt("publication name"))?;
            let target =
                db::release(conn, &name, id)?.ok_or(Error::Corrupt("missing pinned release"))?;
            let record = target.signed.record();
            if record.visibility != Visibility::Public {
                continue;
            }
            if record.ns != self.namespace
                || record.name != name
                || id != target.signed.id()
                || !record.artifacts.iter().any(|a| a.root == root)
            {
                return Err(Error::Corrupt("release membership mismatch").into());
            }
            if target.withdrawn || now >= target.ends {
                if exact.is_some() {
                    return Err(if target.withdrawn {
                        ReadError::Withdrawn
                    } else {
                        ReadError::Ended
                    });
                }
                continue;
            }
            return Ok(target.signed);
        }
        Err(ReadError::NotFound)
    }
}
