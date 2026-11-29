//! Iroh session admission for the `mint_iroh` phase.
//!
//! Operator flags, same strings as the mint server:
//! - `MJOLNIR_RELAY_LIMITS` unset or not exactly `true`: off. Sessions are not counted.
//! - `true` and `MJOLNIR_RELAY_LIMITS_PHASE=mint_iroh`: mint limits and this session cap.
//!   Pending handshakes and live sessions share `MJOLNIR_RELAY_MAX_SESSIONS`.
//! - `true` with any other phase, including `full` or `iroh_sessions`: fail closed.
//!
//! WebTransport, payload, and pulls are not enforced here. There is no separate
//! pending budget. The handshake timeout already bounds how long a setup sits
//! in the pending count. That count is part of the tenant session total.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::canonical_owner;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    FailClosed,
    Sessions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub mode: Mode,
    pub max_sessions: usize,
    /// Configured owner rows. `1..=4096` when sessions are enforced. Rows are
    /// retained until process restart. A full map refuses a new owner.
    pub max_owners: usize,
}

impl Limits {
    pub fn off() -> Self {
        Self { mode: Mode::Off, max_sessions: 0, max_owners: 0 }
    }

    pub fn from_values(
        limits: Option<&str>,
        phase: Option<&str>,
        max_sessions: Option<&str>,
        max_owners: Option<&str>,
    ) -> Self {
        match limits {
            Some("true") if phase == Some("mint_iroh") => match (positive(max_sessions), owner_cap(max_owners)) {
                (Some(max_sessions), Some(max_owners)) => Self { mode: Mode::Sessions, max_sessions, max_owners },
                _ => Self { mode: Mode::FailClosed, max_sessions: 0, max_owners: 0 },
            },
            Some("true") => Self { mode: Mode::FailClosed, max_sessions: 0, max_owners: 0 },
            _ => Self::off(),
        }
    }

    pub fn from_env() -> Self {
        Self::from_values(
            std::env::var("MJOLNIR_RELAY_LIMITS").ok().as_deref(),
            std::env::var("MJOLNIR_RELAY_LIMITS_PHASE").ok().as_deref(),
            std::env::var("MJOLNIR_RELAY_MAX_SESSIONS").ok().as_deref(),
            std::env::var("MJOLNIR_RELAY_MAX_OWNERS").ok().as_deref(),
        )
    }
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
        if state.limits.mode == Mode::FailClosed {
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
        Admission::new(Limits { mode: Mode::Sessions, max_sessions: max, max_owners: 4096 })
    }

    #[test]
    fn phase_mint_iroh_is_the_only_enforcing_phase() {
        assert_eq!(Limits::from_values(None, None, None, None), Limits::off());
        assert_eq!(
            Limits::from_values(Some("true"), Some("mint_iroh"), Some("64"), Some("4096")),
            Limits { mode: Mode::Sessions, max_sessions: 64, max_owners: 4096 }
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
        let closed = Admission::new(Limits { mode: Mode::FailClosed, max_sessions: 64, max_owners: 0 });
        assert_eq!(closed.decide(&root(0x11, "open")).err(), Some(AdmitError::Closed));
        let capped = Admission::new(Limits { mode: Mode::Sessions, max_sessions: 4, max_owners: 1 });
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

        let full = Admission::new(Limits { mode: Mode::Sessions, max_sessions: 1, max_owners: 4096 });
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
