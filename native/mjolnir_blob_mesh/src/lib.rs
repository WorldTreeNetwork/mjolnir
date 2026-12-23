//! Client-only verified downloads from a configured public provider directory.
//! SPDX-License-Identifier: MIT OR Apache-2.0

mod direct;
mod iroh_source;
mod relay;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use mjolnir_blob_http::{FetchError, HttpSource};
use mjolnir_blob_sink::{SinkError, SparseSink, Window};
use mjolnir_blob_transfer::{
    empty_root, wire_upper_bound, BudgetError, DecodeError, GroupSink, Poll, Provider, Scheduler,
    SinkReject, WireBudget, GROUP, MAX_INTERVAL,
};

use iroh_source::Route;
use relay::Relay;

pub use iroh::EndpointId;
pub use mjolnir_blob_transfer::{Interval, Pin};
pub use tokio_util::sync::CancellationToken;

/// A public request is the only request this adapter can execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Public,
    HolderBound,
}

/// Client bind policy. Providers' advertised sockets are independently configured
/// in the directory. The client publishes no service address.
#[derive(Debug, Clone, Copy, Default)]
pub enum Network {
    #[default]
    Loopback,
    Direct {
        bind: SocketAddr,
    },
}

/// A relay the operator permits, approved separately from the provider directory.
pub struct ApprovedRelay {
    /// Origin only, such as `https://relay.example`. Plain HTTP is accepted for
    /// a literal loopback address.
    pub url: String,
    /// The only address this client dials for the relay. DNS is not consulted.
    pub ip: IpAddr,
}

/// Trusted configuration. Neither tickets nor response hints are accepted here.
pub struct ProviderConfig {
    pub id: u64,
    pub domain: String,
    pub location: Location,
}

pub enum Location {
    Iroh {
        peer: EndpointId,
        advertised: SocketAddr,
    },
    /// Reach the peer only through this relay, which must match an
    /// [`ApprovedRelay`] passed to [`Session::with_relays`].
    IrohRelay { peer: EndpointId, relay: String },
    LoopbackHttp {
        origin: String,
        release: Option<[u8; 32]>,
    },
    Https {
        origin: String,
        release: Option<[u8; 32]>,
    },
}

