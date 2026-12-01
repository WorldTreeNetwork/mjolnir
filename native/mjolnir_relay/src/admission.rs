//! Iroh session admission for the `mint_iroh` phase.
//!
//! Operator flags, same strings as the mint server:
//! - `MJOLNIR_RELAY_LIMITS` unset or not exactly `true`: off. Sessions are not counted.
//! - `true` and `MJOLNIR_RELAY_LIMITS_PHASE=mint_iroh`: mint limits and this session cap.
//!   Pending handshakes and live sessions share `MJOLNIR_RELAY_MAX_SESSIONS`.
//! - `true` and `MJOLNIR_RELAY_LIMITS_PHASE=owner_book`: the owner book, when every
//!   required number parses. `from_values` does not carry those numbers, so that
//!   four-argument call stays fail-closed. `from_env` does.
//! - `true` with any other phase, including `full` or `iroh_sessions`: fail closed.
//!
//! This map counts only `mint_iroh`. `owner_book` does not insert rows here.
//! WebTransport, payload, and pulls are not enforced by this map. There is no
//! separate pending budget. The handshake timeout already bounds how long a
//! setup sits in the pending count. That count is part of the tenant session total.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::canonical_owner;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    FailClosed,
    Sessions,
    /// Exact phase `owner_book`. The book enforces. Export is not this mode.
    OwnerBook,
}

/// Byte rates and pull cap for [`Mode::OwnerBook`]. Mint numbers are checked
/// and not stored: this process does not mint, and it does not export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookCaps {
    pub max_pulls: usize,
    pub ingress_bps: u64,
    pub egress_bps: u64,
    pub burst_ms: u64,
    pub ingress_capacity: u64,
    pub egress_capacity: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub mode: Mode,
    pub max_sessions: usize,
    /// Configured owner rows. `1..=4096` when sessions are enforced. Rows are
    /// retained until process restart. A full map refuses a new owner.
    pub max_owners: usize,
    pub owner_book: Option<BookCaps>,
    /// `true` only when phase `owner_book` was named and its numbers were rejected.
    /// Both transports then refuse new sessions. A different fail-closed phase
    /// leaves this false, so WebTransport stays as it was for `mint_iroh`.
    pub owner_book_closed: bool,
}

impl Limits {
    pub fn off() -> Self {
        Self {
            mode: Mode::Off,
            max_sessions: 0,
            max_owners: 0,
            owner_book: None,
            owner_book_closed: false,
        }
    }

    fn closed(owner_book_named: bool) -> Self {
        Self {
            mode: Mode::FailClosed,
            max_sessions: 0,
            max_owners: 0,
            owner_book: None,
            owner_book_closed: owner_book_named,
        }
    }

    pub fn from_values(
        limits: Option<&str>,
        phase: Option<&str>,
        max_sessions: Option<&str>,
        max_owners: Option<&str>,
    ) -> Self {
        match limits {
            Some("true") if phase == Some("mint_iroh") => match (positive(max_sessions), owner_cap(max_owners)) {
                (Some(max_sessions), Some(max_owners)) => Self {
                    mode: Mode::Sessions,
                    max_sessions,
                    max_owners,
                    owner_book: None,
                    owner_book_closed: false,
                },
                _ => Self::closed(false),
            },
            Some("true") => Self::closed(false),
            _ => Self::off(),
        }
    }

    /// Phase `owner_book` with the same required names the mint parser checks.
    /// Missing, zero, or unparsable fails closed. Room breakout must be 64,
    /// because that is the book's fixed slot count. Session cap is `1..=64`
    /// for the same reason. Export period is not a key here.
    pub fn owner_book_from(values: &[(&str, &str)]) -> Self {
        let lookup = |key: &str| values.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        let mut ints = std::collections::BTreeMap::<&str, u64>::new();
        for key in OWNER_BOOK_KEYS {
            let Some(n) = positive_u64(lookup(key)) else {
                return Self::closed(true);
            };
            ints.insert(key, n);
        }
        let owners = ints["MJOLNIR_RELAY_MAX_OWNERS"];
        let sessions = ints["MJOLNIR_RELAY_MAX_SESSIONS"];
        let pulls = ints["MJOLNIR_RELAY_MAX_PULLS"];
        // The pull counter is a u32: a larger cap cannot start, so it is refused
        // here and by the mint, not accepted and then closed at startup.
        if !(1..=4096).contains(&owners) || !(1..=64).contains(&sessions) || !(1..=MAX_PULLS).contains(&pulls) {
            return Self::closed(true);
        }
        if ints["MJOLNIR_RELAY_ROOM_BREAKOUT"] != 64 {
            return Self::closed(true);
        }
        let ingress_bps = ints["MJOLNIR_RELAY_INGRESS_BPS"];
        let egress_bps = ints["MJOLNIR_RELAY_EGRESS_BPS"];
        let burst_ms = ints["MJOLNIR_RELAY_BURST_MS"];
        let (Some(ingress_capacity), Some(egress_capacity)) = (
            burst_bytes(ingress_bps, burst_ms),
            burst_bytes(egress_bps, burst_ms),
        ) else {
            return Self::closed(true);
        };
        Self {
            mode: Mode::OwnerBook,
            max_sessions: sessions as usize,
            max_owners: owners as usize,
            owner_book: Some(BookCaps {
                max_pulls: pulls as usize,
                ingress_bps,
                egress_bps,
                burst_ms,
                ingress_capacity,
                egress_capacity,
            }),
            owner_book_closed: false,
        }
    }

