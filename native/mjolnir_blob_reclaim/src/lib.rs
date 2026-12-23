// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Read-only reclamation planner for one object root (design D12).
//!
//! Combines [`Catalog::root_reference`](mjolnir_blob_catalog::Catalog::root_reference)
//! across every namespace the caller can open, plus attestations the catalog
//! does not store: inventory completeness, receipt freshness, private grants,
//! read leases, and late writes. Missing attestations are injected as blocks.
//! Nothing here deletes, hides, or contacts a bucket.

use mjolnir_blob_catalog::{Catalog, RootReference};
use mjolnir_blob_publication::{BlobRoot, NamespaceId};

/// Seven days after the last pin or receipt ended (D12).
pub const GRACE_SECONDS: u64 = 7 * 86_400;
/// Receipt and response lifetime. A scan older than this skew is stale (D13).
pub const RECEIPT_SKEW_SECONDS: u64 = 300;
/// Hidden B2 versions stay restorable this long. This crate does not hide or restore.
pub const HIDDEN_VERSION_SECONDS: u64 = 30 * 86_400;

/// Gates a dry-run plan does not discharge. See the README.
pub const REMAINING_B2_GATES: &[&str] = &[
    "prove the managed bucket has versioning enabled",
    "select one confirmed object version id; never a journal key",
    "hide that version instead of deleting it",
    "keep the hidden version restorable for 30 days",
    "load the reclaim key only in a future command, separate from serving",
    "leave commit markers and envelopes untouched",
    "do not treat incomplete multipart uploads as catalog roots",
    "a later upload of a hidden root must wait or receive 503",
];

/// What the operator asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Blob bytes addressed by a Bao root.
    Object(BlobRoot),
    /// A publication record. Never reclaimable.
    Record,
}

/// Caller attestation. `None` is missing evidence, not a claim of absence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub inventory: Option<Inventory>,
    pub receipt_scan: Option<ReceiptScan>,
    pub private_resources: Option<Vec<PrivateHold>>,
    pub leases: Option<Vec<LeaseHold>>,
    /// Writes that may have landed after the catalogs were read.
    pub late_writes: Option<LateWrites>,
}

impl Evidence {
    /// Every section omitted. Planning this fails closed.
    pub const fn absent() -> Self {
        Self {
            inventory: None,
            receipt_scan: None,
            private_resources: None,
            leases: None,
            late_writes: None,
        }
    }
}

/// Whether the catalog slice is the whole fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inventory {
    /// Exact identities from the independent inventory.
    Complete { namespaces: Vec<NamespaceId> },
    /// The operator knows the list is short or unverified.
    Incomplete,
}

/// What a receipt sweep saw. The catalog folds pins and receipts into `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiptScan {
    Fresh {
        observed_at: u64,
        live: Vec<LiveReceipt>,
    },
    /// The sweep is known to be behind the catalogs.
    Stale { observed_at: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveReceipt {
    pub namespace: NamespaceId,
    pub root: BlobRoot,
    pub expires: u64,
}

/// A private grant or other non-catalog resource naming a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivateHold {
    pub root: BlobRoot,
    /// `None` has no known end and blocks. A past `until` does not.
    pub until: Option<u64>,
}

/// An active read lease. A response cannot outlive the grace period, but a
/// lease that has not ended still blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseHold {
    pub root: BlobRoot,
    pub until: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LateWrites {
    /// No write observed, and the witness covers through `through` inclusive.
    NoneSeen {
        through: u64,
    },
    Seen,
}

/// One namespace, already read. Prefer [`read_hold`] so the value comes from
/// the catalog rather than a reconstructed struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamespaceHold {
    pub namespace: NamespaceId,
    pub reference: RootReference,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadFailure {
    #[error("catalog hold could not be read")]
    Catalog,
}

/// One catalog's `root_reference` for `root`.
pub fn read_hold(catalog: &Catalog, root: BlobRoot) -> Result<NamespaceHold, ReadFailure> {
    let reference = catalog
        .root_reference(root)
        .map_err(|_| ReadFailure::Catalog)?;
    Ok(NamespaceHold {
        namespace: catalog.namespace(),
        reference,
    })
}