pub struct Limits {
    pub object_bytes: u64,
    pub wire_bytes: u64,
    pub window_bytes: u64,
    pub attempts_per_window: u32,
    pub attempt_timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            object_bytes: 1 << 30,
            wire_bytes: 2 << 30,
            window_bytes: GROUP,
            attempts_per_window: 3,
            attempt_timeout: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("holder-bound access requires a separate authorized adapter")]
    HolderBound,
    #[error("invalid provider directory or network configuration")]
    Directory,
    #[error("invalid transfer limits or object too large")]
    Limits,
    #[error("invalid interval or sink pin mismatch")]
    Scope,
    #[error("transfer cancelled")]
    Cancelled,
    #[error("Iroh transport failed")]
    Iroh,
    #[error("Iroh attempt timed out")]
    Timeout,
    #[error("Iroh response length prefix differs from the pinned length")]
    Prefix,
    #[error("wire budget reservation failed: {0:?}")]
    Budget(BudgetError),
    #[error("proof decode failed: {0:?}")]
    Decode(DecodeError),
    #[error("HTTP proof request failed: {0}")]
    Http(#[from] FetchError),
    #[error("sparse sink failed: {0}")]
    Sink(#[from] SinkError),
    #[error("blocking HTTP worker failed")]
    Worker,
    #[error("all attempts failed for {interval:?}: {last}")]
    Incomplete {
        interval: Interval,
        last: Box<Error>,
    },
}

enum Source {
    Iroh { peer: EndpointId, route: Route },
    Http(Arc<HttpSource>),
}

/// One pinned object and one cumulative budget across all windows, retries and
/// resumed calls. One window is in flight at a time.
pub struct Session {
    pin: Pin,
    limits: Limits,
    budget: Arc<WireBudget>,
    providers: Vec<Provider>,
    sources: Vec<Source>,
    window_slot: Arc<Semaphore>,
}

impl Session {
    /// A session with no approved relays. Any relay provider is rejected.
    pub fn new(
        access: Access,
        pin: Pin,
        network: Network,
        limits: Limits,
        directory: Vec<ProviderConfig>,
    ) -> Result<Self, Error> {
        Self::with_relays(access, pin, network, limits, Vec::new(), directory)
    }

    /// Permit relay-only providers through an explicit relay allowlist.
    /// [`Network::Loopback`] still limits relays to loopback addresses.
    pub fn with_relays(
        access: Access,
        pin: Pin,
        network: Network,
        limits: Limits,
        relays: Vec<ApprovedRelay>,
        directory: Vec<ProviderConfig>,
    ) -> Result<Self, Error> {
        if access != Access::Public {
            return Err(Error::HolderBound);
        }
        if pin.len > limits.object_bytes
            || limits.window_bytes < GROUP
            || limits.window_bytes > MAX_INTERVAL
            || !limits.window_bytes.is_multiple_of(GROUP)
            || limits.wire_bytes == 0
            || limits.attempts_per_window == 0
            || limits.attempt_timeout.is_zero()
            || Instant::now().checked_add(limits.attempt_timeout).is_none()
        {
            return Err(Error::Limits);
        }
        if directory.is_empty() || directory.len() > 32 || relays.len() > 32 {
            return Err(Error::Directory);
        }
        // A release is one policy across every retry. Raw Iroh Get has
        // no way to carry a release constraint, so it cannot be a fallback.
        let binding = |entry: &ProviderConfig| match &entry.location {
            Location::Iroh { .. } | Location::IrohRelay { .. } => None,
            Location::LoopbackHttp { release, .. } | Location::Https { release, .. } => *release,
        };
        let release = binding(&directory[0]);
        if directory.iter().any(|entry| binding(entry) != release) {
            return Err(Error::Directory);
        }
        let loopback = matches!(network, Network::Loopback);
        let bind = match network {
            Network::Loopback => SocketAddr::from(([127, 0, 0, 1], 0)),
            Network::Direct { bind } if valid_ip(bind.ip()) => bind,
            Network::Direct { .. } => return Err(Error::Directory),
        };
        let mut approved: Vec<Relay> = Vec::with_capacity(relays.len());
        for relay in relays {
            let relay = Relay::approve(relay, loopback)?;
            if approved.iter().any(|existing| existing.url == relay.url) {
                return Err(Error::Directory);
            }
            approved.push(relay);
        }
        // One route per peer, so a relay entry never gains a direct fallback.
        let known = |sources: &[Source], peer: EndpointId| {
            sources
                .iter()
                .any(|source| matches!(source, Source::Iroh { peer: p, .. } if *p == peer))
        };
        let mut providers: Vec<Provider> = Vec::with_capacity(directory.len());
        let mut sources = Vec::with_capacity(directory.len());
        for config in directory {
            if config.domain.is_empty() || providers.iter().any(|p| p.id == config.id) {
                return Err(Error::Directory);
            }
            let source = match config.location {
                Location::Iroh { peer, advertised }
                    if advertised.port() != 0
                        && advertised.is_ipv4() == bind.is_ipv4()
                        && valid_ip(advertised.ip())
                        && (!loopback || advertised.ip().is_loopback())
                        && !known(&sources, peer) =>
                {
                    Source::Iroh {
                        peer,
                        route: Route::Direct {
                            bind,
                            remote: advertised,
                        },
                    }
                }
                Location::IrohRelay { peer, relay } if !known(&sources, peer) => {
                    let relay = approved
                        .iter()
                        .find(|approved| relay.parse().is_ok_and(|url| approved.url == url))
                        .ok_or(Error::Directory)?;
                    Source::Iroh {
                        peer,
                        route: Route::Relay(relay.clone()),
                    }
                }
                Location::LoopbackHttp { origin, release } => Source::Http(http(
                    HttpSource::loopback_fixture(&origin, limits.attempt_timeout)?,
                    release,
                )),
                Location::Https { origin, release } if !loopback => Source::Http(http(
                    HttpSource::new(&origin, limits.attempt_timeout)?,
                    release,
                )),
                _ => return Err(Error::Directory),
            };
            providers.push(Provider {
                id: config.id,
                domain: config.domain,
            });
            sources.push(source);
        }
        Ok(Self {
            pin,
            providers,
            sources,
            budget: Arc::new(WireBudget::new(limits.wire_bytes)),
            limits,
            window_slot: Arc::new(Semaphore::new(1)),
        })
    }

    pub fn charged(&self) -> u64 {
        self.budget.charged()
    }

    pub fn reserved(&self) -> u64 {
        self.budget.reserved()
    }

    /// Complete the requested range by committing only verified missing windows.
    /// The caller can publish the sink once the whole object is present.
    ///
    /// Call with a cancellation token and await the result to settle accounting.
    /// Journal scans and durable commits perform synchronous filesystem work.
    pub async fn download(
        &mut self,
        sink: &SparseSink,
        interval: Interval,
        cancel: &CancellationToken,
    ) -> Result<(), Error> {
        if sink.pin() != self.pin || interval.end > self.pin.len {
            return Err(Error::Scope);
        }
        wire_upper_bound(self.pin.len, interval.start, interval.end).map_err(|_| Error::Scope)?;
        check_cancel(cancel)?;
        if self.pin.len == 0 {
            return (self.pin.root == empty_root())
                .then_some(())
                .ok_or(Error::Decode(DecodeError::EmptyRoot));
        }
        let mut active = None;
        let mut cursor = interval.start;
        while cursor < interval.end {
            check_cancel(cancel)?;
            let missing = sink.missing(cursor, interval.end, 1)?;
            let Some(gap) = missing.extents.first() else {
                break;
            };
            cursor = gap.start;
            while cursor < gap.end {
                let window = Interval {
                    start: cursor,
                    end: gap.end.min(cursor.saturating_add(self.limits.window_bytes)),
                };
                self.fill(sink, window, cancel, &mut active).await?;
                cursor = window.end;
            }
        }
        Ok(())
    }

    async fn fill(
        &mut self,
        sink: &SparseSink,
        interval: Interval,
        cancel: &CancellationToken,
        active: &mut Option<iroh_source::Active>,
    ) -> Result<(), Error> {
        let mut scheduler = Scheduler::new(vec![interval], self.limits.attempts_per_window);
        let mut last = Error::Directory;
        while let Poll::Assign(assignment) = scheduler.poll(&self.providers) {
            check_cancel(cancel)?;
            let index = self
                .providers
                .iter()
                .position(|p| p.id == assignment.provider)
                .expect("scheduler uses configured providers");
            let slot = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Error::Cancelled),
                permit = self.window_slot.clone().acquire_owned() => {
                    permit.expect("private semaphore is never closed")
                }
            };
            let mut window = sink.begin(interval.start, interval.end)?;
            let result = match &self.sources[index] {
                Source::Iroh { peer, route } => {
                    let request = iroh_source::Request {
                        peer: *peer,
                        route: route.clone(),
                        pin: self.pin,
                        interval,
                    };
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(Error::Cancelled),
                        result = tokio::time::timeout(
                            self.limits.attempt_timeout,
                            request.fetch(&self.budget, &mut window,active),
                        ) => result.unwrap_or(Err(Error::Timeout)),
                    }
                }
                Source::Http(source) => {
                    let (returned, result) = fetch_http(
                        source.clone(),
                        self.budget.clone(),
                        self.pin,
                        interval,
                        window,
                        cancel,
                        slot,
                    )
                    .await?;
                    window = returned;
                    result
                }
            };
            check_cancel(cancel)?;
            match result {
                Ok(()) => {
                    window.finish(Ok(()))?;
                    // Prefer the successful source for the next window.
                    self.providers.rotate_left(index);
                    self.sources.rotate_left(index);
                    scheduler.succeed(&assignment);
                    return Ok(());
                }
                Err(error @ Error::Http(FetchError::Status(410))) => return Err(error),
                Err(error) => {
                    active.take();
                    scheduler.corrupt(&assignment);
                    last = error;
                }
            }
        }
        Err(Error::Incomplete {
            interval,
            last: Box::new(last),
        })
    }
}

