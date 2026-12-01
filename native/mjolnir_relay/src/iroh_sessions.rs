// Adapted from iroh-live-relay/src/iroh_sessions.rs at revision 747b1bd.
// Copyright the iroh-live authors. SPDX-License-Identifier: MIT OR Apache-2.0.
//
// Pull paths are omitted. Mjolnir does not pull broadcasts (design D7).
// This handler accepts an Iroh session, admits it through the relay policy,
// and serves the cluster.

use std::{sync::Arc, time::Duration};

use crate::admission::{AdmitError, Admission, Guard, Limits};
use crate::enforce::Enforcer;

use iroh::{
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler, RouterBuilder},
};
use moq_ext_access::policy::{Authorization, DynPolicy, Event, PeerRequest, Policy};
use moq_ext_access::SessionRequest;
use moq_relay::cluster::Cluster;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, debug, info, info_span, warn};

/// How long a policy may take to admit one session.
const DECIDE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a closing session gets to tell its peer when the relay shuts down.
const CLOSE_GRACE: Duration = Duration::from_secs(1);

/// The one profile phase `owner_book` meters.
const LITE06: &str = "moq-lite-06";

/// Accepts Iroh clients' MoQ sessions into the cluster.
pub struct IrohSessions {
    cluster: Cluster,
    policy: Arc<dyn DynPolicy<iroh::EndpointId>>,
    admission: Arc<Admission>,
    enforcer: Option<Arc<Enforcer>>,
    shutdown: CancellationToken,
}

impl Clone for IrohSessions {
    fn clone(&self) -> Self {
        Self {
            cluster: self.cluster.clone(),
            policy: Arc::clone(&self.policy),
            admission: Arc::clone(&self.admission),
            enforcer: self.enforcer.clone(),
            shutdown: self.shutdown.clone(),
        }
    }
}

impl std::fmt::Debug for IrohSessions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IrohSessions").finish_non_exhaustive()
    }
}

impl IrohSessions {
    /// Creates the handler. The caller sets the policy with [`with_policy`](Self::with_policy).
    #[must_use]
    pub fn new(cluster: Cluster) -> Self {
        Self {
            cluster,
            // Replaced before mount. A session that arrives first is refused.
            policy: Arc::new(Closed),
            // Off until the process reads relay.env. Tests pass an explicit limit.
            admission: Admission::new(Limits::off()),
            enforcer: None,
            shutdown: CancellationToken::new(),
        }
    }

