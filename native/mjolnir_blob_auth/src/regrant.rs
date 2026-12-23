// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! D7 regrant, for local qualification only.
//!
//! The current holder asks the issuer for a narrower grant to another key.
//! This module does not exist without the `qualification` feature. The caller
//! lends the issuer key for one call, and nothing here stores it.

use std::{fmt, ops::Range};

use biscuit_auth::{
    builder::{BlockBuilder, Check},
    macros::biscuit,
    Biscuit, KeyPair,
};
use identikey_capability::{encode_bearer, parse};
use rand_core::{OsRng, RngCore};

use crate::{
    cbor,
    grant::Restriction,
    proof::token_identity,
    scope::{Member, Resource, Scope},
    transport::MAX_AUTHORIZATION,
    verifier::{
        effective_resource, evaluate, verify_profile_signature, Authenticated, Limits, Operation,
        Question,
    },
    Denial, Method, Presentation, ReadProof, Representation, SessionBinding, Verifier,
    HOLDER_AUDIENCE, PROFILE,
};

/// The child the holder asks for. `namespace`, `binding` and `now` are trusted
/// facts from the route and the connection. The rest comes from the client and
/// counts only because the holder's signature covers it.
pub struct RegrantRequest<'a> {
    pub namespace: &'a str,
    pub binding: &'a SessionBinding,
    /// Unix seconds.
    pub now: u64,
    pub root: [u8; 32],
    /// V1 grants one interval of one object.
    pub interval: Range<u64>,
    pub budget: u64,
    /// Unix seconds.
    pub expires_at: u64,
    /// `holder_fingerprint` of the recipient's Ed25519 key.
    pub recipient: [u8; 32],
}

/// The D5 tuple for a regrant. `scope_digest`, `budget` and `expires_at` are
/// the child's. `token_identity` pins the exact parent presentation.
pub struct RegrantProof<'a> {
    pub token_identity: [u8; 32],
    pub nonce: [u8; 32],
    pub service_id: &'a str,
    pub session_id: [u8; 32],
    pub scope_digest: [u8; 32],
    pub root: [u8; 32],
    pub length: u64,
    pub interval: Range<u64>,
    pub budget: u64,
    pub expires_at: u64,
    pub epoch: u64,
    pub recipient: [u8; 32],
}

impl RegrantProof<'_> {
    pub fn signing_bytes(&self) -> Vec<u8> {
        ReadProof {
            token_identity: self.token_identity,
            nonce: self.nonce,
            service_id: self.service_id,
            session_id: self.session_id,
            scope_digest: self.scope_digest,
            // `tuple` takes these two from its arguments instead.
            method: Method::Get,
            representation: Representation::Raw,
            root: self.root,
            length: self.length,
            interval: self.interval.clone(),
            budget: self.budget,
            expires_at: self.expires_at,
            epoch: self.epoch,
        }
        .tuple("regrant", "ISSUER", "grant", cbor::bytes(&self.recipient))
    }
}

/// The verified parent, as the ledger must check and record it.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParentPresentation {
    pub grant_id: String,
    /// What the token claims. It must equal the ledger's own record.
    pub parent_grant_id: Option<String>,
    /// Lowercase hex fingerprint of the key that asked.
    pub holder: String,
    /// Effective ceiling on the parent account's cumulative spend. Attenuation
    /// can make it lower than the registered one.
    pub ceiling: u64,
    /// Effective expiry, which can be earlier than the registered one.
    pub expires_at: u64,
    pub token_identity: [u8; 32],
    pub session_id: [u8; 32],
    pub nonce: [u8; 32],
}

/// One child to record. The signed token is released only after it is stored.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildRegistration {
    /// Ledger issuer label. Parent and child share it, and the namespace.
    pub issuer: String,
    pub namespace: String,
    pub parent: ParentPresentation,
    pub grant_id: String,
    /// Lowercase hex fingerprint of the recipient.
    pub holder: String,
    pub scope_digest: [u8; 32],
    pub budget: u64,
    pub epoch: u64,
    pub expires_at: u64,
    pub now: u64,
}

impl fmt::Debug for ParentPresentation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParentPresentation").finish_non_exhaustive()
    }
}

impl fmt::Debug for ChildRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChildRegistration").finish_non_exhaustive()
    }
}

/// Issuer state. `None` denies, including for every error and timeout. None of
/// these calls may read object storage.
pub trait RegrantHost {
    /// Current policy epoch. Return `None` when it is missing or stale.
    fn live_epoch(&self, issuer: &str, namespace: &str) -> Option<u64>;

    /// Canonical manifest bytes for an issuer-signed digest.
    fn manifest(&self, digest: &[u8; 32]) -> Option<Vec<u8>>;

