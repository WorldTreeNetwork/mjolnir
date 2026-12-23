// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! The decision. Every step returns a denial or continues.

use std::{fmt, ops::Range, time::Duration};

use biscuit_auth::{
    builder::{Algorithm, AuthorizerBuilder},
    macros::authorizer,
    AuthorizerLimits, Biscuit, PublicKey,
};
use identikey_auth::{verify_classical, ClassicalAlg, ClassicalPublicKey, ClassicalSignature};
use identikey_capability::{holder_fingerprint, parse};

use crate::{
    cbor,
    challenge::{Challenges, Consumed},
    grant::{self, Authority, Grant, Restriction, SignedResource},
    proof::{token_identity, Method, ReadProof, Representation},
    scope::{Manifest, Member, Resource, Scope},
    ConfigError, Denial, IssuedChallenge, Presentation, SessionBinding, GROUP, HOLDER_AUDIENCE,
    MAX_PROOF_INTERVAL, PROFILE,
};

/// Whether this process may use the profile at all.
///
/// There is no production value. Adding one is the change that records shared
/// adoption by `identikey-protocol` and API Proxy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Adoption(bool);

impl Adoption {
    /// Controlled tests with injected sessions and throwaway keys.
    #[cfg(any(test, feature = "qualification"))]
    pub fn qualification() -> Self {
        Self(true)
    }
}

/// An issuer trusted for one namespace of the configured service.
#[derive(Clone, Debug)]
pub struct TrustedIssuer {
    pub namespace: String,
    /// Ledger issuer label. Not key material.
    pub label: String,
    /// Raw Ed25519 public key.
    pub public_key: [u8; 32],
}

/// `Config::default()` is unadopted, with no issuer.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub adoption: Adoption,
    /// Stable id that `blob_service` must equal.
    pub service_id: String,
    pub issuers: Vec<TrustedIssuer>,
}

/// Trusted facts about one request, taken from the route and the connection.
pub struct ReadRequest<'a> {
    /// From route configuration, never from the client.
    pub namespace: &'a str,
    pub method: Method,
    pub representation: Representation,
    pub root: [u8; 32],
    /// The session presenting the credential now.
    pub binding: &'a SessionBinding,
    /// Unix seconds.
    pub now: u64,
}

/// Trusted lookups that need values from the signed token. None of them may
/// read object storage, an index or a cache. `None` denies.
pub trait Host {
    /// Current policy epoch. Return `None` when it is missing or stale.
    fn live_epoch(&self, issuer: &str, namespace: &str) -> Option<u64>;

    /// Canonical manifest bytes for an issuer-signed digest.
    fn manifest(&self, digest: &[u8; 32]) -> Option<Vec<u8>>;

    /// The interval the response will cover, given the signed object length.
    /// Apply the gateway's own rules first, including full-body fallback and
    /// clipping. The same interval must drive delivery.
    fn select(&self, length: u64) -> Option<Range<u64>>;
}

/// A verified presentation. The ledger still decides whether it may be served.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct VerifiedRead {
    pub issuer: String,
    pub namespace: String,
    /// Stable across attenuation. This is the spending account.
    pub grant_id: String,
    /// Must match the ledger's record of the grant.
    pub parent_grant_id: Option<String>,
    /// Lowercase hex fingerprint, derived from the verified key.
    pub holder: String,
    pub session_id: [u8; 32],
    pub token_identity: [u8; 32],
    pub scope_digest: [u8; 32],
    pub method: Method,
    pub representation: Representation,
    pub root: [u8; 32],
    pub length: u64,
    pub interval: Range<u64>,
    /// Ceiling on cumulative spend, for `Ledger::reserve_attenuated`.
    pub budget: u64,
    pub epoch: u64,
    /// Unix seconds. Unusable at this instant.
    pub expires_at: u64,
}

impl fmt::Debug for VerifiedRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedRead").finish_non_exhaustive()
    }
}

pub(crate) struct Issuer {
    namespace: String,
    pub(crate) label: String,
    pub(crate) key: PublicKey,
}

/// A holder proved possession on this session, and a configured issuer signed
/// the token. Whether the token allows anything is still open.
pub(crate) struct Authenticated<'a> {
    pub nonce: [u8; 32],
    pub session_id: [u8; 32],
    pub key: ClassicalPublicKey,
    /// Lowercase hex fingerprint of `key`.
    pub holder: String,
    pub issuer: &'a Issuer,
    pub token: Biscuit,
}

