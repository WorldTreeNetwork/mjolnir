//! Anonymous HTTPS fetches. Cleartext is limited to an explicit loopback fixture.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::io::{self, Read};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use ureq::http::{HeaderMap, Uri};

use crate::Error;

pub(crate) struct Http {
    origin: String,
    agent: ureq::Agent,
    timeout: Duration,
}

impl Http {
    pub(crate) fn open(origin: &str, timeout: Duration, fixture: bool) -> Result<Self, Error> {
        if timeout.is_zero() || Instant::now().checked_add(timeout).is_none() {
            return Err(Error::InvalidTimeout);
        }
        let uri: Uri = origin.parse().map_err(|_| Error::Origin)?;
        let authority = uri.authority().ok_or(Error::Origin)?;
        if authority.as_str().contains('@')
            || authority.host().is_empty()
            || origin.contains('#')
            || uri.path() != "/"
            || uri.query().is_some()
        {
            return Err(Error::Origin);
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
            return Err(Error::Origin);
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
            origin: format!("{scheme}://{authority}"),
            agent: config.into(),
            timeout,
        })
    }

    /// `GET` `path` and return a 200 body no larger than `max`.
    ///
    /// No `Authorization`, cookie or proxy header is set. A redirect status is
    /// an error even when the body is a well-formed publication.
    pub(crate) fn get(&self, path: &str, max: usize) -> Result<Vec<u8>, Error> {
        if !path.starts_with("/publications/v1/") || path.contains(['?', '#', '\\']) {
            return Err(Error::Origin);
        }
        let started = Instant::now();
        let mut response = self
            .agent
            .get(format!("{}{path}", self.origin))
            .header("connection", "close")
            .header("accept", "application/cbor")
            .header("cache-control", "no-cache")
            .header("accept-encoding", "identity")
            .call()
            .map_err(transport_error)?;
        if started.elapsed() >= self.timeout {
            return Err(Error::Timeout);
        }
        match response.status().as_u16() {
            200 => {}
            301 | 302 | 303 | 307 | 308 => return Err(Error::Redirect),
            404 => return Err(Error::NotFound),
            410 => return Err(Error::Gone),
            status => return Err(Error::Status(status)),
        }
        let headers = response.headers().clone();
        if single(&headers, "content-type")? != "application/cbor" {
            return Err(Error::Framing);
        }
        for name in [
            "content-encoding",
            "transfer-encoding",
            "content-range",
            "location",
        ] {
            if headers.contains_key(name) {
                return Err(Error::Framing);
            }
        }
        let declared = single(&headers, "content-length")?;
        let length = declared
            .parse::<usize>()
            .ok()
            .filter(|value| value.to_string() == declared)
            .ok_or(Error::Framing)?;
        if length > max {
            return Err(Error::OverLimit);
        }
        let mut body = vec![0; length];
        response
            .body_mut()
            .as_reader()
            .read_exact(&mut body)
            .map_err(read_error)?;
        if started.elapsed() >= self.timeout {
            return Err(Error::Timeout);
        }
        Ok(body)
    }
}

fn single<'a>(headers: &'a HeaderMap, name: &'static str) -> Result<&'a str, Error> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().ok_or(Error::Framing)?;
    if values.next().is_some() {
        return Err(Error::Framing);
    }
    value.to_str().map_err(|_| Error::Framing)
}

fn transport_error(error: ureq::Error) -> Error {
    match error {
        ureq::Error::Timeout(_) => Error::Timeout,
        ureq::Error::Io(error) if timed_out(&error) => Error::Timeout,
        _ => Error::Transport,
    }
}

fn read_error(error: io::Error) -> Error {
    if timed_out(&error) {
        Error::Timeout
    } else {
        Error::Transport
    }
}

fn timed_out(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::TimedOut
        || matches!(
            error
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<ureq::Error>()),
            Some(ureq::Error::Timeout(_))
        )
}
