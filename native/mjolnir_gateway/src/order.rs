//! What a turn of the issuer does on the network: the DNS zone, the account,
//! one order and its proof. It decides nothing about who may order what.

use std::path::Path;

use tokio::time::Instant;

use crate::acme::{self, AccountFail, CaSession, FailKind, Heard, Method, OrderFail};
use crate::cloudflare::{CloudflareClient, CloudflareError, RecordId, ZoneId};
use crate::issuer::Snapshot;
use crate::store::{self, TxtId};

/// What a DNS-01 order needs beside the account.
#[derive(Clone, Debug)]
pub struct Dns {
    pub token: String,
    pub zone: ZoneId,
}

/// The far side of a turn. The scheduler's tests put another one in its place.
#[allow(async_fn_in_trait)]
pub trait Network {
    type Session;

    async fn find_zone(
        &self,
        snapshot: &Snapshot,
        token: &str,
        name: &str,
    ) -> Result<ZoneId, CloudflareError>;

    /// `heard` belongs to the caller. The session goes on noting in it what
    /// the CA asks for, so nothing is lost when a call is cut off.
    async fn open_account(
        &self,
        snapshot: &Snapshot,
        heard: &Heard,
    ) -> Result<Self::Session, AccountFail>;

    /// Write an account file that could not be written before.
    fn flush(&self, session: &mut Self::Session);

    /// One order, from its creation to the certificate and key as PEM. No step
    /// waits past `deadline`. A TXT record that was made is put in `created`,
    /// and the caller deletes it.
    async fn obtain(
        &self,
        snapshot: &Snapshot,
        session: &Self::Session,
        name: &str,
        dns: Option<&Dns>,
        deadline: Instant,
        created: &mut Option<TxtId>,
    ) -> Result<Vec<u8>, OrderFail>;

    async fn delete_txt(
        &self,
        snapshot: &Snapshot,
        token: &str,
        name: &str,
        txt: &TxtId,
        deadline: Instant,
    );
}

pub fn challenge_fqdn(name: &str) -> String {
    let base = name.strip_prefix("*.").unwrap_or(name);
    format!("_acme-challenge.{base}")
}

/// Cloudflare and the CA of the configuration.
pub struct Live;

fn cloudflare(snapshot: &Snapshot, token: &str) -> Result<CloudflareClient, CloudflareError> {
    CloudflareClient::with_options(
        token.to_owned(),
        snapshot.cloudflare_base.clone(),
        snapshot.http_timeout,
    )
}

fn failed(kind: FailKind, message: impl ToString) -> OrderFail {
    OrderFail {
        message: message.to_string(),
        kind,
        retry_after: None,
    }
}

impl Network for Live {
    type Session = CaSession;

    async fn find_zone(
        &self,
        snapshot: &Snapshot,
        token: &str,
        name: &str,
    ) -> Result<ZoneId, CloudflareError> {
        let client = cloudflare(snapshot, token)?;
        client
            .find_zone(&challenge_fqdn(name))
            .await
            .map(|(id, _)| id)
    }

    async fn open_account(
        &self,
        snapshot: &Snapshot,
        heard: &Heard,
    ) -> Result<CaSession, AccountFail> {
        acme::open_account(
            &snapshot.directory_url,
            &snapshot.email,
            &snapshot.directory,
            snapshot.http_timeout,
            heard,
        )
        .await
    }

    fn flush(&self, session: &mut CaSession) {
        if let Err(err) = session.flush_pending() {
            tracing::error!(error = %err, "account file was not written; keeping the registered key");
        }
    }

    async fn obtain(
        &self,
        snapshot: &Snapshot,
        session: &CaSession,
        name: &str,
        dns: Option<&Dns>,
        deadline: Instant,
        created: &mut Option<TxtId>,
    ) -> Result<Vec<u8>, OrderFail> {
        let order = self.one_order(snapshot, session, name, dns, deadline, created);
        if crate::hooks::var("MJOLNIR_TEST_CANCEL_ORDER").as_deref() == Some(name) {
            // The whole of it is dropped where it stands.
            let cancelled = tokio::time::timeout(std::time::Duration::from_secs(2), order);
            return cancelled
                .await
                .unwrap_or_else(|_| Err(failed(FailKind::Internal, "a test cancelled it")));
        }
        order.await
    }

