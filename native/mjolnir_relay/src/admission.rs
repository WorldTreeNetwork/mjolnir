//! Local Iroh session admission. Not installed on the accept path.
//!
//! `MJOLNIR_RELAY_LIMITS` unset is off. `phase=mint_iroh` is the mint phase and
//! does not enable this guard. Bare `LIMITS=true` fails closed. `phase=iroh_sessions`
//! caps pending reserves and admitted sessions per owner. It does not meter
//! WebTransport, payload, or pulls.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::canonical_owner;

const MAX_SESSIONS: usize = 64;
const MAX_PENDING: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    FailClosed,
    Sessions,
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
    PendingFull,
    SessionsFull,
    Phase,
}

pub fn mode_from_env(limits: Option<&str>, phase: Option<&str>) -> Mode {
    match limits {
        Some("true") => match phase {
            Some("mint_iroh") => Mode::Off,
            Some("iroh_sessions") => Mode::Sessions,
            _ => Mode::FailClosed,
        },
        _ => Mode::Off,
    }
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
    match parts.next() {
        Some("~open") if parts.next().is_some() && parts.next().is_none() => {
            Ok((owner.to_string(), RootKind::Open))
        }
        Some(seg) if seg != "~open" && parts.next().is_none() => {
            Ok((owner.to_string(), RootKind::Protected))
        }
        _ => Err(AdmitError::BadRoot),
    }
}

#[derive(Default)]
struct Counts {
    pending: usize,
    sessions: usize,
}

struct State {
    mode: Mode,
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
    pub fn new(mode: Mode) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                mode,
                owners: HashMap::new(),
            }),
        })
    }

    /// Decide. Reserves one pending slot for this owner, or returns a no-op guard when off.
    pub fn decide(self: &Arc<Self>, root: &str) -> Result<Guard, AdmitError> {
        let mut state = self.state.lock().expect("admission");
        if state.mode == Mode::Off {
            return Ok(Guard {
                admission: Arc::clone(self),
                owner: None,
                phase: Phase::Pending,
            });
        }
        if state.mode == Mode::FailClosed {
            return Err(AdmitError::Closed);
        }
        let (owner, _kind) = owner_of_root(root)?;
        let row = state.owners.entry(owner.clone()).or_default();
        if row.pending >= MAX_PENDING || row.pending + row.sessions >= MAX_SESSIONS {
            return Err(AdmitError::PendingFull);
        }
        row.pending += 1;
        drop(state);
        Ok(Guard {
            admission: Arc::clone(self),
            owner: Some(owner),
            phase: Phase::Pending,
        })
    }

    fn release_owner(&self, owner: &str, phase: Phase) {
        if phase == Phase::Released {
            return;
        }
        let mut state = self.state.lock().expect("admission");
        let Some(row) = state.owners.get_mut(owner) else {
            return;
        };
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
        if row.sessions >= MAX_SESSIONS || row.pending == 0 {
            return Err(AdmitError::SessionsFull);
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

    fn owner() -> String {
        // 32 bytes, canonical base58, from the relay tests' shape: use a known id via encode
        bs58::encode([0x11u8; 32]).into_string()
    }

    fn root(kind: &str) -> String {
        let id = owner();
        if kind == "open" {
            format!("t/{id}/~open/room")
        } else {
            format!("t/{id}/room")
        }
    }

    #[test]
    fn phase_names_do_not_install_each_other() {
        assert_eq!(mode_from_env(None, None), Mode::Off);
        assert_eq!(
            mode_from_env(Some("false"), Some("iroh_sessions")),
            Mode::Off
        );
        assert_eq!(mode_from_env(Some("true"), Some("mint_iroh")), Mode::Off);
        assert_eq!(mode_from_env(Some("true"), None), Mode::FailClosed);
        assert_eq!(mode_from_env(Some("true"), Some("full")), Mode::FailClosed);
        assert_eq!(
            mode_from_env(Some("true"), Some("iroh_sessions")),
            Mode::Sessions
        );
    }

    #[test]
    fn both_root_kinds_share_one_owner() {
        let (a, ka) = owner_of_root(&root("open")).unwrap();
        let (b, kb) = owner_of_root(&root("prot")).unwrap();
        assert_eq!(a, b);
        assert_eq!(ka, RootKind::Open);
        assert_eq!(kb, RootKind::Protected);
        assert!(owner_of_root("t/not-an-owner/room").is_err());
    }

    #[test]
    fn lifetime_reserves_once_and_drop_releases_once() {
        let adm = Admission::new(Mode::Sessions);
        let mut guard = adm.decide(&root("open")).unwrap();
        assert_eq!(adm.state.lock().unwrap().owners[&owner()].pending, 1);
        guard.setup().unwrap();
        guard.ok().unwrap();
        assert_eq!(adm.state.lock().unwrap().owners[&owner()].pending, 0);
        assert_eq!(adm.state.lock().unwrap().owners[&owner()].sessions, 1);
        guard.run().unwrap();
        guard.release();
        guard.release();
        let row = &adm.state.lock().unwrap().owners[&owner()];
        assert_eq!(row.sessions, 0);
        assert_eq!(row.pending, 0);
    }

    #[test]
    fn cancel_expiry_and_drain_release_before_ok() {
        let adm = Admission::new(Mode::Sessions);
        let mut pending = adm.decide(&root("prot")).unwrap();
        pending.cancel();
        assert_eq!(adm.state.lock().unwrap().owners[&owner()].pending, 0);
        let mut mid = adm.decide(&root("open")).unwrap();
        mid.setup().unwrap();
        mid.expire();
        assert_eq!(adm.state.lock().unwrap().owners[&owner()].pending, 0);
        let mut running = adm.decide(&root("prot")).unwrap();
        running.setup().unwrap();
        running.ok().unwrap();
        running.run().unwrap();
        running.drain();
        drop(running);
        assert_eq!(adm.state.lock().unwrap().owners[&owner()].sessions, 0);
    }

    #[test]
    fn pending_cap_and_other_owner() {
        let adm = Admission::new(Mode::Sessions);
        let mut held = Vec::new();
        for _ in 0..MAX_PENDING {
            held.push(adm.decide(&root("open")).unwrap());
        }
        assert_eq!(
            adm.decide(&root("open")).err(),
            Some(AdmitError::PendingFull)
        );
        let other = bs58::encode([0x22u8; 32]).into_string();
        let other_root = format!("t/{other}/room");
        let mut theirs = adm.decide(&other_root).unwrap();
        theirs.setup().unwrap();
        theirs.ok().unwrap();
        assert_eq!(adm.state.lock().unwrap().owners[&other].sessions, 1);
        assert_eq!(
            adm.state.lock().unwrap().owners[&owner()].pending,
            MAX_PENDING
        );
    }

    #[test]
    fn bare_true_refuses_and_off_does_not_count() {
        let closed = Admission::new(Mode::FailClosed);
        assert_eq!(closed.decide(&root("open")).err(), Some(AdmitError::Closed));
        let off = Admission::new(Mode::Off);
        let mut guard = off.decide("not-a-root").unwrap();
        guard.setup().unwrap();
        guard.ok().unwrap();
        guard.run().unwrap();
        assert!(off.state.lock().unwrap().owners.is_empty());
    }
}
