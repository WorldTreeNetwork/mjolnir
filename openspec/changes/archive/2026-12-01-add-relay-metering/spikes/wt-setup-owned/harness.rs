//! Local model of the next WebTransport proof.
//! Not a relay, not the reviewed hook patch, not product admission.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
	Pending,
	Setup,
	Admitted,
	Running,
	Released,
}

struct Admission {
	max_sessions: usize,
	max_owners: usize,
	owners: HashMap<u64, Counts>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
	pending: usize,
	sessions: usize,
}

struct Guard {
	owner: Option<u64>,
	phase: Phase,
}

impl Admission {
	fn new(max_sessions: usize, max_owners: usize) -> Self {
		Self { max_sessions, max_owners, owners: HashMap::new() }
	}

	fn decide(&mut self, owner: u64) -> Result<Guard, &'static str> {
		let known = self.owners.contains_key(&owner);
		if !known && self.owners.len() >= self.max_owners {
			return Err("owners full");
		}
		let row = self.owners.entry(owner).or_default();
		if row.pending + row.sessions >= self.max_sessions {
			return Err("sessions full");
		}
		row.pending += 1;
		Ok(Guard { owner: Some(owner), phase: Phase::Pending })
	}

	fn release(&mut self, guard: &mut Guard) {
		if guard.phase == Phase::Released {
			return;
		}
		if let Some(owner) = guard.owner {
			if let Some(row) = self.owners.get_mut(&owner) {
				match guard.phase {
					Phase::Pending | Phase::Setup => row.pending = row.pending.saturating_sub(1),
					Phase::Admitted | Phase::Running => row.sessions = row.sessions.saturating_sub(1),
					Phase::Released => {}
				}
			}
		}
		guard.phase = Phase::Released;
	}
}

impl Guard {
	fn setup(&mut self) -> Result<(), &'static str> {
		self.step(Phase::Pending, Phase::Setup)
	}
	fn ok(&mut self, admission: &mut Admission) -> Result<(), &'static str> {
		if self.phase != Phase::Setup {
			return Err("phase");
		}
		let owner = self.owner.ok_or("phase")?;
		let row = admission.owners.get_mut(&owner).ok_or("phase")?;
		if row.pending == 0 {
			return Err("phase");
		}
		row.pending -= 1;
		row.sessions += 1;
		self.phase = Phase::Admitted;
		Ok(())
	}
	fn run(&mut self) -> Result<(), &'static str> {
		self.step(Phase::Admitted, Phase::Running)
	}
	fn step(&mut self, from: Phase, to: Phase) -> Result<(), &'static str> {
		if self.phase != from {
			return Err("phase");
		}
		self.phase = to;
		Ok(())
	}
}

