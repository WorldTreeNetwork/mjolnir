//! The `certificates` answer of the serving socket: the certificate catalog,
//! what the issuer says about itself, and one host when the request names one.
//!
//! The catalog part comes from one snapshot, chosen with the listener's own
//! selection. The issuer part comes from one snapshot of the state the issuer
//! publishes. Nothing here takes a lock or writes.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use arc_swap::ArcSwap;
use serde_json::{json, Value};

use crate::catalog::{self, Catalog, Material};
use crate::declare::Declaration;
use crate::issuer::{self, LastAttempt, LastRead, NameState};
use crate::requests::{self, InForce};
use crate::schedule::PLACES;
use crate::store::{self, unix_secs};

/// Names of one certificate that are listed.
const NAMES_MAX: usize = 100;
const ISSUER_DN_MAX: usize = 255;

/// What the answer is made from.
pub struct View {
    pub catalog: Arc<ArcSwap<Catalog>>,
    pub issuer: Arc<ArcSwap<issuer::State>>,
    /// A TCP listener with TLS is bound.
    pub tls: bool,
    pub quic: bool,
    /// The certificate store.
    pub store: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    TooLarge,
    /// The store could not be asked about the host.
    Unavailable,
}

/// One certificate of the catalog, and the host it is looked up by.
struct Entry<'a> {
    host: Option<&'a str>,
    source: &'static str,
    material: &'a Material,
}

fn entries(catalog: &Catalog) -> Vec<Entry<'_>> {
    let mut out = Vec::new();
    for (map, source) in [(&catalog.exact, "cert"), (&catalog.stored, "stored")] {
        let mut hosts: Vec<_> = map.iter().collect();
        hosts.sort_by_key(|(host, _)| *host);
        out.extend(hosts.into_iter().map(|(host, material)| Entry {
            host: Some(host),
            source,
            material,
        }));
    }
    for (material, source) in [
        (&catalog.combined, "combined"),
        (&catalog.static_cert, "static"),
    ] {
        out.extend(material.iter().map(|material| Entry {
            host: None,
            source,
            material,
        }));
    }
    out
}

/// The answer line. `limit` counts its newline.
pub fn answer(
    view: &View,
    instance: &str,
    host: Option<&str>,
    now: SystemTime,
    limit: usize,
) -> Result<Vec<u8>, Fault> {
    let directory = match host {
        Some(host) => Some(directory_exists(view, host)?),
        None => None,
    };
    let catalog = view.catalog.load_full();
    let state = view.issuer.load_full();
    let entries = entries(&catalog);
    let default = catalog::default_cert(&catalog, now);
    let picked = |name: &str| catalog::named(&catalog, name, now).or(default);

    let mut out = Bounded {
        line: Vec::new(),
        limit,
    };
    out.text(&format!(
        "{{\"v\":1,\"instance\":{},\"listeners\":{},\"requests\":{},\"issuer\":{},\"certificates\":[",
        json!(instance),
        json!({"tls": view.tls, "quic": view.quic}),
        requests_part(&state),
        issuer_part(&state, now),
    ))?;
    let mut first = true;
    for entry in &entries {
        if host.is_some() && entry.host != host {
            continue;
        }
        let selected = entry.host.map(|name| {
            picked(name).is_some_and(|material| std::ptr::eq(material, entry.material))
        });
        out.item(&mut first, &certificate(entry, selected, &state))?;
    }
    out.text("],\"wanted\":[")?;
    let mut first = true;
    let running = state.running.as_ref();
    for row in state.declared.rows() {
        if host.is_some_and(|host| host != row.name) || running.is_some_and(|r| r.name == row.name)
        {
            continue;
        }
        let known = state.names.get(&row.name);
        out.item(
            &mut first,
            &wanted(&row.name, &row.declaration, known, false, &state),
        )?;
    }
    if let Some(turn) = running.filter(|turn| host.is_none_or(|host| host == turn.name)) {
        let known = state.names.get(&turn.name);
        out.item(
            &mut first,
            &wanted(&turn.name, &turn.declaration, known, true, &state),
        )?;
    }
    out.text("]")?;
    if let (Some(host), Some(directory)) = (host, directory) {
        // With no listener bound nothing is served, whatever the catalog has.
        let served = view.tls.then(|| picked(host)).flatten().and_then(|found| {
            entries
                .iter()
                .find(|entry| std::ptr::eq(entry.material, found))
        });
        let covered = served.is_some() && catalog::named(&catalog, host, now).is_some();
        let exact = covered && served.is_some_and(|entry| entry.host == Some(host));
        let declared = state
            .declared
            .get(host)
            .map(|found| json!({"issuer": found.issuer, "declared_by": found.declared_by}));
        let member = json!({
            "name": host,
            "directory": directory,
            "declared": declared,
            "covered": covered,
            "exact": exact,
            "served": served.map(|entry| json!({
                "host": entry.host,
                "source": entry.source,
                "not_after": seconds(entry.material.not_after),
                "sha256": entry.material.sha256,
            })),
        });
        out.text(&format!(",\"host\":{member}"))?;
    }
    out.text("}\n")?;
    Ok(out.line)
}