pub struct Verifier {
    adoption: Adoption,
    pub(crate) service_id: String,
    issuers: Vec<Issuer>,
    challenges: Challenges,
}

impl Verifier {
    pub fn new(config: Config) -> Result<Self, ConfigError> {
        // An unadopted verifier always denies, so it needs no valid names.
        if config.adoption != Adoption::default() {
            name("service_id", &config.service_id)?;
        }
        let mut issuers: Vec<Issuer> = Vec::new();
        for issuer in config.issuers {
            name("namespace", &issuer.namespace)?;
            name("issuer label", &issuer.label)?;
            let key = PublicKey::from_bytes(&issuer.public_key, Algorithm::Ed25519)
                .map_err(|_| ConfigError::IssuerKey)?;
            if issuers.iter().any(|other| {
                other.namespace == issuer.namespace
                    && (other.label == issuer.label || other.key == key)
            }) {
                return Err(ConfigError::DuplicateIssuer);
            }
            issuers.push(Issuer {
                namespace: issuer.namespace,
                label: issuer.label,
                key,
            });
        }
        Ok(Self {
            adoption: config.adoption,
            challenges: Challenges::new(format!("{HOLDER_AUDIENCE}/{}", config.service_id)),
            service_id: config.service_id,
            issuers,
        })
    }

    /// Issue one challenge for an authenticated session. The host rate-limits.
    pub fn issue_challenge(
        &self,
        binding: &SessionBinding,
        now: u64,
    ) -> Result<IssuedChallenge, Denial> {
        self.adopted()?;
        self.challenges.issue(binding, now)
    }

    #[cfg(test)]
    pub(crate) fn issue_fixed(
        &self,
        binding: &SessionBinding,
        now: u64,
        nonce: [u8; 32],
        session_id: [u8; 32],
    ) -> Result<IssuedChallenge, Denial> {
        self.challenges.issue_with(binding, now, nonce, session_id)
    }

    fn adopted(&self) -> Result<(), Denial> {
        (self.adoption != Adoption::default())
            .then_some(())
            .ok_or(Denial::Unadopted)
    }

    /// Verify one read. The challenge is spent as soon as its response
    /// verifies, whatever happens afterwards.
    pub fn verify_read(
        &self,
        request: &ReadRequest<'_>,
        presentation: &Presentation,
        host: &dyn Host,
    ) -> Result<VerifiedRead, Denial> {
        // 1. Possession, once, and a configured issuer's signature.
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

        // 2. A grant for this realm, with only known terms.
        let Grant {
            authority,
            restrictions,
            ..
        } = self.grant(&token, request.namespace)?;

        // 3. Restrictions that need no lookup.
        let limits = Limits::new(&authority, &restrictions, &holder)?;
        if request.now >= limits.expires_at {
            return Err(Denial::Expired);
        }
        if host.live_epoch(&issuer.label, &authority.namespace) != Some(authority.epoch) {
            return Err(Denial::Epoch);
        }

        // 4. The effective scope, and the actual selection inside it.
        let scope = Scope {
            service_id: authority.service_id,
            namespace: authority.namespace,
            resource: effective_resource(authority.resource, &restrictions, |digest| {
                host.manifest(digest)
            })?,
            budget: limits.budget,
            epoch: authority.epoch,
            expires_at: limits.expires_at,
            may_delegate: limits.may_delegate,
        };
        let member = scope
            .resource
            .members()
            .iter()
            .find(|member| *member.root() == request.root)
            .ok_or(Denial::Scope)?;
        let interval = host.select(member.length()).ok_or(Denial::Scope)?;
        if !member.covers(&interval) || !provable(request.representation, member, &interval) {
            return Err(Denial::Scope);
        }

        // 5. The same key signed this exact token, request and scope.
        let proof = ReadProof {
            token_identity: token_identity(&presentation.token),
            nonce,
            service_id: &self.service_id,
            session_id,
            scope_digest: scope.digest(),
            method: request.method,
            representation: request.representation,
            root: request.root,
            length: member.length(),
            interval: interval.clone(),
            budget: scope.budget,
            expires_at: scope.expires_at,
            epoch: scope.epoch,
        };
        verify_profile_signature(&key, &proof.signing_bytes(), &presentation.signature)?;

        // 6. Only now does the verifier assert the holder and evaluate every
        //    block. Steps 2 to 5 already decided. Both must agree.
        evaluate(
            &token,
            &Question {
                operation: Operation::Read,
                scope: &scope,
                grant_id: &authority.grant_id,
                holder: &holder,
                root: &proof.root,
                interval: &proof.interval,
                now: request.now,
            },
        )?;

        Ok(VerifiedRead {
            issuer: issuer.label.clone(),
            grant_id: authority.grant_id,
            parent_grant_id: authority.parent,
            holder,
            session_id,
            token_identity: proof.token_identity,
            scope_digest: proof.scope_digest,
            method: request.method,
            representation: request.representation,
            root: request.root,
            length: proof.length,
            interval,
            budget: scope.budget,
            epoch: scope.epoch,
            expires_at: scope.expires_at,
            namespace: scope.namespace,
        })
    }