/// connection.rs start, after a verified grant, before supervise.
fn setup_owned(admission: &mut Admission, owner: u64, exit_before_ok: Option<&'static str>) -> Result<Guard, &'static str> {
	let mut guard = admission.decide(owner)?;
	guard.setup()?;
	if let Some(why) = exit_before_ok {
		admission.release(&mut guard);
		return Err(why);
	}
	guard.ok(admission)?;
	guard.run()?;
	Ok(guard)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Row {
	held: u64,
	released: u64,
	settled: u64,
	debt: u64,
}

/// Process-owned book. An observer handle does not own it.
struct Books {
	cap: u64,
	residue: u64,
	rows: HashMap<u64, Row>,
}

struct Observer {
	live: bool,
}

impl Books {
	fn new(cap: u64) -> Self {
		Self { cap, residue: cap, rows: HashMap::new() }
	}

	fn residue_of(&self, _account: u64) -> u64 {
		self.residue
	}

	fn reserve(&mut self, account: u64, len: u64) -> Result<(), &'static str> {
		if len > self.residue {
			return Err("cap");
		}
		self.residue -= len;
		self.rows.entry(account).or_default().held += len;
		Ok(())
	}

	fn release_unwritten(&mut self, account: u64, len: u64) {
		let row = self.rows.entry(account).or_default();
		row.held -= len;
		row.released += len;
		self.residue = self.cap.min(self.residue.saturating_add(len));
	}

	fn settle(&mut self, account: u64, len: u64) {
		let row = self.rows.entry(account).or_default();
		row.held -= len;
		row.settled += len;
	}

	/// Writer drop after the stream took `len`. Rate credit stays spent. Debt is recorded apart from it.
	fn park_unresolved(&mut self, account: u64, len: u64) {
		let row = self.rows.entry(account).or_default();
		row.held -= len;
		row.debt += len;
	}

	fn refill(&mut self, _account: u64, credit: u64) {
		self.residue = self.cap.min(self.residue.saturating_add(credit));
	}
}

impl Drop for Observer {
	fn drop(&mut self) {
		self.live = false;
	}
}

fn main() {
	let mut admission = Admission::new(1, 8);
	let mut live = setup_owned(&mut admission, 1, None).expect("owner 1");
	assert_eq!(admission.owners[&1], Counts { pending: 0, sessions: 1 });
	assert_eq!(setup_owned(&mut admission, 1, None).err(), Some("sessions full"));
	let mut other = setup_owned(&mut admission, 2, None).expect("owner 2");
	assert_eq!(admission.owners[&2].sessions, 1);

	assert_eq!(setup_owned(&mut admission, 3, Some("pending cancel")).err(), Some("pending cancel"));
	assert_eq!(admission.owners[&3], Counts { pending: 0, sessions: 0 });
	assert!(admission.owners.contains_key(&3), "the owner row stays");

	assert_eq!(setup_owned(&mut admission, 3, Some("handshake timeout")).err(), Some("handshake timeout"));
	assert_eq!(admission.owners[&3].pending, 0);
	assert_eq!(setup_owned(&mut admission, 3, Some("preparing")).err(), Some("preparing"));
	assert_eq!(setup_owned(&mut admission, 3, Some("ok failed")).err(), Some("ok failed"));
	assert_eq!(admission.owners[&3].sessions, 0);

	admission.release(&mut live);
	assert_eq!(admission.owners[&1].sessions, 0);
	admission.release(&mut live);
	assert_eq!(admission.owners[&1].sessions, 0, "second release is a no-op");
	assert_eq!(admission.owners[&2].sessions, 1, "run close does not touch the other owner");
	admission.release(&mut other);

	let mut books = Books::new(40);
	books.reserve(7, 40).unwrap();
	books.release_unwritten(7, 28);
	books.park_unresolved(7, 12);
	assert_eq!(books.rows[&7].debt, 12);
	assert_eq!(books.residue_of(7), 28, "debt stays outstanding and the unwritten tail is credit again");
	let observer = Observer { live: true };
	drop(observer);
	assert_eq!(books.rows[&7].debt, 12, "observer drop does not erase the outstanding book");
	assert_eq!(books.residue_of(7), 28, "observer drop does not grant a fresh burst");
	books.refill(7, 12);
	assert_eq!(books.residue_of(7), 40, "normal refill restores rate credit");
	assert_eq!(books.rows[&7].debt, 12, "refill does not settle debt");
	books.reserve(7, 40).unwrap();

	let mut fan = Books::new(32);
	fan.reserve(7, 16).unwrap();
	fan.settle(7, 16);
	fan.reserve(7, 16).unwrap();
	fan.settle(7, 16);
	assert_eq!(fan.rows[&7].settled, 32);
	assert_eq!(fan.residue, 0, "two delivered reserves spent the burst");
	fan.refill(7, 32);
	assert_eq!(fan.residue, 32, "refill restores it without erasing settled bytes");

	println!("wt-setup-owned model=asserted");
	println!("session: reserve-before-ok pending-cancel handshake-timeout preparing ok-fail run-close-once two-owner");
	println!("debt: outstanding recorded separately; refill restores rate credit; not a permanent burst shrink");
	println!("not_run: real webtransport relay, mixed iroh, one group two readers, delegated datagram, fetch");
	println!("not a meter");
}