fn valid_ip(ip: IpAddr) -> bool {
    !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, std::net::IpAddr::V4(ip) if ip.is_broadcast())
        && !matches!(ip, std::net::IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some())
}

fn http(source: HttpSource, release: Option<[u8; 32]>) -> Arc<HttpSource> {
    Arc::new(match release {
        Some(id) => source.for_release(&id),
        None => source,
    })
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), Error> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

struct HttpWindow(Window, CancellationToken);

impl GroupSink for HttpWindow {
    fn write_group(&mut self, offset: u64, group: &[u8]) -> Result<(), SinkReject> {
        check_cancel(&self.1).map_err(|_| SinkReject)?;
        self.0.write_group(offset, group)
    }
}

async fn fetch_http(
    source: Arc<HttpSource>,
    budget: Arc<WireBudget>,
    pin: Pin,
    interval: Interval,
    window: Window,
    cancel: &CancellationToken,
    slot: OwnedSemaphorePermit,
) -> Result<(Window, Result<(), Error>), Error> {
    let mut sink = HttpWindow(window, cancel.child_token());
    // If the caller drops the future, stop the blocking worker at the next
    // verified group or its HTTP deadline. The worker cannot commit the window.
    let _stop_on_drop = sink.1.clone().drop_guard();
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let result = check_cancel(&sink.1).and_then(|()| {
            source
                .fetch(&pin, interval, &budget, &mut sink)
                .map_err(Error::from)
        });
        (sink.0, result)
    })
    .await
    .map_err(|_| Error::Worker)
}
