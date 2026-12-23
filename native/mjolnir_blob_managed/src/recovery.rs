// SPDX-License-Identifier: AGPL-3.0-or-later
//! The operator supplies two independent records. A backup receipt alone
//! must never suffice as an attestation of the last committed position.

use mjolnir_blob_catalog::{CurrentFrontier, Frontier, SnapshotManifest, WriterEpoch};
use mjolnir_blob_managed::{backup::BackupVersion, host::Archive};
use mjolnir_blob_publication::NamespaceId;
use serde::{Deserialize, Serialize};

use super::Error;

#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Position {
    namespace: String,
    journal: [u8; 32],
    epoch: u64,
    entries: u64,
    chain: String,
}

impl From<Frontier> for Position {
    fn from(f: Frontier) -> Self {
        Self {
            namespace: f.namespace.to_string(),
            journal: f.journal,
            epoch: f.epoch.0,
            entries: f.entries,
            chain: f.chain.to_string(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    format: u8,
    snapshot: Position,
    digest: String,
    length: u64,
    backup_id: [u8; 16],
    version_id: String,
}

impl From<Archive> for Receipt {
    fn from(a: Archive) -> Self {
        Self {
            format: 1,
            snapshot: a.manifest.frontier.into(),
            digest: a.manifest.digest.to_string(),
            length: a.manifest.length,
            backup_id: a.version.backup_id,
            version_id: a.version.version_id,
        }
    }
}

pub fn validate(
    namespace: NamespaceId,
    receipt: &[u8],
    independent: &[u8],
) -> Result<(Archive, CurrentFrontier), Error> {
    let r: Receipt = serde_json::from_slice(receipt)?;
    let current: Position = serde_json::from_slice(independent)?;
    if r.format != 1 || current.namespace != namespace.to_string() || r.snapshot != current {
        return Err("backup does not match the trusted journal position".into());
    }
    let frontier = Frontier {
        namespace,
        journal: current.journal,
        epoch: WriterEpoch(current.epoch),
        entries: current.entries,
        chain: current.chain.parse()?,
    };
    let archive = Archive {
        manifest: SnapshotManifest {
            frontier,
            length: r.length,
            digest: r.digest.parse()?,
        },
        version: BackupVersion {
            backup_id: r.backup_id,
            version_id: r.version_id,
        },
    };
    Ok((archive, CurrentFrontier::attested(frontier)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mjolnir_blob_publication::BlobRoot;
    #[test]
    fn an_archive_is_not_a_frontier() {
        let ns = NamespaceId::from_bytes([4; 32]);
        let f = Frontier {
            namespace: ns,
            journal: [5; 32],
            epoch: WriterEpoch(9),
            entries: 4,
            chain: BlobRoot::from_bytes([7; 32]),
        };
        let archive = Archive {
            manifest: SnapshotManifest {
                frontier: f,
                length: 200,
                digest: f.chain,
            },
            version: BackupVersion {
                backup_id: [1; 16],
                version_id: "version".into(),
            },
        };
        let receipt = serde_json::to_vec(&Receipt::from(archive)).unwrap();
        let position = |f| serde_json::to_vec(&Position::from(f)).unwrap();
        assert!(validate(ns, &receipt, &receipt).is_err());
        assert!(validate(ns, &receipt, &position(Frontier { entries: 5, ..f })).is_err());
        assert!(validate(
            ns,
            &receipt,
            &position(Frontier {
                epoch: WriterEpoch(10),
                ..f
            })
        )
        .is_err());
        assert!(validate(ns, &receipt, &position(f)).is_ok());
    }
}
