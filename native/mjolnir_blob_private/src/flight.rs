// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! One request through Blob Door, which sees only what admission allows.

use std::{
    ops::Range,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    extract::Request,
    http::{header, StatusCode},
    response::Response,
};
use mjolnir_blob_auth::{Method, Presentation, Representation, SessionBinding};
use mjolnir_blob_door::{
    gateway::{self, Grant, Operation, Policy, PolicyError, PolicyRequest, ProofProvider},
    proof_stream::{self, ProofError},
    store::RangeSource,
    BlobStream, StoreError,
};
use mjolnir_blob_ledger::Completion;
use tokio::{task::spawn_blocking, time::Instant};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::{
    admit::{admit, Ask},
    books::Refusal,
    forward, missing, refusal,
    session::Session,
    App,
};

const PROOF_FIELD: &str = "mjolnir-blob-proof";
/// Longest single response. The lease and the grant usually end it sooner.
const RESPONSE_LIMIT: u64 = 86_400;

/// Policy, proof provider and storage for a single request. Storage opens only
/// after admission, and object bytes only after the reservation.
struct Flight {
    app: Arc<App>,
    binding: SessionBinding,
    session: OnceLock<Arc<Session>>,
    stopped: CancellationToken,
    busy: AtomicBool,
}

pub(crate) async fn run(app: Arc<App>, binding: SessionBinding, request: Request) -> Response {
    let flight = Arc::new(Flight {
        app,
        binding,
        session: OnceLock::new(),
        stopped: CancellationToken::new(),
        busy: AtomicBool::new(false),
    });
    let door = gateway::router(flight.clone(), flight.clone(), Some(flight.clone()));
    let response = tokio::select! {
        biased;
        () = flight.stopped.cancelled() => missing(),
        response = door.oneshot(forward(request)) => response.unwrap_or_else(|never| match never {}),
    };
    if flight.busy.load(Ordering::Relaxed) {
        return refusal(StatusCode::SERVICE_UNAVAILABLE, "busy");
    }
    let Some(session) = flight.session.get().cloned() else {
        return response;
    };
    drop(flight);
    if !session.live() {
        session.conclude(Completion::Ambiguous);
        return missing();
    }
    if !session.reserved() {
        return response;
    }
    if !response.status().is_success() {
        session.conclude(Completion::Ambiguous);
        return response;
    }
    response.map(|body| session.deliver(body))
}

impl Flight {
    fn ask(&self, request: &PolicyRequest<'_>) -> Result<Ask, Refusal> {
        let field = |name: &str| -> Vec<&[u8]> {
            let values = request.headers.get_all(name).iter();
            values.map(|value| value.as_bytes()).collect()
        };
        Ok(Ask {
            presentation: Presentation::parse(
                &field(header::AUTHORIZATION.as_str()),
                &field(PROOF_FIELD),
            )?,
            binding: self.binding.clone(),
            method: match request.operation {
                Operation::Get => Method::Get,
                Operation::Head => Method::Head,
            },
            representation: match request.representation {
                gateway::Representation::Raw => Representation::Raw,
                gateway::Representation::Proof => Representation::Proof,
            },
            root: request.root,
            headers: request.headers.clone(),
            proof: request.proof.map(|query| query.interval.clone()),
        })
    }

    async fn open(&self, request: &PolicyRequest<'_>) -> Result<Arc<Session>, Refusal> {
        let ask = self.ask(request)?;
        let app = self.app.clone();
        let admitted = spawn_blocking(move || admit(&app, &ask))
            .await
            .map_err(|_| Refusal::Internal)??;
        let session = Session::start(
            self.app.books.clone(),
            self.app.clock.clone(),
            admitted,
            self.stopped.clone(),
        )?;
        self.session
            .set(session.clone())
            .map_err(|_| Refusal::Internal)?;
        Ok(session)
    }

    /// The session, if this exact storage read belongs to it.
    fn permitted(
        &self,
        root: &[u8; 32],
        length: u64,
        range: Option<&Range<u64>>,
    ) -> Result<&Arc<Session>, StoreError> {
        let session = self.session.get().ok_or(StoreError::NotFound)?;
        let read = session.read();
        let inside = match range {
            Some(range) => {
                read.method == Method::Get
                    && session.reserved()
                    && read.interval.start <= range.start
                    && range.end <= read.interval.end
            }
            // Index pairs. HEAD proves the path without sending a body.
            None => {
                read.representation == Representation::Proof
                    && (read.method == Method::Head || session.reserved())
            }
        };
        (inside && *root == read.root && length == read.length && session.live())
            .then_some(session)
            .ok_or(StoreError::NotFound)
    }

    async fn storage(
        &self,
        session: &Arc<Session>,
        read: impl std::future::Future<Output = Result<BlobStream, StoreError>>,
    ) -> Result<BlobStream, StoreError> {
        tokio::select! {
            biased;
            () = self.stopped.cancelled() => Err(StoreError::NotFound),
            stream = read => Ok(session.guard(stream?)),
        }
    }
}

#[async_trait]
impl Policy for Flight {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        let session = match self.open(&request).await {
            Ok(session) => session,
            Err(refusal) => {
                self.busy
                    .store(matches!(refusal, Refusal::Busy), Ordering::Relaxed);
                tracing::info!(decision = %refusal, "private read refused");
                return Ok(None);
            }
        };
        let read = session.read();
        let left = read.expires_at.saturating_sub(self.app.clock.unix());
        Ok(Some(Grant {
            length: read.length,
            intervals: vec![read.interval.clone()],
            // This router serves one request. `slots` does the real counting.
            principal: read.holder.clone(),
            expires_at: Instant::now() + Duration::from_secs(left.min(RESPONSE_LIMIT)),
        }))
    }
}

#[async_trait]
impl ProofProvider for Flight {
    /// Reserve before the index read. Lost authority is a missing object, not
    /// a proof failure.
    async fn prepare(
        &self,
        source: Arc<dyn RangeSource>,
        root: [u8; 32],
        length: u64,
        interval: Range<u64>,
        head: bool,
    ) -> Result<(u64, BlobStream), ProofError> {
        let session = self.session.get().ok_or(ProofError::NotFound)?;
        if interval != session.read().interval || !session.reserve().await {
            return Err(ProofError::NotFound);
        }
        let (size, body) = proof_stream::prepare(source, root, length, interval, head).await?;
        // The plan priced the body before the tree was read. They must agree.
        if !head && size != session.cost() {
            return Err(ProofError::Unavailable);
        }
        Ok((size, body))
    }
}

#[async_trait]
impl RangeSource for Flight {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        length: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        let session = self.permitted(root, length, Some(&range))?;
        self.storage(session, self.app.source.read_blob(root, length, range))
            .await
    }

    /// The door reaches this only for a response that has a raw body, after
    /// its conditional headers. That is where the reservation belongs.
    async fn read_raw(
        &self,
        root: &[u8; 32],
        length: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        let session = self.session.get().ok_or(StoreError::NotFound)?;
        if range != session.read().interval || !session.reserve().await {
            return Err(StoreError::NotFound);
        }
        let session = self.permitted(root, length, Some(&range))?;
        self.storage(session, self.app.source.read_raw(root, length, range))
            .await
    }

    async fn read_index(
        &self,
        root: &[u8; 32],
        length: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        let session = self.permitted(root, length, None)?;
        self.storage(session, self.app.source.read_index(root, length, range))
            .await
    }
}