    /// Spends the challenge, then checks the issuer signature chain.
    pub(crate) fn authenticate(
        &self,
        presentation: &Presentation,
        namespace: &str,
        binding: &SessionBinding,
        now: u64,
    ) -> Result<Authenticated<'_>, Denial> {
        self.adopted()?;
        i64::try_from(now).map_err(|_| Denial::Clock)?;
        if presentation.response.public_key.alg != ClassicalAlg::Ed25519 {
            return Err(Denial::HolderKey);
        }
        let Consumed {
            nonce,
            session_id,
            verified,
        } = self
            .challenges
            .answer(&presentation.response, binding, now)?;
        let key = verified.public_key;
        let holder = hex::encode(holder_fingerprint(&key.bytes).map_err(|_| Denial::HolderKey)?);
        let (issuer, token) = self.issuer(namespace, &presentation.token)?;
        Ok(Authenticated {
            nonce,
            session_id,
            key,
            holder,
            issuer,
            token,
        })
    }

    /// Read the token as a grant for this service and `namespace`.
    pub(crate) fn grant(&self, token: &Biscuit, namespace: &str) -> Result<Grant, Denial> {
        let grant = grant::interpret(token)?;
        if grant.authority.service_id != self.service_id || grant.authority.namespace != namespace {
            return Err(Denial::Realm);
        }
        Ok(grant)
    }

    fn issuer(&self, namespace: &str, token: &[u8]) -> Result<(&Issuer, Biscuit), Denial> {
        self.issuers
            .iter()
            .filter(|issuer| issuer.namespace == namespace)
            .find_map(|issuer| Some((issuer, parse(token, issuer.key).ok()?)))
            .ok_or(Denial::Issuer)
    }
}

fn name(what: &'static str, value: &str) -> Result<(), ConfigError> {
    (grant::name_is_valid(value) && cbor::text_is_stable(value))
        .then_some(())
        .ok_or(ConfigError::Name(what))
}

/// Effective ceilings: the least of what every block allows.
pub(crate) struct Limits {
    pub budget: u64,
    pub expires_at: u64,
    pub may_delegate: bool,
}

impl Limits {
    pub(crate) fn new(
        authority: &Authority,
        restrictions: &[Restriction],
        holder: &str,
    ) -> Result<Self, Denial> {
        if authority.holder != holder {
            return Err(Denial::Holder);
        }
        let mut limits = Self {
            budget: authority.budget,
            expires_at: authority.expires_at,
            may_delegate: authority.may_delegate,
        };
        for restriction in restrictions {
            match restriction {
                Restriction::Holder(other) if other != holder => return Err(Denial::Holder),
                // It cannot read. It cannot regrant either, because the child
                // could then read what this token cannot.
                Restriction::Regrant => return Err(Denial::Operation),
                // A read-only presentation can no longer ask for a regrant.
                Restriction::Read => limits.may_delegate = false,
                Restriction::ExpiresAt(at) => limits.expires_at = limits.expires_at.min(*at),
                Restriction::Budget(bytes) => limits.budget = limits.budget.min(*bytes),
                Restriction::Holder(_) | Restriction::Targets(_) | Restriction::Interval(_) => {}
            }
        }
        Ok(limits)
    }
}