    pub fn from_env() -> Self {
        let limits = std::env::var("MJOLNIR_RELAY_LIMITS").ok();
        let phase = std::env::var("MJOLNIR_RELAY_LIMITS_PHASE").ok();
        if limits.as_deref() == Some("true") && phase.as_deref() == Some("owner_book") {
            let pairs: Vec<(String, String)> = OWNER_BOOK_KEYS
                .iter()
                .filter_map(|key| std::env::var(key).ok().map(|value| ((*key).to_string(), value)))
                .collect();
            let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            return Self::owner_book_from(&borrowed);
        }
        Self::from_values(
            limits.as_deref(),
            phase.as_deref(),
            std::env::var("MJOLNIR_RELAY_MAX_SESSIONS").ok().as_deref(),
            std::env::var("MJOLNIR_RELAY_MAX_OWNERS").ok().as_deref(),
        )
    }
}

/// Largest `MJOLNIR_RELAY_MAX_PULLS` phase `owner_book` accepts. The mint uses the same bound.
pub const MAX_PULLS: u64 = u32::MAX as u64;

const OWNER_BOOK_KEYS: &[&str] = &[
    "MJOLNIR_RELAY_MINT_PER_MIN",
    "MJOLNIR_RELAY_MINT_FAIL_PER_MIN",
    "MJOLNIR_RELAY_MINT_FAIL_BURST",
    "MJOLNIR_RELAY_MINT_INFLIGHT",
    "MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL",
    "MJOLNIR_RELAY_MAX_OWNERS",
    "MJOLNIR_RELAY_MAX_SESSIONS",
    "MJOLNIR_RELAY_MAX_PULLS",
    "MJOLNIR_RELAY_INGRESS_BPS",
    "MJOLNIR_RELAY_EGRESS_BPS",
    "MJOLNIR_RELAY_BURST_MS",
    "MJOLNIR_RELAY_ROOM_BREAKOUT",
];

fn positive_u64(raw: Option<&str>) -> Option<u64> {
    let n: u64 = raw?.parse().ok()?;
    (n > 0).then_some(n)
}

fn burst_bytes(bps: u64, ms: u64) -> Option<u64> {
    let bytes = u128::from(bps).checked_mul(u128::from(ms))? / 8_000;
    let n = u64::try_from(bytes).ok()?;
    (n >= 1).then_some(n)
}

fn positive(raw: Option<&str>) -> Option<usize> {
    let n: usize = raw?.parse().ok()?;
    (n > 0).then_some(n)
}

fn owner_cap(raw: Option<&str>) -> Option<usize> {
    let n: usize = raw?.parse().ok()?;
    (1..=4096).contains(&n).then_some(n)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Pending,
    Setup,
    Admitted,
    Running,
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    Open,
    Protected,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AdmitError {
    Closed,
    BadRoot,
    SessionsFull,
    OwnersFull,
    Phase,
}

pub fn owner_of_root(root: &str) -> Result<(String, RootKind), AdmitError> {
    let mut parts = root.split('/');
    if parts.next() != Some("t") {
        return Err(AdmitError::BadRoot);
    }
    let owner = parts.next().ok_or(AdmitError::BadRoot)?;
    if !canonical_owner(owner) {
        return Err(AdmitError::BadRoot);
    }
    let kind = match parts.next() {
        Some("~open") => RootKind::Open,
        Some(seg) if !seg.is_empty() && seg != "." && seg != ".." => RootKind::Protected,
        None => RootKind::Protected,
        Some(_) => return Err(AdmitError::BadRoot),
    };
    if parts.any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err(AdmitError::BadRoot);
    }
    Ok((owner.to_string(), kind))
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    pub pending: usize,
    pub sessions: usize,
}