    async fn delete_txt(
        &self,
        snapshot: &Snapshot,
        token: &str,
        name: &str,
        txt: &TxtId,
        deadline: Instant,
    ) {
        let client = match cloudflare(snapshot, token) {
            Ok(client) => client,
            Err(err) => {
                tracing::error!(name, record = %txt.id, error = %err, "TXT delete failed; the record stays outstanding");
                return;
            }
        };
        let deleted = tokio::time::timeout_at(
            deadline,
            client.delete_txt(&ZoneId(txt.zone.clone()), &RecordId(txt.id.clone())),
        )
        .await;
        match deleted {
            Err(_) => {
                tracing::error!(name, record = %txt.id, "TXT delete ran out of time; the record stays outstanding");
            }
            Ok(Ok(())) => {
                if let Ok(mut ids) = store::read_txt_ids(&snapshot.directory, name) {
                    ids.retain(|existing| existing != txt);
                    let _ = store::write_txt_ids(&snapshot.directory, name, &ids);
                }
            }
            Ok(Err(err)) => {
                tracing::error!(
                    name,
                    zone = %txt.zone,
                    record = %txt.id,
                    error = %err,
                    "TXT delete failed; the record stays outstanding"
                );
            }
        }
    }
}

impl Live {
    async fn one_order(
        &self,
        snapshot: &Snapshot,
        session: &CaSession,
        name: &str,
        dns: Option<&Dns>,
        deadline: Instant,
        created: &mut Option<TxtId>,
    ) -> Result<Vec<u8>, OrderFail> {
        let method = match dns {
            Some(_) => Method::Dns01,
            None => Method::Http01,
        };
        let late = |what: &str| {
            failed(
                FailKind::Timeout,
                format!("{what} exceeded the attempt budget"),
            )
        };
        let order = tokio::time::timeout_at(deadline, session.begin(name, method))
            .await
            .map_err(|_| late("order open"))??;
        // Answered until this function is left, on whatever path.
        let _planted = match order.http_answer() {
            Some((token, answer)) => Some(
                crate::challenge::table()
                    .plant(token, answer)
                    .ok_or_else(|| failed(FailKind::CaError, "unusable challenge token"))?,
            ),
            None => None,
        };
        if let (Some(dns), Some(value)) = (dns, order.txt_value().map(str::to_owned)) {
            let client =
                cloudflare(snapshot, &dns.token).map_err(|err| failed(FailKind::Dns, err))?;
            let id = tokio::time::timeout_at(
                deadline,
                client.create_txt(&dns.zone, &challenge_fqdn(name), &value, 60),
            )
            .await
            .map_err(|_| late("TXT create"))?
            .map_err(|err| failed(FailKind::Dns, err))?;
            let txt = TxtId {
                zone: dns.zone.0.clone(),
                id: id.0,
            };
            if let Err(err) = remember_txt(&snapshot.directory, name, &txt) {
                tracing::error!(
                    name,
                    error = %err,
                    "TXT journal was not written; the known record will still be deleted"
                );
            }
            *created = Some(txt);
            tokio::time::sleep_until(deadline.min(Instant::now() + snapshot.propagation)).await;
        }
        let finished = tokio::time::timeout_at(deadline, order.finish(snapshot.poll_every))
            .await
            .map_err(|_| late("order"))?;
        if crate::hooks::var("MJOLNIR_TEST_PANIC_ORDER").as_deref() == Some(name) {
            panic!("a test asked for it");
        }
        finished
    }
}

fn remember_txt(directory: &Path, name: &str, txt: &TxtId) -> Result<(), String> {
    let mut ids = store::read_txt_ids(directory, name).map_err(|e| e.to_string())?;
    if !ids.iter().any(|existing| existing == txt) {
        ids.push(txt.clone());
    }
    store::write_txt_ids(directory, name, &ids).map_err(|e| e.to_string())
}