    /// Durably record the child, or change nothing. In one transaction:
    ///
    /// 1. `epoch` equals the live epoch.
    /// 2. The parent is registered under this issuer and namespace, and its
    ///    recorded parent equals `parent.parent_grant_id`.
    /// 3. The parent and every ancestor exist, are unexpired and unrevoked, and
    ///    form a bounded chain without a cycle.
    /// 4. `grant_id` is new, and (`parent.grant_id`, `parent.nonce`) has never
    ///    registered a child, even before a restart.
    /// 5. `budget` fits what is unspent, reservations included, of
    ///    `parent.ceiling` and of every registered ancestor ceiling.
    /// 6. `expires_at` is no later than `parent.expires_at`, which is no later
    ///    than the registered expiry.
    /// 7. The child, its link and `parent` are stored together.
    ///
    /// Every later reservation by the child must also spend from each ancestor,
    /// and must keep the parent account's total within `parent.ceiling`. A
    /// ledger that cannot hold that lower ceiling on the link must refuse a
    /// `parent.ceiling` below the registered one.
    fn register_child(&self, child: &ChildRegistration) -> Option<()>;
}

/// A registered child and its token.
pub struct Regrant {
    /// Biscuit bytes for the recipient. A credential: do not log it.
    pub token: Vec<u8>,
    pub registration: ChildRegistration,
}

impl fmt::Debug for Regrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Regrant").finish_non_exhaustive()
    }
}

impl Verifier {
    /// Verify one regrant request, register the child, then return its token.
    /// `issuer_key` must be the key that signed the parent.
    ///
    /// The challenge is spent as soon as its response verifies. A child whose
    /// token is lost in transit stays registered and holds no reserved bytes.
    /// The holder asks again with a fresh challenge.
    pub fn qualify_regrant(
        &self,
        request: &RegrantRequest<'_>,
        presentation: &Presentation,
        host: &dyn RegrantHost,
        issuer_key: &KeyPair,
    ) -> Result<Regrant, Denial> {
        // 1. The current holder, on this session, once.
        let Authenticated {
            nonce,
            session_id,
            key,
            holder,
            issuer,
            token,
        } = self.authenticate(
            presentation,
            request.namespace,
            request.binding,
            request.now,
        )?;
        if issuer_key.public() != issuer.key {
            return Err(Denial::Issuer);
        }
        let parent = self.grant(&token, request.namespace)?;
        let authority = parent.authority;

        // 2. The parent may delegate, and is still good.
        let limits = Limits::new(&authority, &parent.restrictions, &holder)?;
        if !limits.may_delegate {
            return Err(Denial::Operation);
        }
        let recipient = hex::encode(request.recipient);
        // The same holder attenuates instead.
        if recipient == holder {
            return Err(Denial::Recipient);
        }
        // `Limits` matched each later holder check to the current holder, so
        // none of them can admit the recipient.
        if parent
            .restrictions
            .iter()
            .any(|limit| matches!(limit, Restriction::Holder(_)))
        {
            return Err(Denial::Holder);
        }
        if request.now >= limits.expires_at {
            return Err(Denial::Expired);
        }
        if host.live_epoch(&issuer.label, &authority.namespace) != Some(authority.epoch) {
            return Err(Denial::Epoch);
        }

        // 3. The child lies inside every parent limit. Nothing is clipped.
        let resource = effective_resource(authority.resource, &parent.restrictions, |digest| {
            host.manifest(digest)
        })?;
        let member = resource
            .members()
            .iter()
            .find(|member| *member.root() == request.root)
            .filter(|member| member.covers(&request.interval))
            .ok_or(Denial::Scope)?;
        if request.budget == 0
            || request.budget > limits.budget
            || request.expires_at <= request.now
            || request.expires_at > limits.expires_at
        {
            return Err(Denial::Scope);
        }
        let length = member.length();
        let scope = Scope {
            service_id: authority.service_id,
            namespace: authority.namespace,
            resource: Resource::Object(
                Member::new(request.root, length, vec![request.interval.clone()])
                    .ok_or(Denial::Scope)?,
            ),
            budget: request.budget,
            epoch: authority.epoch,
            expires_at: request.expires_at,
            may_delegate: false,
        };

        // 4. The current holder signed exactly this child and recipient.
        let proof = RegrantProof {
            token_identity: token_identity(&presentation.token),
            nonce,
            service_id: &self.service_id,
            session_id,
            scope_digest: scope.digest(),
            root: request.root,
            length,
            interval: request.interval.clone(),
            budget: scope.budget,
            expires_at: scope.expires_at,
            epoch: scope.epoch,
            recipient: request.recipient,
        };
        verify_profile_signature(&key, &proof.signing_bytes(), &presentation.signature)?;
        evaluate(
            &token,
            &Question {
                operation: Operation::Regrant,
                scope: &scope,
                grant_id: &authority.grant_id,
                holder: &holder,
                root: &request.root,
                interval: &request.interval,
                now: request.now,
            },
        )?;

        // 5. Sign, then read the result back as the recipient's verifier would.
        let mut id = [0; 32];
        OsRng.try_fill_bytes(&mut id).map_err(|_| Denial::Entropy)?;
        let child = Child {
            scope: &scope,
            root: &request.root,
            length,
            interval: &request.interval,
            grant_id: hex::encode(id),
            parent: &authority.grant_id,
            holder: &recipient,
        };
        let minted = child
            .sign(issuer_key, parent.checks)
            .ok_or(Denial::Internal)?;
        if "Bearer ".len() + encode_bearer(&minted).len() > MAX_AUTHORIZATION {
            return Err(Denial::Grant);
        }
        self.confirm(&minted, issuer_key, &child, request.now)?;

        // 6. Nothing leaves before the ledger has stored the child.
        let registration = ChildRegistration {
            issuer: issuer.label.clone(),
            namespace: scope.namespace.clone(),
            grant_id: child.grant_id,
            holder: recipient,
            scope_digest: proof.scope_digest,
            budget: scope.budget,
            epoch: scope.epoch,
            expires_at: scope.expires_at,
            now: request.now,
            parent: ParentPresentation {
                grant_id: authority.grant_id,
                parent_grant_id: authority.parent,
                holder,
                ceiling: limits.budget,
                expires_at: limits.expires_at,
                token_identity: proof.token_identity,
                session_id,
                nonce,
            },
        };
        host.register_child(&registration).ok_or(Denial::Lineage)?;
        Ok(Regrant {
            token: minted,
            registration,
        })
    }