struct State {
    limits: Limits,
    owners: HashMap<String, Counts>,
}

pub struct Admission {
    state: Mutex<State>,
}

pub struct Guard {
    admission: Arc<Admission>,
    owner: Option<String>,
    phase: Phase,
}

impl Admission {
    pub fn new(limits: Limits) -> Arc<Self> {
        Arc::new(Self { state: Mutex::new(State { limits, owners: HashMap::new() }) })
    }

    pub fn counts(&self, owner: &str) -> Counts {
        self.state.lock().expect("admission").owners.get(owner).copied().unwrap_or_default()
    }

    /// Reserve one slot against pending+live for this owner.
    pub fn decide(self: &Arc<Self>, root: &str) -> Result<Guard, AdmitError> {
        let mut state = self.state.lock().expect("admission");
        if state.limits.mode == Mode::Off {
            return Ok(Guard { admission: Arc::clone(self), owner: None, phase: Phase::Pending });
        }
        if state.limits.mode != Mode::Sessions {
            return Err(AdmitError::Closed);
        }
        let (owner, _kind) = owner_of_root(root)?;
        let max_sessions = state.limits.max_sessions;
        let max_owners = state.limits.max_owners;
        let known = state.owners.contains_key(&owner);
        if !known && state.owners.len() >= max_owners {
            return Err(AdmitError::OwnersFull);
        }
        let row = state.owners.entry(owner.clone()).or_default();
        if row.pending + row.sessions >= max_sessions {
            return Err(AdmitError::SessionsFull);
        }
        row.pending += 1;
        drop(state);
        Ok(Guard { admission: Arc::clone(self), owner: Some(owner), phase: Phase::Pending })
    }

    fn release_owner(&self, owner: &str, phase: Phase) {
        if phase == Phase::Released {
            return;
        }
        let mut state = self.state.lock().expect("admission");
        let Some(row) = state.owners.get_mut(owner) else { return };
        match phase {
            Phase::Pending | Phase::Setup => row.pending = row.pending.saturating_sub(1),
            Phase::Admitted | Phase::Running => row.sessions = row.sessions.saturating_sub(1),
            Phase::Released => {}
        }
    }
}

impl Guard {
    pub fn setup(&mut self) -> Result<(), AdmitError> {
        self.step(Phase::Pending, Phase::Setup)
    }

    pub fn ok(&mut self) -> Result<(), AdmitError> {
        if self.owner.is_none() {
            self.phase = Phase::Admitted;
            return Ok(());
        }
        if self.phase != Phase::Setup {
            return Err(AdmitError::Phase);
        }
        let owner = self.owner.clone().expect("owner");
        let mut state = self.admission.state.lock().expect("admission");
        let row = state.owners.get_mut(&owner).ok_or(AdmitError::Phase)?;
        if row.pending == 0 {
            return Err(AdmitError::Phase);
        }
        row.pending -= 1;
        row.sessions += 1;
        self.phase = Phase::Admitted;
        Ok(())
    }

    pub fn run(&mut self) -> Result<(), AdmitError> {
        self.step(Phase::Admitted, Phase::Running)
    }

    pub fn cancel(&mut self) {
        self.release();
    }
    pub fn expire(&mut self) {
        self.release();
    }
    pub fn drain(&mut self) {
        self.release();
    }

    pub fn release(&mut self) {
        if let Some(owner) = self.owner.clone() {
            self.admission.release_owner(&owner, self.phase);
        }
        self.phase = Phase::Released;
    }