struct Bounded {
    line: Vec<u8>,
    limit: usize,
}

impl Bounded {
    fn text(&mut self, text: &str) -> Result<(), Fault> {
        if self.line.len() + text.len() > self.limit {
            return Err(Fault::TooLarge);
        }
        self.line
            .write_all(text.as_bytes())
            .map_err(|_| Fault::TooLarge)
    }

    fn item(&mut self, first: &mut bool, value: &Value) -> Result<(), Fault> {
        if !std::mem::take(first) {
            self.text(",")?;
        }
        self.text(&value.to_string())
    }
}

/// Whether the store has a directory for the name, now. Only a name that can
/// have one is looked up, so no other text becomes a path. An error is not
/// "no": the caller would admit a name on it.
fn directory_exists(view: &View, host: &str) -> Result<bool, Fault> {
    let bare = host.strip_prefix("*.").unwrap_or(host);
    if !requests::is_canonical_host(bare) {
        return Ok(false);
    }
    let path = store::name_dir(&view.store, host);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(Fault::Unavailable),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Fault::Unavailable),
    }
}

/// Unix seconds that fit a signed 64-bit integer.
fn seconds(time: SystemTime) -> u64 {
    unix_secs(time).min(i64::MAX as u64)
}

fn requests_part(state: &issuer::State) -> Value {
    let (count, skipped, over_limit) = match &*state.requests {
        InForce::File(file) => (file.names.len(), file.skipped, file.over_limit),
        InForce::None | InForce::Missing => (0, 0, 0),
    };
    let (result, kind, sha256) = match &state.last_read {
        LastRead::Accepted => ("accepted", None, None),
        LastRead::Missing => ("missing", None, None),
        LastRead::Refused { kind, sha256 } => ("refused", Some(kind.as_str()), sha256.as_deref()),
    };
    json!({
        "in_force": {
            "source": state.requests.source(),
            "sha256": state.requests.sha256(),
            "count": count,
            "skipped": skipped,
            "over_limit": over_limit,
        },
        "last_read": {"result": result, "kind": kind, "sha256": sha256},
    })
}

fn issuer_part(state: &issuer::State, now: SystemTime) -> Value {
    let now = seconds(now);
    let account = match state.account {
        Some((until, kind)) if until > now => {
            json!({"state": "waiting", "until_unix": until, "kind": kind.as_str()})
        }
        _ => json!({"state": "ok", "until_unix": null, "kind": null}),
    };
    let taken: Vec<u64> = state
        .places
        .iter()
        .copied()
        .filter(|at| *at > now)
        .collect();
    let next = (taken.len() >= PLACES)
        .then(|| taken.iter().min())
        .flatten();
    json!({
        "attempt_seq": state.attempt_seq,
        "account": account,
        "first_issue": {"used": taken.len(), "limit": PLACES, "next_place_unix": next},
    })
}

fn certificate(entry: &Entry<'_>, selected: Option<bool>, state: &issuer::State) -> Value {
    let material = entry.material;
    let names: Vec<&str> = material
        .sans
        .iter()
        .map(String::as_str)
        .filter(|name| is_dns_name(name))
        .take(NAMES_MAX)
        .collect();
    let stored = entry.host.filter(|_| entry.source == "stored");
    json!({
        "host": entry.host,
        "names": names,
        "more_names": names.len() < material.sans.len(),
        "source": entry.source,
        "selected": selected,
        "authority": stored
            .and_then(|name| state.authorities.get(name))
            .map(|word| word.as_str()),
        "produced_by": stored.map(|_| material.produced_by.as_str()),
        "not_before": seconds(material.not_before),
        "not_after": seconds(material.not_after),
        "sha256": material.sha256,
        "issuer_dn": printable(&material.issuer_dn),
    })
}

/// A certificate can hold any text as a name. One that is not a DNS name is
/// left out and counted as one more.
fn is_dns_name(name: &str) -> bool {
    let bare = name.strip_prefix("*.").unwrap_or(name);
    name.len() <= 253
        && !bare.is_empty()
        && bare
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

/// Printable ASCII, at most 255 bytes. Any other byte becomes `?`.
fn printable(text: &str) -> String {
    text.bytes()
        .take(ISSUER_DN_MAX)
        .map(|b| match b {
            b' '..=b'~' => char::from(b),
            _ => '?',
        })
        .collect()
}

fn wanted(
    name: &str,
    declaration: &Declaration,
    known: Option<&NameState>,
    running: bool,
    state: &issuer::State,
) -> Value {
    json!({
        "name": name,
        "issuer": declaration.issuer,
        "declared_by": declaration.declared_by,
        "authority": state.authorities.get(name).map(|word| word.as_str()),
        "state": if running { "running" } else { known.map_or("due", |known| known.state) },
        "next_permitted_unix": known
            .filter(|_| !running)
            .and_then(|known| known.next_permitted_unix),
        "last_attempt": known.and_then(|known| known.last_attempt).map(last_attempt),
    })
}

fn last_attempt(last: LastAttempt) -> Value {
    json!({
        "seq": last.seq,
        "state": last.state,
        "kind": last.kind.map(|kind| kind.as_str()),
        "ended_unix": last.ended_unix,
    })
}