    /// Installs the process session limit. Default is off.
    ///
    /// Builds a new map. A caller that already holds the map uses
    /// [`with_admission`](Self::with_admission) so another transport can
    /// reserve on the same rows.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.admission = Admission::new(limits);
        self
    }

    /// Use `admission` instead of a fresh map from [`with_limits`](Self::with_limits).
    #[must_use]
    pub fn with_admission(mut self, admission: Arc<Admission>) -> Self {
        self.admission = admission;
        self
    }

    /// Phase `owner_book`: the same book the WebTransport setup hold uses.
    ///
    /// Only moq-lite-06 is accepted; another ALPN or version closes before
    /// SETUP. Each admitted session holds one owner session slot and one root
    /// lease until `run` returns, and reserves its payload and pulls through
    /// the book. The `mint_iroh` map is switched off: the book is the cap.
    #[must_use]
    pub fn with_enforcer(mut self, enforcer: Arc<Enforcer>) -> Self {
        self.enforcer = Some(enforcer);
        self.admission = Admission::new(Limits::off());
        self
    }

    /// Returns this handler with `policy` deciding sessions.
    ///
    /// A rejection closes the session. An authorization's grant bounds what
    /// the client publishes into the cluster and what it reads from it, and
    /// the session closes when the authorization expires.
    #[must_use]
    pub fn with_policy(mut self, policy: impl Policy<iroh::EndpointId>) -> Self {
        self.policy = Arc::new(policy);
        self
    }

    /// Mounts this handler on `router` under every MoQ ALPN.
    #[must_use]
    pub fn mount(self, mut router: RouterBuilder) -> RouterBuilder {
        for alpn in moq_transport_iroh::alpns() {
            router = router.accept(alpn, self.clone());
        }
        router
    }

    async fn serve(&self, connection: Connection) -> Result<(), AcceptError> {
        let Admitted {
            session,
            driver,
            authorization,
            mut guard,
            hold,
            stats,
        } = self.admit(connection).await?;
        // Strong for this run. A refused reserve fires it and closes only this session.
        let gate = stats.as_ref().map(|stats| moq_net::stats::SessionGate::hold(stats, &session));
        self.run(session, driver, &authorization, &mut guard).await;
        drop(gate);
        // The session has ended or was aborted. The slot and the lease close once here.
        drop(hold);
        Ok(())
    }

    async fn admit(&self, connection: Connection) -> Result<Admitted, AcceptError> {
        let peer = connection.remote_id();
        // Metered profile: moq-lite-06 only, refused before SETUP and payload.
        if self.enforcer.is_some() && connection.alpn() != LITE06.as_bytes() {
            return Err(AcceptError::from_err(moq_net::Error::Version));
        }
        let transport =
            moq_transport_iroh::Transport::new(connection).map_err(AcceptError::from_err)?;
        let mut server = moq_net::Server::new();
        if self.enforcer.is_some() {
            let version: moq_net::Version = LITE06.parse().expect("moq-lite-06 is a known version");
            server = server.with_versions(moq_net::Versions::from(version));
        }
        let handshake = tokio::time::timeout(
            moq_transport_iroh::HANDSHAKE_TIMEOUT,
            server.handshake(moq_net::time::Instant::now(), transport),
        )
        .await
        .map_err(|_| AcceptError::from_err(moq_net::Error::Timeout))?
        .map_err(AcceptError::from_err)?;
        let session = SessionRequest::from_handshake(&handshake);
        let path = session.path().to_owned();
        let request = PeerRequest::new(peer, session, Event::Connect);
        let authorization =
            match moq_ext_access::policy::decide_within(&*self.policy, &request, DECIDE_TIMEOUT)
                .await
            {
                Ok(authorization) => authorization,
                Err(rejection) => {
                    info!(
                        reason = rejection.reason(),
                        code = %rejection.code(),
                        "the policy rejected the iroh client",
                    );
                    handshake.close(rejection.code().clone());
                    return Err(AcceptError::from_err(rejection));
                }
            };
        let billed = billable_root(&authorization.grant);
        // As on WebTransport: the setup hold first, then the session's stats from
        // the hold's own account. Every return below drops the hold, and with it
        // that account's context.
        let (stats, hold) = match &self.enforcer {
            Some(enforcer) => {
                let hold = match enforcer.open(&billed) {
                    Ok(hold) => hold,
                    Err(moq_relay::AdmitFail::SessionsFull) => {
                        return refuse(handshake, &AdmitError::SessionsFull);
                    }
                    Err(moq_relay::AdmitFail::Other) => return refuse(handshake, &AdmitError::Closed),
                };
                let Some(stats) = enforcer.stats_session(&*hold) else {
                    return refuse(handshake, &AdmitError::BadRoot);
                };
                (Some(stats), Some(hold))
            }
            None => (None, None),
        };
        let mut guard = match self.admission.decide(&billed) {
            Ok(guard) => guard,
            Err(error) => return refuse(handshake, &error),
        };
        if let Err(error) = guard.setup() {
            return refuse(handshake, &error);
        }
        let grant = &authorization.grant;
        let publish = match self
            .cluster
            .origin
            .scope("", &grant.publish)
        {
            Ok(scope) => scope,
            Err(error) => {
                guard.cancel();
                return Err(AcceptError::from_err(error));
            }
        };
        let serving = match self.cluster.origin.consume().scope("", &grant.subscribe) {
            Ok(scope) => scope,
            Err(error) => {
                guard.cancel();
                return Err(AcceptError::from_err(error));
            }
        };
        let (handshake, publish, serving) = match &stats {
            Some(stats) => (
                handshake.with_stats(stats.clone()),
                publish.with_stats(stats.clone()),
                serving.with_stats(stats.clone()),
            ),
            None => (handshake, publish, serving),
        };
        let (session, driver) = match tokio::time::timeout(
            moq_transport_iroh::HANDSHAKE_TIMEOUT,
            handshake.with_publisher(serving).with_subscriber(publish).ok(),
        )
        .await
        {
            Ok(Ok(pair)) => pair,
            Ok(Err(error)) => {
                guard.cancel();
                return Err(AcceptError::from_err(error));
            }
            Err(_) => {
                guard.cancel();
                return Err(AcceptError::from_err(moq_net::Error::Timeout));
            }
        };
        if let Err(error) = guard.ok() {
            session.abort(moq_net::Error::Cancel);
            guard.cancel();
            return refuse_after(error);
        }
        if let Err(error) = guard.run() {
            session.abort(moq_net::Error::Cancel);
            guard.cancel();
            return refuse_after(error);
        }
        info!(%path, grant = ?authorization.grant, expires = ?authorization.expires, "iroh client admitted");
        Ok(Admitted {
            session,
            driver,
            authorization,
            guard,
            hold,
            stats,
        })
    }

    async fn run(
        &self,
        session: moq_net::Session,
        driver: moq_net::Driver,
        authorization: &Authorization,
        guard: &mut Guard,
    ) {
        let run = moq_net::time::run(driver);
        tokio::pin!(run);
        let expiry = expiry(authorization);
        tokio::pin!(expiry);
        let close = tokio::select! {
            err = &mut run => {
                debug!(error = %err, "iroh session ended");
                guard.drain();
                return;
            }
            () = self.shutdown.cancelled() => {
                guard.cancel();
                moq_net::Error::Cancel
            }
            () = &mut expiry => {
                info!("the iroh client's authorization expired, closing its session");
                guard.expire();
                moq_net::Error::Expired
            }
        };
        session.abort(close);
        if tokio::time::timeout(CLOSE_GRACE, run).await.is_err() {
            warn!(grace = ?CLOSE_GRACE, "iroh session did not close in time");
        }
    }
}