/// Why the root stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// Required attestation was omitted and injected as missing.
    EvidenceMissing {
        what: &'static str,
    },
    InventoryIncomplete,
    StaleReceipts,
    DuplicateNamespace,
    CatalogUnread,
    RecordsNeverReclaimed,
    ActiveAdmission {
        namespace: NamespaceId,
    },
    /// `until` is still in the future and no fresh receipt accounts for it.
    Pin {
        namespace: NamespaceId,
        until: u64,
    },
    LiveReceipt {
        namespace: NamespaceId,
        expires: u64,
    },
    /// Receipt scan and catalog `until` disagree.
    ReceiptDisagrees {
        namespace: NamespaceId,
    },
    Grace {
        eligible_at: u64,
    },
    RecoveryHold {
        until: u64,
    },
    PrivateResource,
    Lease,
    LateWrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Local D12 checks passed at `at`. Not a delete, hide, or B2 call.
    /// `HIDDEN_VERSION_SECONDS` and [`REMAINING_B2_GATES`] still apply.
    DryRunEligible,
    Blocked(Vec<Block>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub at: u64,
    pub decision: Decision,
}

impl Plan {
    pub fn is_dry_run_eligible(&self) -> bool {
        matches!(self.decision, Decision::DryRunEligible)
    }
}

/// Read every catalog, then plan. A read error becomes [`Block::CatalogUnread`].
pub fn plan_catalogs(at: u64, target: Target, catalogs: &[&Catalog], evidence: &Evidence) -> Plan {
    let root = match target {
        Target::Object(root) => root,
        Target::Record => {
            return plan_holds(at, target, &[], evidence);
        }
    };
    let mut holds = Vec::with_capacity(catalogs.len());
    let mut unread = false;
    for catalog in catalogs {
        match read_hold(catalog, root) {
            Ok(hold) => holds.push(hold),
            Err(ReadFailure::Catalog) => unread = true,
        }
    }
    let mut plan = plan_holds(at, target, &holds, evidence);
    if unread {
        push_block(&mut plan, Block::CatalogUnread);
    }
    plan
}

/// Plan from holds already taken from [`read_hold`]. Same fail-closed rules.
pub fn plan_holds(at: u64, target: Target, holds: &[NamespaceHold], evidence: &Evidence) -> Plan {
    let mut blocks = Vec::new();
    if matches!(target, Target::Record) {
        blocks.push(Block::RecordsNeverReclaimed);
    }
    inject_gaps(&mut blocks, evidence);
    match &evidence.inventory {
        Some(Inventory::Incomplete) => blocks.push(Block::InventoryIncomplete),
        Some(Inventory::Complete { namespaces })
            if namespaces.is_empty()
                || namespaces.len() != holds.len()
                || namespaces
                    .iter()
                    .any(|id| !holds.iter().any(|h| h.namespace == *id))
                || holds.iter().any(|h| !namespaces.contains(&h.namespace)) =>
        {
            blocks.push(Block::InventoryIncomplete);
        }
        Some(Inventory::Complete { .. }) | None => {}
    }

    let scan = match &evidence.receipt_scan {
        Some(ReceiptScan::Stale { .. }) => {
            blocks.push(Block::StaleReceipts);
            None
        }
        Some(ReceiptScan::Fresh { observed_at, live })
            if observed_at.saturating_add(RECEIPT_SKEW_SECONDS) < at
                || at.saturating_add(RECEIPT_SKEW_SECONDS) < *observed_at =>
        {
            blocks.push(Block::StaleReceipts);
            None
        }
        Some(ReceiptScan::Fresh { live, .. }) => Some(live.as_slice()),
        None => None,
    };

    let mut seen = Vec::with_capacity(holds.len());
    for hold in holds {
        if seen.contains(&hold.namespace) {
            blocks.push(Block::DuplicateNamespace);
            continue;
        }
        seen.push(hold.namespace);
        if matches!(target, Target::Record) {
            continue;
        }
        classify_hold(at, target, hold, scan, &mut blocks);
    }

    if let Target::Object(root) = target {
        if scan.is_some_and(|rows| {
            rows.iter()
                .any(|r| r.root == root && !seen.contains(&r.namespace))
        }) {
            blocks.push(Block::InventoryIncomplete);
        }
        let private = evidence
            .private_resources
            .iter()
            .flatten()
            .filter(|h| h.root == root)
            .map(|h| (h.until, Block::PrivateResource));
        let leases = evidence
            .leases
            .iter()
            .flatten()
            .filter(|h| h.root == root)
            .map(|h| (h.until, Block::Lease));
        for (until, kind) in private.chain(leases) {
            match until {
                Some(end) if end <= at => {
                    if at - end < GRACE_SECONDS {
                        blocks.push(Block::Grace {
                            eligible_at: end.saturating_add(GRACE_SECONDS),
                        });
                    }
                }
                _ => blocks.push(kind),
            }
        }
    }
    match evidence.late_writes {
        Some(LateWrites::Seen) => blocks.push(Block::LateWrite),
        Some(LateWrites::NoneSeen { through }) if through < at => blocks.push(Block::LateWrite),
        Some(LateWrites::NoneSeen { .. }) | None => {}
    }

    Plan {
        at,
        decision: if blocks.is_empty() {
            Decision::DryRunEligible
        } else {
            Decision::Blocked(blocks)
        },
    }
}