    fn step(&mut self, from: Phase, to: Phase) -> Result<(), AdmitError> {
        if self.owner.is_none() {
            self.phase = to;
            return Ok(());
        }
        if self.phase != from {
            return Err(AdmitError::Phase);
        }
        self.phase = to;
        Ok(())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(byte: u8) -> String {
        bs58::encode([byte; 32]).into_string()
    }

    fn root(byte: u8, kind: &str) -> String {
        let id = owner(byte);
        if kind == "open" { format!("t/{id}/~open/room") } else { format!("t/{id}/room") }
    }

    fn sessions(max: usize) -> Arc<Admission> {
        Admission::new(Limits {
            mode: Mode::Sessions,
            max_sessions: max,
            max_owners: 4096,
            owner_book: None,
            owner_book_closed: false,
        })
    }

    #[test]
    fn phase_mint_iroh_is_the_only_enforcing_phase() {
        assert_eq!(Limits::from_values(None, None, None, None), Limits::off());
        assert_eq!(
            Limits::from_values(Some("true"), Some("mint_iroh"), Some("64"), Some("4096")),
            Limits {
                mode: Mode::Sessions,
                max_sessions: 64,
                max_owners: 4096,
                owner_book: None,
                owner_book_closed: false,
            }
        );
        assert_eq!(
            Limits::from_values(Some("true"), Some("mint_iroh"), Some("64"), Some("1")).max_owners,
            1
        );
        for owners in [None, Some("0"), Some("4097"), Some("oops")] {
            assert_eq!(
                Limits::from_values(Some("true"), Some("mint_iroh"), Some("64"), owners).mode,
                Mode::FailClosed
            );
        }
        assert_eq!(Limits::from_values(Some("true"), Some("mint_iroh"), None, Some("64")).mode, Mode::FailClosed);
        assert_eq!(Limits::from_values(Some("true"), Some("mint_iroh"), Some("0"), Some("64")).mode, Mode::FailClosed);
        assert_eq!(Limits::from_values(Some("true"), None, Some("64"), Some("64")).mode, Mode::FailClosed);
        assert_eq!(Limits::from_values(Some("true"), Some("full"), Some("64"), Some("64")).mode, Mode::FailClosed);
        assert_eq!(
            Limits::from_values(Some("true"), Some("iroh_sessions"), Some("64"), Some("64")).mode,
            Mode::FailClosed
        );
        assert_eq!(Limits::from_values(Some("false"), Some("mint_iroh"), Some("64"), Some("64")), Limits::off());
        assert!(!Limits::from_values(Some("true"), Some("owner_book"), Some("64"), Some("4096")).owner_book_closed);
        assert_eq!(
            Limits::from_values(Some("true"), Some("owner_book"), Some("64"), Some("4096")).mode,
            Mode::FailClosed
        );
        let book = Limits::owner_book_from(&trial_book("64", "48", "4096"));
        assert_eq!(book.mode, Mode::OwnerBook);
        assert_eq!(book.max_sessions, 64);
        assert!(!book.owner_book_closed);
        assert_eq!(book.owner_book.unwrap().ingress_capacity, 8_000_000);
        assert!(Limits::owner_book_from(&trial_book("0", "48", "4096")).owner_book_closed);
        assert!(Limits::owner_book_from(&trial_book("65", "48", "4096")).owner_book_closed);
        assert!(Limits::owner_book_from(&trial_book("64", "48", "4097")).owner_book_closed);
        let mut broken = trial_book("64", "48", "4096");
        broken.retain(|(k, _)| *k != "MJOLNIR_RELAY_MAX_PULLS");
        assert!(Limits::owner_book_from(&broken).owner_book_closed);
        let mut rooms = trial_book("64", "48", "4096");
        for pair in &mut rooms {
            if pair.0 == "MJOLNIR_RELAY_ROOM_BREAKOUT" {
                pair.1 = "63";
            }
        }
        assert!(Limits::owner_book_from(&rooms).owner_book_closed);
        // Pull cap boundary: u32::MAX parses and starts; one more is refused.
        let top = Limits::owner_book_from(&trial_book("64", "4294967295", "4096"));
        assert_eq!(top.mode, Mode::OwnerBook);
        assert!(crate::enforce::Enforcer::start(&top).is_some());
        let over = Limits::owner_book_from(&trial_book("64", "4294967296", "4096"));
        assert!(over.owner_book_closed);
        assert_eq!(over.mode, Mode::FailClosed);
        assert!(Limits::owner_book_from(&trial_book("64", "18446744073709551615", "4096")).owner_book_closed);
        // mint_iroh does not read the pull cap.
        assert_eq!(
            Limits::from_values(Some("true"), Some("mint_iroh"), Some("64"), Some("4096")).mode,
            Mode::Sessions
        );
    }

    fn trial_book<'a>(sessions: &'a str, pulls: &'a str, owners: &'a str) -> Vec<(&'a str, &'a str)> {
        vec![
            ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
            ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
            ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
            ("MJOLNIR_RELAY_MAX_OWNERS", owners),
            ("MJOLNIR_RELAY_MAX_SESSIONS", sessions),
            ("MJOLNIR_RELAY_MAX_PULLS", pulls),
            ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
            ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
            ("MJOLNIR_RELAY_BURST_MS", "2000"),
            ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
        ]
    }