fn refuse(
    handshake: moq_net::server::Handshake,
    error: &AdmitError,
) -> Result<Admitted, AcceptError> {
    let rejection = moq_ext_access::policy::Rejection::new(admit_reason(error));
    handshake.close(rejection.code().clone());
    Err(AcceptError::from_err(rejection))
}

fn refuse_after(error: AdmitError) -> Result<Admitted, AcceptError> {
    Err(AcceptError::from_err(moq_ext_access::policy::Rejection::new(admit_reason(&error))))
}

fn billable_root(grant: &moq_ext_access::Grant) -> String {
    let mut found = String::new();
    for pattern in grant.subscribe.iter().chain(grant.publish.iter()) {
        let text = pattern.to_string();
        let trimmed = text.trim_end_matches("/**").trim_end_matches('*');
        if crate::admission::owner_of_root(trimmed).is_ok() {
            return trimmed.to_string();
        }
        if found.is_empty() && trimmed.starts_with("t/") {
            found = trimmed.to_string();
        }
    }
    found
}

fn admit_reason(error: &AdmitError) -> &'static str {
    match error {
        AdmitError::Closed => "relay_unavailable",
        AdmitError::SessionsFull => "tenant_limited",
        AdmitError::OwnersFull => "relay_unavailable",
        AdmitError::BadRoot => "root is not t/<owner id>",
        AdmitError::Phase => "relay_unavailable",
    }
}

struct Admitted {
    session: moq_net::Session,
    driver: moq_net::Driver,
    authorization: Authorization,
    guard: Guard,
    /// Phase `owner_book` only: the owner session slot and root lease.
    hold: Option<Box<dyn moq_relay::SetupHold>>,
    /// Phase `owner_book` only: the book's stats session for this owner and root.
    stats: Option<moq_net::stats::Session>,
}

async fn expiry(authorization: &Authorization) {
    match authorization.expires {
        Some(expires) => {
            let left = expires
                .duration_since(std::time::SystemTime::now())
                .unwrap_or_default();
            tokio::time::sleep(left).await;
        }
        None => std::future::pending().await,
    }
}

/// Refuses every session. Replaced by [`IrohSessions::with_policy`].
#[derive(Debug)]
struct Closed;

impl Policy<iroh::EndpointId> for Closed {
    fn decide(
        &self,
        _request: &PeerRequest<iroh::EndpointId>,
    ) -> impl std::future::Future<Output = moq_ext_access::policy::Decision> + Send {
        async { Err(moq_ext_access::policy::Rejection::new("no policy")) }
    }
}

impl ProtocolHandler for IrohSessions {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let span = info_span!("iroh_client", peer = %connection.remote_id().fmt_short());
        self.serve(connection).instrument(span).await
    }

    async fn shutdown(&self) {
        self.shutdown.cancel();
    }
}