fn inject_gaps(blocks: &mut Vec<Block>, evidence: &Evidence) {
    for (present, what) in [
        (evidence.inventory.is_some(), "inventory"),
        (evidence.receipt_scan.is_some(), "receipt_scan"),
        (evidence.private_resources.is_some(), "private_resources"),
        (evidence.leases.is_some(), "leases"),
        (evidence.late_writes.is_some(), "late_writes"),
    ] {
        if !present {
            blocks.push(Block::EvidenceMissing { what });
        }
    }
}

fn classify_hold(
    at: u64,
    target: Target,
    hold: &NamespaceHold,
    scan: Option<&[LiveReceipt]>,
    blocks: &mut Vec<Block>,
) {
    let Target::Object(root) = target else {
        return;
    };
    let reference = hold.reference;
    if reference.in_progress {
        blocks.push(Block::ActiveAdmission {
            namespace: hold.namespace,
        });
    }
    if at < reference.recovery_hold {
        blocks.push(Block::RecoveryHold {
            until: reference.recovery_hold,
        });
    }
    let live_here = scan.and_then(|rows| {
        rows.iter()
            .filter(|row| row.namespace == hold.namespace && row.root == root && row.expires > at)
            .map(|row| row.expires)
            .max()
    });
    if let Some(expires) = live_here {
        blocks.push(Block::LiveReceipt {
            namespace: hold.namespace,
            expires,
        });
        if reference.until.is_none_or(|end| end < expires) {
            blocks.push(Block::ReceiptDisagrees {
                namespace: hold.namespace,
            });
        }
    }
    if let Some(end) = reference.until {
        if end > at {
            let explained = live_here.is_some_and(|expires| expires >= end);
            if scan.is_some() && !explained {
                blocks.push(Block::Pin {
                    namespace: hold.namespace,
                    until: end,
                });
            }
        } else if at - end < GRACE_SECONDS {
            blocks.push(Block::Grace {
                eligible_at: end.saturating_add(GRACE_SECONDS),
            });
        }
    }
}

fn push_block(plan: &mut Plan, block: Block) {
    match &mut plan.decision {
        Decision::DryRunEligible => plan.decision = Decision::Blocked(vec![block]),
        Decision::Blocked(blocks) => blocks.push(block),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_evidence_is_injected_and_blocks() {
        let plan = plan_holds(1, Target::Record, &[], &Evidence::absent());
        let Decision::Blocked(blocks) = &plan.decision else {
            panic!("eligible");
        };
        assert!(blocks.contains(&Block::RecordsNeverReclaimed));
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::EvidenceMissing { what: "inventory" })));
        assert!(!plan.is_dry_run_eligible());
    }
}
