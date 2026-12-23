// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Decide one read. Runs on a blocking thread and never touches storage.

use std::ops::Range;

use axum::http::HeaderMap;
use mjolnir_blob_auth::{
    Host, Method, Presentation, ReadRequest, Representation, SessionBinding, HOLDER_AUDIENCE,
};
use mjolnir_blob_door::{
    hash_to_base58,
    proof_stream::encoded_length,
    selection::{select, Selection},
};
use mjolnir_blob_ledger::{
    Error, GrantId, GrantKey, IssuerId, Label, LeaseId, LeaseRequest, Namespace, ReservationId,
    ScopeDigest,
};
use tokio::time::Instant;

use crate::{
    books::Refusal,
    session::{check_grant, lease_ttl, unix, Admitted, Granted},
    App,
};

/// One parsed request. The credential in it is still unverified.
pub(crate) struct Ask {
    pub presentation: Presentation,
    pub binding: SessionBinding,
    pub method: Method,
    pub representation: Representation,
    pub root: [u8; 32],
    pub headers: HeaderMap,
    /// The interval in a proof request's query.
    pub proof: Option<Range<u64>>,
}

struct Facts<'a> {
    app: &'a App,
    ask: &'a Ask,
}

impl Host for Facts<'_> {
    fn live_epoch(&self, issuer: &str, namespace: &str) -> Option<u64> {
        let issuer = IssuerId::parse(issuer).ok()?;
        let namespace = Namespace::parse(namespace).ok()?;
        let epoch = self
            .app
            .books
            .with(|ledger| ledger.epoch(&issuer, &namespace));
        u64::try_from(epoch.ok()?).ok()
    }

    fn manifest(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        self.app.manifests.manifest(digest)
    }

    /// The door makes this same selection again from the same headers and
    /// length, and its grant covers only this interval.
    fn select(&self, length: u64) -> Option<Range<u64>> {
        if let Some(wanted) = &self.ask.proof {
            let clipped = wanted.start..wanted.end.min(length);
            return (clipped.start < clipped.end || (length == 0 && *wanted == (0..0)))
                .then_some(clipped);
        }
        let etag = format!("\"b3-{}\"", hash_to_base58(&self.ask.root));
        let head = self.ask.method == Method::Head;
        Some(match select(&self.ask.headers, length, &etag, head) {
            Selection::Partial(range) => range,
            // A 416 discloses the length, so it needs the whole object.
            Selection::Full | Selection::Unsatisfiable => 0..length,
        })
    }
}

pub(crate) fn admit(app: &App, ask: &Ask) -> Result<Admitted, Refusal> {
    let read = app.verifier.verify_read(
        &ReadRequest {
            namespace: &app.namespace,
            method: ask.method,
            representation: ask.representation,
            root: ask.root,
            binding: &ask.binding,
            now: app.clock.unix(),
        },
        &ask.presentation,
        &Facts { app, ask },
    )?;
    let key = GrantKey {
        issuer: IssuerId::parse(&read.issuer)?,
        namespace: Namespace::parse(&read.namespace)?,
        grant_id: GrantId::parse(&read.grant_id)?,
    };

    // Exact, and known before any index read.
    let cost = match (read.method, read.representation) {
        (Method::Head, _) => 0,
        (Method::Get, Representation::Raw) => read.interval.end - read.interval.start,
        (Method::Get, Representation::Proof) => {
            encoded_length(read.length, read.interval.clone()).map_err(|_| Refusal::Internal)?
        }
    };
    let holder = format!("{}/{}/{}", read.issuer, read.namespace, read.holder);
    let slot = app.slots.acquire(holder).ok_or(Refusal::Busy)?;

    // The verifier's random session id is spent by this one presentation, so
    // it names exactly one lease and one reservation.
    let id = hex::encode(read.session_id);
    let mut lease = LeaseRequest {
        lease_id: LeaseId::parse(&id)?,
        key: key.clone(),
        scope: ScopeDigest::parse(&hex::encode(read.scope_digest))?,
        holder: Label::parse(&read.holder)?,
        session: Label::parse(&id)?,
        audience: Label::parse(HOLDER_AUDIENCE)?,
        now: 0,
        ttl_secs: 0,
    };
    // The signed parent and epoch must match the register, and every ancestor
    // must be live.
    let granted = app.books.with(|ledger| {
        let now = app.clock.unix();
        let ttl = lease_ttl(now, read.expires_at);
        if ttl == 0 {
            return Err(Error::LeaseExpired);
        }
        lease.now = unix(now)?;
        lease.ttl_secs = unix(ttl)?;
        check_grant(ledger, &key, &read, now)?;
        let asked = Instant::now();
        let lease = ledger.issue_lease(&lease)?;
        Ok(Granted { lease, asked, ttl })
    })?;

    Ok(Admitted {
        cost,
        reservation: ReservationId::parse(&id)?,
        read,
        key,
        lease,
        granted,
        slot,
    })
}