pub(crate) fn effective_resource(
    signed: SignedResource,
    restrictions: &[Restriction],
    manifest: impl FnOnce(&[u8; 32]) -> Option<Vec<u8>>,
) -> Result<Resource, Denial> {
    let resource = match signed {
        SignedResource::Object(member) => Resource::Object(member),
        SignedResource::Manifest(digest) => manifest(&digest)
            .filter(|bytes| blake3::hash(bytes) == blake3::Hash::from_bytes(digest))
            .and_then(|bytes| Manifest::from_bytes(&bytes))
            .map(Resource::Manifest)
            .ok_or(Denial::Manifest)?,
    };
    resource
        .narrow(|member| {
            restrictions
                .iter()
                .try_fold(member.clone(), |member, limit| match limit {
                    Restriction::Targets(roots) => roots.contains(member.root()).then_some(member),
                    Restriction::Interval(limit) => member.intersect(limit),
                    _ => Some(member),
                })
        })
        .ok_or(Denial::Scope)
}

/// A proof discloses whole groups, so the request must already be aligned.
fn provable(representation: Representation, member: &Member, interval: &Range<u64>) -> bool {
    representation == Representation::Raw
        || (interval.start.is_multiple_of(GROUP)
            && (interval.end.is_multiple_of(GROUP) || interval.end == member.length())
            && interval.end - interval.start <= MAX_PROOF_INTERVAL)
}

pub(crate) fn verify_profile_signature(
    key: &ClassicalPublicKey,
    message: &[u8],
    signature: &[u8; 64],
) -> Result<(), Denial> {
    let signature = ClassicalSignature {
        alg: ClassicalAlg::Ed25519,
        bytes: signature.to_vec(),
    };
    verify_classical(key, message, &signature).map_err(|_| Denial::Signature)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Read,
    #[cfg(any(test, feature = "qualification"))]
    Regrant,
}

/// Verified facts that the token's checks run against.
pub(crate) struct Question<'a> {
    pub operation: Operation,
    pub scope: &'a Scope,
    pub grant_id: &'a str,
    pub holder: &'a str,
    pub root: &'a [u8; 32],
    pub interval: &'a Range<u64>,
    pub now: u64,
}

pub(crate) fn evaluate(token: &Biscuit, question: &Question<'_>) -> Result<(), Denial> {
    let scope = question.scope;
    let operation = match question.operation {
        Operation::Read => "read",
        #[cfg(any(test, feature = "qualification"))]
        Operation::Regrant => "regrant",
    };
    let int = |value: u64| i64::try_from(value).map_err(|_| Denial::Policy);
    let policy: AuthorizerBuilder = authorizer!(
        r#"
        holder({holder});
        request_op({operation});
        request_target({target});
        request_interval({start}, {end});
        request_time({now});
        request_epoch({epoch});
        request_budget({budget});
        allow if
            blob_profile({profile}),
            blob_aud({audience}),
            blob_service({service}),
            blob_ns({namespace}),
            blob_grant({grant}),
            blob_op("read"),
            request_op({operation}),
            blob_epoch($epoch),
            request_epoch($epoch),
            blob_exp($exp),
            request_time($now),
            $now < $exp;
        "#,
        operation = operation,
        holder = question.holder,
        target = bs58::encode(question.root).into_string(),
        start = int(question.interval.start)?,
        end = int(question.interval.end)?,
        now = int(question.now)?,
        epoch = int(scope.epoch)?,
        budget = int(scope.budget)?,
        profile = PROFILE,
        audience = HOLDER_AUDIENCE,
        service = scope.service_id.as_str(),
        namespace = scope.namespace.as_str(),
        grant = question.grant_id,
    );
    #[cfg(any(test, feature = "qualification"))]
    let policy = if question.operation == Operation::Regrant {
        policy
            .check(biscuit_auth::macros::check!(
                r#"check if blob_delegate("1")"#
            ))
            .map_err(|_| Denial::Policy)?
    } else {
        policy
    };
    policy
        .set_limits(AuthorizerLimits {
            max_facts: 256,
            max_iterations: 4,
            max_time: Duration::from_millis(100),
        })
        .build(token)
        .and_then(|mut authorizer| authorizer.authorize())
        .map(|_| ())
        .map_err(|_| Denial::Policy)
}
