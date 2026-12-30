//! Which name the issuer works on next, and when it wakes.
//!
//! A *turn* is the issuer's whole work on one name. A *round* gives every
//! runnable name at most one turn, so a name that fails cannot come back in
//! front of names that have not been tried. Everything here is a decision over
//! values: no clock, disk or network. Instants are [`At`], the time since the
//! issuer started, so a step of the wall clock moves no retry.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use crate::acme::FailKind;

/// Time since the issuer started, on a clock that only goes forward.
pub type At = Duration;

/// First certificates for requested names that may start in one [`WINDOW`].
pub const PLACES: usize = 10;
pub const WINDOW: Duration = Duration::from_secs(60 * 60);

/// The three classes of the order of work. Smaller goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Declared by the base configuration.
    Base,
    /// Requested, with a certificate of its own in the store, usable or not.
    Renewal,
    /// Requested, without one. Needs a place of the allowance.
    First,
}

/// One name with an issuer that may act, as the store and the configuration
/// describe it at the moment of a choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub class: Class,
    /// The name needs the Cloudflare token and a visible zone.
    pub dns: bool,
    /// Unix seconds. `None` sorts first: no usable certificate.
    pub expiry: Option<u64>,
    /// When the certificate enters its renewal lead. Zero when it has.
    pub due_at: At,
    /// When the wait of the attempt record ends. Zero when there is none.
    pub wait_until: At,
    /// The same instant as the record has it, in Unix seconds.
    pub permitted_unix: Option<u64>,
    /// Place in the requests file.
    pub position: usize,
    /// The hand-over that brought the name into the requests list. Zero for a
    /// base name.
    pub entered: u64,
}

/// Why a name has no turn before some instant, beyond what the disk says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// A turn failed before an attempt existed. A reload does not end this.
    Retry {
        kind: FailKind,
        until: At,
    },
    /// The operator has to change something. A hand-over later than `seen`
    /// ends it, and `until` makes the name eligible for another look.
    Zone {
        seen: u64,
        until: At,
    },
    Held {
        seen: u64,
        until: At,
    },
    Blocked {
        seen: u64,
        until: At,
    },
}

impl Block {
    /// The instant this stops the name, given the newest hand-over.
    fn until(&self, handover: u64) -> At {
        match *self {
            Self::Retry { until, .. } => until,
            Self::Zone { seen, until }
            | Self::Held { seen, until }
            | Self::Blocked { seen, until } => {
                if seen == handover {
                    until
                } else {
                    At::ZERO
                }
            }
        }
    }
}

/// The requested name of the last first-certificate attempt. It moves when an
/// attempt starts, and follows its name through every hand-over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    name: String,
    position: usize,
    /// The name left the list. The names behind it moved up to its place.
    gone: bool,
}

impl Cursor {
    pub fn at(name: &str, position: usize) -> Self {
        Self {
            name: name.to_owned(),
            position,
            gone: false,
        }
    }

    pub fn follow(&mut self, position_of: impl Fn(&str) -> Option<usize>) {
        match position_of(&self.name) {
            Some(position) => {
                self.position = position;
                self.gone = false;
            }
            None => self.gone = true,
        }
    }

    /// Where the search for the next first certificate starts.
    pub fn start(&self, requested: usize) -> usize {
        let start = self.position + usize::from(!self.gone);
        if start < requested {
            start
        } else {
            0
        }
    }
}

/// What the issuer remembers between turns. It outlives reloads and a restart
/// of the issuer's runtime, and starts empty in a new process.
#[derive(Debug, Default)]
pub struct Scheduler {
    /// Names that had a turn in this round.
    served: HashSet<String>,
    in_round: bool,
    /// The newest hand-over when the round began. A requested name that
    /// entered later was added during the round.
    round_floor: u64,
    /// Counts rounds over the life of the process.
    round: u64,
    /// Starts of first-certificate attempts inside the window.
    places: VecDeque<At>,
    blocks: HashMap<String, Block>,
    /// The token could not be read: the hand-over it was read under, and when
    /// it is read again.
    token: Option<(u64, At)>,
    /// No name has a turn before the account's wait ends.
    account: Option<At>,
    handover: u64,
}

impl Scheduler {
    /// The number of the newest configuration that was handed over.
    pub fn see_handover(&mut self, handover: u64) {
        self.handover = handover;
    }

    /// Pick the next name, or end the pass. Within a round no name is picked
    /// twice; when every runnable name had its turn the round ends and the
    /// choice is made again. `start` is where the search among the `requested`
    /// names of the file begins. The caller says with [`Self::take`] that the
    /// turn began.
    pub fn choose(
        &mut self,
        now: At,
        candidates: &[Candidate],
        start: usize,
        requested: usize,
    ) -> Option<usize> {
        self.forget(now);
        if !self.in_round {
            self.begin_round();
        }
        let found = self.pick(now, candidates, start, requested);
        if found.is_some() {
            return found;
        }
        if !self.served.is_empty() {
            self.begin_round();
            let found = self.pick(now, candidates, start, requested);
            if found.is_some() {
                return found;
            }
        }
        // Nothing is runnable: the pass ends, and its memory with it.
        self.served.clear();
        self.in_round = false;
        None
    }

