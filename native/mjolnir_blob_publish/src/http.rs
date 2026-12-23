//! Bounded client for an operator-chosen origin.
//!
//! HTTPS with certificate checks is the default. Cleartext is accepted only
//! for a literal loopback address when the operator sets the fixture flag.
//! Redirects and proxies are off. Response bodies are capped.

use std::io::Read;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use mjolnir_blob_publication::{BlobRoot, RecordId};
use ureq::http::Uri;

use crate::RunError;

const JSON_CAP: u64 = 64 * 1024;

#[derive(Clone)]
pub struct Origin {
    base: String,
    agent: ureq::Agent,
    loopback: bool,
}

impl Origin {
    pub fn new(text: &str, timeout: Duration, loopback: bool) -> Result<Self, RunError> {
        if timeout.is_zero() || Instant::now().checked_add(timeout).is_none() {
            return Err(RunError::Input(
                "timeout must be positive and representable",
            ));
        }
        let uri: Uri = text
            .parse()
            .map_err(|_| RunError::Input("origin is not a URL"))?;
        let authority = uri
            .authority()
            .ok_or(RunError::Input("origin has no host"))?;
        if authority.as_str().contains('@')
            || uri.path() != "/" && uri.path() != ""
            || uri.query().is_some()
            || text.contains('#')
        {
            return Err(RunError::Input("origin must be scheme and host only"));
        }
        let host = authority.host().trim_matches(['[', ']']);
        let ip = host.parse::<IpAddr>().ok();
        let literal_loopback = ip.is_some_and(|ip| ip.is_loopback());
        if loopback {
            if uri.scheme_str() != Some("http") || !literal_loopback {
                return Err(RunError::Input(
                    "loopback fixture mode accepts only http://127.0.0.1 or http://[::1]",
                ));
            }
        } else if uri.scheme_str() != Some("https") {
            return Err(RunError::Input(
                "origin must be https unless loopback fixture mode is set",
            ));
        }
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .https_only(!loopback)
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(timeout))
            .build();
        Ok(Self {
            base: format!("{}://{authority}", uri.scheme_str().unwrap_or("https")),
            agent: config.into(),
            loopback,
        })
    }

    pub fn loopback(&self) -> bool {
        self.loopback
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn get(&self, path: &str) -> Result<HttpResponse, RunError> {
        self.read(
            self.agent
                .get(&self.url(path))
                .header("cache-control", "no-cache")
                .call(),
            mjolnir_blob_resolver::MAX_RESOLVE_BODY as u64,
        )
    }

    pub fn verify_artifact(&self, path: &str, digest: &crate::Digests) -> Result<(), RunError> {
        let mut response = self
            .agent
            .get(self.url(path))
            .header("accept-encoding", "identity")
            .header("cache-control", "no-cache")
            .call()
            .map_err(|_| RunError::Transport)?;
        if response.status().as_u16() != 200
            || response.headers().contains_key("content-encoding")
            || response.headers().contains_key("transfer-encoding")
            || response
                .headers()
                .get("content-length")
                .and_then(|n| n.to_str().ok())
                != Some(digest.length.to_string().as_str())
        {
            return Err(RunError::Mismatch);
        }
        let got = crate::artifacts::hash_reader(response.body_mut().as_reader(), digest.length)?;
        if got != *digest {
            return Err(RunError::Mismatch);
        }
        Ok(())
    }

    pub fn post_empty(&self, path: &str) -> Result<HttpResponse, RunError> {
        self.read(
            self.agent.post(&self.url(path)).send(&[] as &[u8]),
            JSON_CAP,
        )
    }

    pub fn post_bytes(
        &self,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<HttpResponse, RunError> {
        self.read(
            self.agent
                .post(&self.url(path))
                .header("content-type", content_type)
                .header("accept-encoding", "identity")
                .header("connection", "close")
                .send(body),
            JSON_CAP,
        )
    }

    pub fn put_file(
        &self,
        path: &str,
        intent: &str,
        body: &std::fs::File,
        len: u64,
    ) -> Result<HttpResponse, RunError> {
        self.read(
            self.agent
                .put(&self.url(path))
                .header("content-length", &len.to_string())
                .header("mjolnir-upload-intent", intent)
                .header("accept-encoding", "identity")
                .header("connection", "close")
                .send(body),
            JSON_CAP,
        )
    }

    pub fn get_proof_header(
        &self,
        path: &str,
        header: &str,
        value: &str,
    ) -> Result<HttpResponse, RunError> {
        self.read(
            self.agent.get(&self.url(path)).header(header, value).call(),
            JSON_CAP,
        )
    }

    fn read(
        &self,
        result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        cap: u64,
    ) -> Result<HttpResponse, RunError> {
        let mut response = result.map_err(|_| RunError::Transport)?;
        if response.headers().get("content-encoding").is_some()
            || response.headers().get("transfer-encoding").is_some()
        {
            return Err(RunError::Transport);
        }
        let status = response.status().as_u16();
        let mut reader = response.body_mut().as_reader();
        let bytes = read_cap(&mut reader, cap)?;
        Ok(HttpResponse { status, bytes })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

pub struct HttpResponse {
    pub status: u16,
    pub bytes: Vec<u8>,
}

impl HttpResponse {
    pub fn json(&self) -> Result<serde_json::Value, RunError> {
        serde_json::from_slice(&self.bytes).map_err(|_| RunError::Status(self.status))
    }
}

fn read_cap(reader: &mut impl Read, cap: u64) -> Result<Vec<u8>, RunError> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = reader.read(&mut chunk).map_err(|_| RunError::Transport)?;
        if n == 0 {
            break;
        }
        if buf.len() as u64 + n as u64 > cap {
            return Err(RunError::Transport);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(buf)
}

#[derive(Clone, Copy)]
pub struct Endpoint<'a> {
    pub ingest: &'a Origin,
    pub public: &'a Origin,
}

pub fn object_path(root: &BlobRoot) -> String {
    format!("/ingest/v1/objects/{root}")
}

pub fn receipt_path(id: &RecordId) -> String {
    format!("/ingest/v1/receipts/{id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_mode_is_literal_loopback_only() {
        let timeout = Duration::from_secs(2);
        assert!(Origin::new("http://127.0.0.1:9/", timeout, true).is_ok());
        assert!(Origin::new("http://[::1]:9", timeout, true).is_ok());
        assert!(Origin::new("http://localhost:9", timeout, true).is_err());
        assert!(Origin::new("http://8.8.8.8:9", timeout, true).is_err());
        assert!(Origin::new("https://example.com", timeout, true).is_err());
        assert!(Origin::new("http://127.0.0.1:9", timeout, false).is_err());
        assert!(Origin::new("https://downloads.example", timeout, false).is_ok());
    }
}