    /// The minted token must mean exactly the scope the holder signed.
    fn confirm(
        &self,
        minted: &[u8],
        issuer_key: &KeyPair,
        child: &Child<'_>,
        now: u64,
    ) -> Result<(), Denial> {
        let token = parse(minted, issuer_key.public()).map_err(|_| Denial::Internal)?;
        let grant = self.grant(&token, &child.scope.namespace)?;
        let limits = Limits::new(&grant.authority, &grant.restrictions, child.holder)?;
        let read_back = Scope {
            service_id: grant.authority.service_id,
            namespace: grant.authority.namespace,
            // A child is never a manifest.
            resource: effective_resource(grant.authority.resource, &grant.restrictions, |_| None)?,
            budget: limits.budget,
            epoch: grant.authority.epoch,
            expires_at: limits.expires_at,
            may_delegate: limits.may_delegate || grant.authority.may_delegate,
        };
        if read_back != *child.scope
            || grant.authority.grant_id != child.grant_id
            || grant.authority.parent.as_deref() != Some(child.parent)
        {
            return Err(Denial::Internal);
        }
        evaluate(
            &token,
            &Question {
                operation: Operation::Read,
                scope: child.scope,
                grant_id: &child.grant_id,
                holder: child.holder,
                root: child.root,
                interval: child.interval,
                now,
            },
        )
    }
}

struct Child<'a> {
    scope: &'a Scope,
    root: &'a [u8; 32],
    length: u64,
    interval: &'a Range<u64>,
    grant_id: String,
    parent: &'a str,
    holder: &'a str,
}

impl Child<'_> {
    /// `checks` are the parent's own, carried unchanged in a second block. The
    /// authority block replaces only the holder check.
    fn sign(&self, issuer_key: &KeyPair, checks: Vec<Check>) -> Option<Vec<u8>> {
        let int = |value: u64| i64::try_from(value).ok();
        let mut token: Biscuit = biscuit!(
            r#"
            blob_profile({profile});
            blob_aud({audience});
            blob_service({service});
            blob_ns({namespace});
            blob_grant({grant});
            blob_parent({parent});
            blob_op("read");
            blob_budget({budget});
            blob_epoch({epoch});
            blob_exp({expires_at});
            blob_root({root});
            blob_len({length});
            blob_interval({start}, {end});
            check if holder($fp), $fp == {holder};
            "#,
            profile = PROFILE,
            audience = HOLDER_AUDIENCE,
            service = self.scope.service_id.as_str(),
            namespace = self.scope.namespace.as_str(),
            grant = self.grant_id.as_str(),
            parent = self.parent,
            budget = int(self.scope.budget)?,
            epoch = int(self.scope.epoch)?,
            expires_at = int(self.scope.expires_at)?,
            root = bs58::encode(self.root).into_string(),
            length = int(self.length)?,
            start = int(self.interval.start)?,
            end = int(self.interval.end)?,
            holder = self.holder,
        )
        .build(issuer_key)
        .ok()?;
        if !checks.is_empty() {
            let block = checks
                .into_iter()
                .try_fold(BlockBuilder::new(), BlockBuilder::check)
                .ok()?;
            token = token.append(block).ok()?;
        }
        token.to_vec().ok()
    }
}