    /// The name's turn of this round begins.
    pub fn take(&mut self, name: &str) {
        self.served.insert(name.to_owned());
    }

    fn begin_round(&mut self) {
        self.served.clear();
        self.in_round = true;
        self.round_floor = self.handover;
        self.round += 1;
    }

    /// A pass is going on, or was cut off.
    #[cfg(test)]
    pub fn in_a_round(&self) -> bool {
        self.in_round
    }

    pub fn round(&self) -> u64 {
        self.round
    }

    fn pick(
        &self,
        now: At,
        candidates: &[Candidate],
        start: usize,
        requested: usize,
    ) -> Option<usize> {
        let turn = |candidate: &Candidate| match candidate.class {
            Class::First => {
                // Places before `start` come after the wrap.
                let place = if candidate.position >= start {
                    candidate.position - start
                } else {
                    candidate.position + requested - start
                };
                (candidate.class, None, place)
            }
            class => (class, candidate.expiry, 0),
        };
        let waiting = || {
            candidates.iter().enumerate().filter(|(_, candidate)| {
                !self.served.contains(&candidate.name) && self.ready_at(now, candidate) <= now
            })
        };
        waiting()
            .filter(|(_, candidate)| candidate.entered <= self.round_floor)
            // `min_by_key` keeps the first of equals: the order of the list.
            .min_by_key(|(_, candidate)| turn(candidate))
            .or_else(|| {
                // Added during this round: after every name that was there,
                // in the order they arrived.
                waiting().min_by_key(|(_, candidate)| (candidate.entered, candidate.position))
            })
            .map(|(index, _)| index)
    }

    /// The instant from which nothing known now keeps this name from a turn.
    /// Only the one round rule is left out.
    pub fn ready_at(&self, now: At, candidate: &Candidate) -> At {
        let mut at = candidate.due_at.max(candidate.wait_until);
        if let Some(block) = self.blocks.get(&candidate.name) {
            at = at.max(block.until(self.handover));
        }
        if let Some((seen, until)) = self.token {
            if candidate.dns && seen == self.handover {
                at = at.max(until);
            }
        }
        if let Some(until) = self.account {
            at = at.max(until);
        }
        if candidate.class == Class::First {
            if let Some(free) = self.next_place(now) {
                at = at.max(free);
            }
        }
        at
    }

    /// The earliest future instant at which one of these names can become
    /// runnable. An instant in the past is never a reason to wake.
    pub fn wake_at(&self, now: At, candidates: &[Candidate]) -> Option<At> {
        candidates
            .iter()
            .map(|candidate| self.ready_at(now, candidate))
            .filter(|at| *at > now)
            .min()
    }

    /// Drop what is over.
    fn forget(&mut self, now: At) {
        if self.account.is_some_and(|until| until <= now) {
            self.account = None;
        }
        self.expire_places(now);
        let handover = self.handover;
        if self
            .token
            .is_some_and(|(seen, until)| seen != handover || until <= now)
        {
            self.token = None;
        }
        // The retry time of a name that left the list stays: a request that
        // is withdrawn and made again does not shorten it.
        self.blocks.retain(|_, block| block.until(handover) > now);
    }

    fn expire_places(&mut self, now: At) {
        while self
            .places
            .front()
            .is_some_and(|started| *started + WINDOW <= now)
        {
            self.places.pop_front();
        }
    }

    /// `None` when a place is free now.
    pub fn next_place(&self, now: At) -> Option<At> {
        let taken: Vec<At> = self.places(now).collect();
        (taken.len() >= PLACES).then(|| taken[taken.len() - PLACES] + WINDOW)
    }

    /// An attempt for a first certificate starts, and takes a place.
    pub fn take_place(&mut self, now: At) {
        self.expire_places(now);
        self.places.push_back(now);
    }

    /// The starts that still hold a place.
    pub fn places(&self, now: At) -> impl Iterator<Item = At> + '_ {
        self.places
            .iter()
            .copied()
            .filter(move |started| *started + WINDOW > now)
    }

    pub fn block(&mut self, name: &str, block: Block) {
        self.blocks.insert(name.to_owned(), block);
    }

    /// The block of a name that is in force now.
    pub fn blocked(&self, now: At, name: &str) -> Option<Block> {
        self.blocks
            .get(name)
            .copied()
            .filter(|block| block.until(self.handover) > now)
    }

    pub fn token_unreadable(&mut self, seen: u64, until: At) {
        self.token = Some((seen, until));
    }

    pub fn token_is_unreadable(&self, now: At) -> bool {
        self.token
            .is_some_and(|(seen, until)| seen == self.handover && until > now)
    }

    pub fn hold_account(&mut self, until: At) {
        self.account = Some(until);
    }

    pub fn release_account(&mut self) {
        self.account = None;
    }

    pub fn account_held(&self, now: At) -> Option<At> {
        self.account.filter(|until| *until > now)
    }
}
