//! Blocking source for the Mjolnir gateway's bao-g16-v1 endpoint.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::io::{self, Read};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use mjolnir_blob_transfer::{
    decode_range, wire_upper_bound, BudgetError, DecodeError, GroupSink, Interval, Pin, PlanError,
    Reservation, WireBudget, MAX_INTERVAL,
};
use ureq::http::{HeaderMap, Uri};

const MEDIA_TYPE: &str = "application/vnd.mjolnir.bao-g16-v1";

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("invalid gateway origin")]
    Origin,
    #[error("timeout must be positive and representable")]
    InvalidTimeout,
    #[error("invalid proof interval: {0:?}")]
    Interval(PlanError),
    #[error("proof window exceeds the size limit")]
    WindowTooLarge,
    #[error("unexpected HTTP status {0}")]
    Status(u16),
    #[error("invalid proof response header: {0}")]
    Metadata(&'static str),
    #[error("HTTP transport failed")]
    Transport,
    #[error("HTTP proof request timed out")]
    Timeout,
    #[error("wire budget reservation failed: {0:?}")]
    Budget(BudgetError),
    #[error("proof decode failed: {0:?}")]
    Decode(DecodeError),
}

/// A fixed gateway origin that streams one proof window per fetch.
pub struct HttpSource {
    release_id: Option<String>,
    origin: String,
    agent: ureq::Agent,
    timeout: Duration,
}

impl HttpSource {
    /// Require HTTPS with certificate and hostname verification.
    pub fn new(origin: &str, timeout: Duration) -> Result<Self, FetchError> {
        Self::build(origin, timeout, false)
    }

    /// Opt in to cleartext HTTP on a literal loopback IP for local fixtures.
    pub fn loopback_fixture(origin: &str, timeout: Duration) -> Result<Self, FetchError> {
        Self::build(origin, timeout, true)
    }

    fn build(origin: &str, timeout: Duration, fixture: bool) -> Result<Self, FetchError> {
        if timeout.is_zero() || Instant::now().checked_add(timeout).is_none() {
            return Err(FetchError::InvalidTimeout);
        }
        let uri: Uri = origin.parse().map_err(|_| FetchError::Origin)?;
        let authority = uri.authority().ok_or(FetchError::Origin)?;
        if authority.as_str().contains('@')
            || authority.host().is_empty()
            || origin.contains('#')
            || uri.path() != "/"
            || uri.query().is_some()
        {
            return Err(FetchError::Origin);
        }
        let scheme = if fixture { "http" } else { "https" };
        if uri.scheme_str() != Some(scheme)
            || (fixture
                && !authority
                    .host()
                    .trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback()))
        {
            return Err(FetchError::Origin);
        }

