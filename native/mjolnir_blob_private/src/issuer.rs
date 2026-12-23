// SPDX-License-Identifier: AGPL-3.0-or-later
//! Qualification-only bridge for a verified regrant. No HTTP or signing key.
use crate::{Clock, Manifests};
use mjolnir_blob_auth::{ChildRegistration, RegrantHost};
use mjolnir_blob_ledger::{
    GrantId, GrantKey, GrantRegistration, IssuerId, Ledger, Namespace, RegrantRegistration,
};
use std::sync::{Arc, Mutex};

/// Construct on a blocking worker with a provisioned ledger. All cooperating
/// issuers and gateways must use that same ledger and monotonic policy epoch.
pub struct IssuerState {
    ledger: Mutex<Ledger>,
    clock: Arc<dyn Clock>,
    manifests: Arc<dyn Manifests>,
}

impl IssuerState {
    pub fn new(ledger: Ledger, clock: Arc<dyn Clock>, manifests: Arc<dyn Manifests>) -> Self {
        Self {
            ledger: Mutex::new(ledger),
            clock,
            manifests,
        }
    }
}

impl RegrantHost for IssuerState {
    fn live_epoch(&self, issuer: &str, namespace: &str) -> Option<u64> {
        let epoch = self
            .ledger
            .lock()
            .ok()?
            .epoch(
                &IssuerId::parse(issuer).ok()?,
                &Namespace::parse(namespace).ok()?,
            )
            .ok()?;
        u64::try_from(epoch).ok()
    }
    fn manifest(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        self.manifests.manifest(digest)
    }
    fn register_child(&self, child: &ChildRegistration) -> Option<()> {
        let parent = &child.parent;
        let parent_key = GrantKey {
            issuer: IssuerId::parse(&child.issuer).ok()?,
            namespace: Namespace::parse(&child.namespace).ok()?,
            grant_id: GrantId::parse(&parent.grant_id).ok()?,
        };
        let mut ledger = self.ledger.lock().ok()?;
        let now = self.clock.unix();
        if now < child.now || now >= child.expires_at || now >= parent.expires_at {
            return None;
        }
        ledger
            .register_child(&RegrantRegistration {
                child: GrantRegistration {
                    key: GrantKey {
                        grant_id: GrantId::parse(&child.grant_id).ok()?,
                        ..parent_key.clone()
                    },
                    parent: Some(parent_key),
                    ceiling: i64::try_from(child.budget).ok()?,
                    epoch: i64::try_from(child.epoch).ok()?,
                    expires_at: i64::try_from(child.expires_at).ok()?,
                    now: i64::try_from(now).ok()?,
                },
                signed_parent_grant_id: parent
                    .parent_grant_id
                    .as_deref()
                    .map(GrantId::parse)
                    .transpose()
                    .ok()?,
                parent_ceiling: i64::try_from(parent.ceiling).ok()?,
                parent_expires_at: i64::try_from(parent.expires_at).ok()?,
                holder_fingerprint: hex::decode(&parent.holder).ok()?.try_into().ok()?,
                recipient_fingerprint: hex::decode(&child.holder).ok()?.try_into().ok()?,
                session_id: parent.session_id,
                nonce: parent.nonce,
                parent_token_identity: parent.token_identity,
                scope_digest: child.scope_digest,
            })
            .ok()
    }
}