    #[test]
    fn both_roots_share_one_owner_and_another_owner_is_separate() {
        let (a, kind_a) = owner_of_root(&root(0x11, "open")).unwrap();
        let (b, kind_b) = owner_of_root(&root(0x11, "prot")).unwrap();
        assert_eq!(a, b);
        assert_eq!(kind_a, RootKind::Open);
        assert_eq!(kind_b, RootKind::Protected);
        let adm = sessions(2);
        let mut open = adm.decide(&root(0x11, "open")).unwrap();
        open.setup().unwrap();
        open.ok().unwrap();
        open.run().unwrap();
        let mut other = adm.decide(&root(0x22, "prot")).unwrap();
        other.setup().unwrap();
        assert_eq!(adm.counts(&owner(0x11)).sessions, 1);
        assert_eq!(adm.counts(&owner(0x22)).pending, 1);
        assert_eq!(adm.counts(&owner(0x11)).pending, 0);
        other.cancel();
        assert_eq!(adm.counts(&owner(0x22)).pending, 0);
        assert_eq!(adm.counts(&owner(0x11)).sessions, 1);
    }

    #[test]
    fn pending_and_live_share_the_configured_total() {
        let adm = sessions(2);
        let mut pending = adm.decide(&root(0x11, "open")).unwrap();
        pending.setup().unwrap();
        let mut live = adm.decide(&root(0x11, "prot")).unwrap();
        live.setup().unwrap();
        live.ok().unwrap();
        live.run().unwrap();
        assert_eq!(adm.decide(&root(0x11, "open")).err(), Some(AdmitError::SessionsFull));
        let row = adm.counts(&owner(0x11));
        assert_eq!(row.pending + row.sessions, 2);
        pending.cancel();
        let mut again = adm.decide(&root(0x11, "open")).unwrap();
        again.setup().unwrap();
        again.ok().unwrap();
        drop(live);
        drop(again);
        let row = adm.counts(&owner(0x11));
        assert_eq!(row.pending, 0);
        assert_eq!(row.sessions, 0);
    }

    #[test]
    fn cancel_expiry_and_drain_release_once() {
        let adm = sessions(4);
        let mut guard = adm.decide(&root(0x11, "prot")).unwrap();
        guard.setup().unwrap();
        guard.expire();
        guard.expire();
        assert_eq!(adm.counts(&owner(0x11)).pending, 0);
        let mut running = adm.decide(&root(0x11, "open")).unwrap();
        running.setup().unwrap();
        running.ok().unwrap();
        running.run().unwrap();
        running.drain();
        drop(running);
        assert_eq!(adm.counts(&owner(0x11)).sessions, 0);
    }

    #[test]
    fn bare_true_refuses_and_off_does_not_count() {
        let closed = Admission::new(Limits {
            mode: Mode::FailClosed,
            max_sessions: 64,
            max_owners: 0,
            owner_book: None,
            owner_book_closed: false,
        });
        assert_eq!(closed.decide(&root(0x11, "open")).err(), Some(AdmitError::Closed));
        let capped = Admission::new(Limits {
            mode: Mode::Sessions,
            max_sessions: 4,
            max_owners: 1,
            owner_book: None,
            owner_book_closed: false,
        });
        let mut first = capped.decide(&root(0x11, "prot")).unwrap();
        first.setup().unwrap();
        first.ok().unwrap();
        first.run().unwrap();
        assert_eq!(capped.decide(&root(0x22, "open")).err(), Some(AdmitError::OwnersFull));
        first.drain();
        assert_eq!(capped.counts(&owner(0x11)).sessions, 0);
        assert_eq!(capped.decide(&root(0x22, "open")).err(), Some(AdmitError::OwnersFull));
        let mut again = capped.decide(&root(0x11, "open")).unwrap();
        again.setup().unwrap();
        drop(again);

        let full = Admission::new(Limits {
            mode: Mode::Sessions,
            max_sessions: 1,
            max_owners: 4096,
            owner_book: None,
            owner_book_closed: false,
        });
        let mut held = Vec::new();
        for n in 0..4096u32 {
            let mut bytes = [0u8; 32];
            bytes[..4].copy_from_slice(&n.to_le_bytes());
            let id = bs58::encode(bytes).into_string();
            held.push(full.decide(&format!("t/{id}")).unwrap());
        }
        let mut extra = [0u8; 32];
        extra[4] = 1;
        let extra = bs58::encode(extra).into_string();
        assert_eq!(full.decide(&format!("t/{extra}")).err(), Some(AdmitError::OwnersFull));
        drop(held);
        assert_eq!(full.decide(&format!("t/{extra}")).err(), Some(AdmitError::OwnersFull));

        let off = Admission::new(Limits::off());
        let mut guard = off.decide("not-a-root").unwrap();
        guard.setup().unwrap();
        guard.ok().unwrap();
        guard.run().unwrap();
        assert_eq!(off.counts("not-a-root"), Counts::default());
    }
}