        let config = ureq::Agent::config_builder()
            .proxy(None)
            .https_only(!fixture)
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(timeout))
            .build();
        Ok(Self {
            release_id: None,
            origin: format!("{scheme}://{authority}"),
            agent: config.into(),
            timeout,
        })
    }

    /// Bind all requests to a verified release. Never retry a withdrawal
    /// as an unrestricted read of the same content hash.
    pub fn for_release(mut self, release_id: &[u8; 32]) -> Self {
        self.release_id = Some(bs58::encode(release_id).into_string());
        self
    }

    /// Fetch exactly the given half-open interval, already clipped to the
    /// pinned object length. Previously delivered groups are provisional
    /// until this call succeeds. Keep the same budget across attempts.
    pub fn fetch<S: GroupSink>(
        &self,
        pin: &Pin,
        interval: Interval,
        budget: &WireBudget,
        sink: &mut S,
    ) -> Result<(), FetchError> {
        let started = Instant::now();
        let (reader, length) = self.request(pin, interval)?;
        let reservation = budget.reserve(length).map_err(FetchError::Budget)?;
        let mut body = MeteredBody {
            reader,
            budget,
            reservation,
            consumed: 0,
            timed_out: false,
        };
        let decoded = decode_range(pin, interval.start, interval.end, &mut body, sink);
        if body.timed_out || started.elapsed() >= self.timeout {
            return Err(FetchError::Timeout);
        }
        decoded.map_err(FetchError::Decode)?;
        if body.consumed != length {
            return Err(FetchError::Metadata("content-length"));
        }
        Ok(())
    }

    /// Open one metadata-checked but UNVERIFIED proof for an external decoder.
    /// The caller must reserve the wire bound plus a trailing-byte probe,
    /// count actual reads including failures and validate the entire proof
    /// against the pin before committing any group. Prefer `fetch` otherwise.
    pub fn unverified_proof(
        &self,
        pin: &Pin,
        interval: Interval,
    ) -> Result<impl Read + 'static, FetchError> {
        let (reader, remaining) = self.request(pin, interval)?;
        Ok(FramedProof { reader, remaining })
    }

    fn request(
        &self,
        pin: &Pin,
        interval: Interval,
    ) -> Result<(impl Read + 'static, u64), FetchError> {
        let start = interval.start;
        let end = interval.end;
        let bound = wire_upper_bound(pin.len, start, end).map_err(FetchError::Interval)?;
        if end > pin.len {
            return Err(FetchError::Interval(PlanError::OutsideCover));
        }
        if interval.len() > MAX_INTERVAL {
            return Err(FetchError::WindowTooLarge);
        }
        let root = bs58::encode(pin.root).into_string();
        let len = pin.len;
        let url = format!(
            "{}/storage/proof/v1/b3/{root}?length={len}&start={start}&end={end}",
            self.origin
        );

        let mut request = self.agent.get(&url);
        if let Some(id) = &self.release_id {
            request = request.header("Mjolnir-Release-Id", id.as_str());
        }
        let response = request
            .header("connection", "close")
            .header("accept", MEDIA_TYPE)
            .header("accept-encoding", "identity")
            .call()
            .map_err(transport_error)?;
        if response.status().as_u16() != 200 {
            return Err(FetchError::Status(response.status().as_u16()));
        }
        let headers = response.headers();
        for name in ["content-encoding", "content-range", "transfer-encoding"] {
            if headers.contains_key(name) {
                return Err(FetchError::Metadata(name));
            }
        }

        for (name, expected) in [
            ("content-type", MEDIA_TYPE),
            ("mjolnir-blob-root", &root),
            ("mjolnir-blob-length", &len.to_string()),
            ("mjolnir-blob-interval", &format!("{start}-{end}")),
            (
                "etag",
                &format!("\"bao-g16-v1:{root}:{len}:{start}-{end}\""),
            ),
            ("accept-ranges", "none"),
            ("cache-control", "private, no-store, no-transform"),
        ] {
            if single_header(headers, name)? != expected {
                return Err(FetchError::Metadata(name));
            }
        }
        let length_header = single_header(headers, "content-length")?;
        let length = length_header
            .parse::<u64>()
            .ok()
            .filter(|n| n.to_string() == length_header)
            // Allow the decoder to read and charge one trailing-byte probe.
            .filter(|n| *n <= bound.saturating_add(1))
            .ok_or(FetchError::Metadata("content-length"))?;

        Ok((response.into_body().into_reader(), length))
    }
}

// A short HTTP frame must never look like clean EOF to a proof decoder.
struct FramedProof<R> {
    reader: R,
    remaining: u64,
}

impl<R: Read> Read for FramedProof<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.remaining == 0 {
            return Ok(0);
        }
        let n = self.reader.read(buf)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.remaining = self
            .remaining
            .checked_sub(n as u64)
            .ok_or(io::ErrorKind::InvalidData)?;
        Ok(n)
    }
}

fn single_header<'a>(headers: &'a HeaderMap, name: &'static str) -> Result<&'a str, FetchError> {
    let values = headers.get_all(name);
    let mut values = values.iter();
    let value = values.next().ok_or(FetchError::Metadata(name))?;
    if values.next().is_some() {
        return Err(FetchError::Metadata(name));
    }
    value.to_str().map_err(|_| FetchError::Metadata(name))
}

fn transport_error(error: ureq::Error) -> FetchError {
    match error {
        ureq::Error::Timeout(_) => FetchError::Timeout,
        ureq::Error::Io(error) if io_timed_out(&error) => FetchError::Timeout,
        _ => FetchError::Transport,
    }
}

fn io_timed_out(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::TimedOut
        || matches!(
            error
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<ureq::Error>()),
            Some(ureq::Error::Timeout(_))
        )
}

struct MeteredBody<'a, R> {
    reader: R,
    budget: &'a WireBudget,
    reservation: Reservation,
    consumed: u64,
    timed_out: bool,
}

impl<R: Read> Read for MeteredBody<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.reader.read(buf) {
            Ok(count) => {
                // HTTP Content-Length framing bounds bytes exposed by the reader.
                self.consumed += count as u64;
                Ok(count)
            }
            Err(error) => {
                self.timed_out |= io_timed_out(&error);
                Err(error)
            }
        }
    }
}

impl<R> Drop for MeteredBody<'_, R> {
    fn drop(&mut self) {
        self.budget
            .commit(self.reservation, self.consumed)
            .expect("exclusive reservation and HTTP-framed byte count");
    }
}
