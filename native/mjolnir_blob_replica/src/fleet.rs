// SPDX-License-Identifier: AGPL-3.0-or-later

//! Places, counts and repairs copies. One operation and one window at a time.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::os::unix::fs::FileExt;

use mjolnir_blob_sink::SinkError;
use mjolnir_blob_transfer::{
    decode_range, wire_upper_bound, GroupSink, Interval, Pin, Poll, Provider, Scheduler,
    SinkReject, WireBudget, GROUP, MAX_INTERVAL,
};

use crate::error::{at, Error};
use crate::node::{Node, Receipt, State};
use crate::policy::{Authority, Kind, MemberId, ObjectRule};
use crate::step::{step, Step};

#[derive(Debug, Clone, Copy)]
pub struct FleetLimits {
    /// Bytes fetched and verified at once. A multiple of 16 KiB, up to 16 MiB.
    pub window_bytes: u64,
    /// Members tried for one window.
    pub attempts_per_window: u32,
    /// Payload and proof bytes one `reconcile` may read from other members,
    /// including failed attempts.
    pub wire_bytes: u64,
}

impl Default for FleetLimits {
    fn default() -> Self {
        Self {
            window_bytes: 1 << 20,
            attempts_per_window: 4,
            wire_bytes: 2 << 30,
        }
    }
}

/// Why a source gave no body.
#[derive(Debug, thiserror::Error)]
#[error("source failed: {0}")]
pub struct SourceError(pub String);

/// A supplier outside the fleet, such as the canonical store.
///
/// It returns raw `bao-g16-v1` bytes. The fleet decodes them itself, so a
/// source is trusted for availability only. Every call and read must have a
/// deadline, because nothing here can interrupt one.
pub trait Source {
    fn id(&self) -> MemberId;
    fn proof_body<'a>(&'a self, pin: &Pin, at: Interval)
        -> Result<Box<dyn Read + 'a>, SourceError>;
}

/// What kind of nodes produced a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Evidence {
    /// Directories opened by this process. Their domains are labels. It is not
    /// evidence about separate Edgebox Pi hosts, disks or power supplies.
    SimulatedDirectories,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    pub required: u32,
    /// Domains with at least one receipt from an approved, current node.
    pub domains: BTreeSet<String>,
    pub receipts: Vec<Receipt>,
    /// Filesystem devices behind those receipts. Fewer than `domains` means
    /// some labels share a disk.
    pub devices: usize,
    pub evidence: Evidence,
}

impl Coverage {
    pub fn satisfied(&self) -> bool {
        self.domains.len() as u64 >= u64::from(self.required)
    }
}

/// A node that could not take part or could not be filled.
#[derive(Debug)]
pub struct Failure {
    pub node: MemberId,
    pub error: Error,
}

/// A member that failed windows, and how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadSource {
    pub member: MemberId,
    pub windows: u32,
}

#[derive(Debug)]
#[must_use = "check coverage.satisfied()"]
pub struct Outcome {
    pub coverage: Coverage,
    /// Receipts issued by this call.
    pub stored: Vec<Receipt>,
    pub failures: Vec<Failure>,
    pub bad_sources: Vec<BadSource>,
    /// Bytes read from other members, good or bad.
    pub wire_bytes: u64,
}

pub struct Fleet<'a> {
    authority: &'a dyn Authority,
    /// Seconds on a monotonic clock.
    clock: &'a dyn Fn() -> u64,
    limits: FleetLimits,
    nodes: Vec<Node>,
    sources: Vec<Box<dyn Source + 'a>>,
}

struct Op {
    epoch: u64,
    budget: WireBudget,
    strikes: BTreeMap<MemberId, u32>,
    stored: Vec<Receipt>,
}

/// The two ways a delivery can fail: the sender's bytes or our own disk.
enum Delivery {
    Bad,
    Local(Error),
}

#[derive(Clone, Copy)]
enum Upstream {
    Node(usize),
    Source(usize),
}

impl<'a> Fleet<'a> {
    pub fn new(
        authority: &'a dyn Authority,
        clock: &'a dyn Fn() -> u64,
        limits: FleetLimits,
    ) -> Result<Self, Error> {
        let window = limits.window_bytes;
        if !(GROUP..=MAX_INTERVAL).contains(&window)
            || !window.is_multiple_of(GROUP)
            || limits.attempts_per_window == 0
        {
            return Err(Error::Invalid("fleet limits"));
        }
        Ok(Self {
            authority,
            clock,
            limits,
            nodes: Vec::new(),
            sources: Vec::new(),
        })
    }

    /// Connect a node. It takes no part until it renews, which every fleet
    /// operation does first.
    pub fn attach(&mut self, node: Node) -> Result<(), Error> {
        self.vacant(node.id())?;
        self.nodes.push(node);
        Ok(())
    }

    /// Disconnect a node and return it with everything it stores.
    pub fn detach(&mut self, id: MemberId) -> Option<Node> {
        let i = self.nodes.iter().position(|n| n.id() == id)?;
        Some(self.nodes.swap_remove(i))
    }

    pub fn add_source(&mut self, source: Box<dyn Source + 'a>) -> Result<(), Error> {
        self.vacant(source.id())?;
        self.sources.push(source);
        Ok(())
    }

    fn vacant(&self, id: MemberId) -> Result<(), Error> {
        let taken =
            self.nodes.iter().any(|n| n.id() == id) || self.sources.iter().any(|s| s.id() == id);
        if taken {
            Err(Error::Invalid("member is already attached"))
        } else {
            Ok(())
        }
    }

    pub fn node(&self, id: MemberId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id() == id)
    }

    /// Apply current policy on every attached node. Returns those that failed.
    pub fn renew(&self) -> Vec<Failure> {
        let mut failures = Vec::new();
        for node in &self.nodes {
            if let Err(error) = node.renew(self.authority, (self.clock)()) {
                failures.push(Failure {
                    node: node.id(),
                    error,
                });
            }
        }
        failures
    }

    /// Renew, then count receipts. Reads no object bytes, so a copy that went
    /// bad since its last check still counts. Scrub finds those.
    pub fn status(&self, root: &[u8; 32]) -> Result<Coverage, Error> {
        self.renew();
        let epoch = self.authority.epoch()?;
        let (pin, copies) = self.live(root)?;
        let coverage = self.coverage(&pin, copies, epoch)?;
        // Counts from two policies do not add up to one answer.
        if self.authority.epoch()? != epoch {
            return Err(Error::PolicyChanged);
        }
        Ok(coverage)
    }

    fn live(&self, root: &[u8; 32]) -> Result<(Pin, u32), Error> {
        match self.authority.object(root)? {
            ObjectRule::Live { len, copies } => Ok((Pin { root: *root, len }, copies)),
            ObjectRule::Deleted => Err(Error::Deleted),
            ObjectRule::Unknown => Err(Error::NotPinned),
        }
    }

    fn coverage(&self, pin: &Pin, required: u32, epoch: u64) -> Result<Coverage, Error> {
        let mut domains = BTreeSet::new();
        let mut devices = BTreeSet::new();
        let mut receipts = Vec::new();
        for node in &self.nodes {
            let Some(domain) = self.eligible(node, epoch)? else {
                continue;
            };
            if let Some(receipt) = node.receipt(&pin.root)? {
                if receipt.len == pin.len {
                    domains.insert(domain);
                    devices.insert(node.device()?);
                    receipts.push(receipt);
                }
            }
        }
        Ok(Coverage {
            required,
            domains,
            receipts,
            devices: devices.len(),
            evidence: Evidence::SimulatedDirectories,
        })
    }

    /// The domain of a node that is approved and obeys exactly this epoch.
    fn eligible(&self, node: &Node, epoch: u64) -> Result<Option<String>, Error> {
        if node.epoch()? != epoch {
            return Ok(None);
        }
        match node.approved(self.authority) {
            Ok(m) => Ok(Some(m.domain)),
            Err(Error::Revoked | Error::NotApproved) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Repair damaged copies and add missing ones until the pin is satisfied
    /// or nothing more can be done. Safe to repeat. Finished windows survive a
    /// failure, a policy change and a restart.
    pub fn reconcile(&self, root: &[u8; 32]) -> Result<Outcome, Error> {
        let mut op = Op {
            epoch: 0,
            budget: WireBudget::new(self.limits.wire_bytes),
            strikes: BTreeMap::new(),
            stored: Vec::new(),
        };
        for _ in 0..8 {
            match self.attempt(root, &mut op) {
                Err(Error::PolicyChanged) => {}
                Err(e) => return Err(e),
                Ok((coverage, failures)) => {
                    return Ok(Outcome {
                        coverage,
                        stored: op.stored,
                        failures,
                        bad_sources: op
                            .strikes
                            .into_iter()
                            .map(|(member, windows)| BadSource { member, windows })
                            .collect(),
                        wire_bytes: op.budget.charged(),
                    })
                }
            }
        }
        Err(Error::PolicyChanged)
    }

    fn attempt(&self, root: &[u8; 32], op: &mut Op) -> Result<(Coverage, Vec<Failure>), Error> {
        let mut failures = self.renew();
        op.epoch = self.authority.epoch()?;
        let (pin, copies) = self.live(root)?;
        let mut tried: BTreeSet<MemberId> = failures.iter().map(|f| f.node).collect();
        loop {
            let coverage = self.coverage(&pin, copies, op.epoch)?;
            let Some(node) = self.candidate(&pin, &coverage, &tried, op.epoch)? else {
                if coverage.satisfied() {
                    for node in &self.nodes {
                        if !tried.contains(&node.id()) {
                            node.abandon(root)?;
                        }
                    }
                }
                self.checkpoint(op)?;
                return Ok((coverage, failures));
            };
            tried.insert(node.id());
            match self.restore(node, &pin, op) {
                Ok(receipt) => op.stored.push(receipt),
                Err(e @ (Error::PolicyChanged | Error::Authority(_))) => return Err(e),
                Err(error) => failures.push(Failure {
                    node: node.id(),
                    error,
                }),
            }
        }
    }

    /// The next node to work on: a damaged copy anywhere, else one node in an
    /// uncovered domain, unfinished fills first, then the most free quota.
    fn candidate(
        &self,
        pin: &Pin,
        coverage: &Coverage,
        tried: &BTreeSet<MemberId>,
        epoch: u64,
    ) -> Result<Option<&Node>, Error> {
        let mut best = None;
        for node in &self.nodes {
            if tried.contains(&node.id()) {
                continue;
            }
            let Some(domain) = self.eligible(node, epoch)? else {
                continue;
            };
            let state = node.row(&pin.root)?.map(|r| r.state);
            let wanted = !coverage.satisfied() && !coverage.domains.contains(&domain);
            let rank = match state {
                Some(State::Damaged) => 0,
                Some(State::Filling) if wanted => 1,
                None if wanted => 2,
                _ => continue,
            };
            let usage = node.usage()?;
            let free = usage.quota.saturating_sub(usage.charged);
            let key = (rank, std::cmp::Reverse(free), node.id());
            if best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, node));
            }
        }
        Ok(best.map(|(_, node)| node))
    }

    fn restore(&self, node: &Node, pin: &Pin, op: &mut Op) -> Result<Receipt, Error> {
        node.begin(self.authority, pin, op.epoch)?;
        if node.row(&pin.root)?.map(|r| r.state) == Some(State::Damaged) {
            if let Some(receipt) = self.heal(node, pin, op)? {
                return Ok(receipt);
            }
        }
        self.fill(node, pin, op)
    }

    fn fill(&self, node: &Node, pin: &Pin, op: &mut Op) -> Result<Receipt, Error> {
        if let Some(sink) = node.sink(*pin, self.limits.window_bytes)? {
            let mut cursor = 0;
            while cursor < pin.len {
                let page = sink.missing(cursor, pin.len, 1)?;
                let Some(gap) = page.extents.first() else {
                    break;
                };
                let at = Interval {
                    start: gap.start,
                    end: gap
                        .end
                        .min(gap.start.saturating_add(self.limits.window_bytes)),
                };
                self.fetch(node, pin, at, op, |body| {
                    match sink.receive(at.start, at.end, body) {
                        Ok(_) => Ok(()),
                        Err(SinkError::Decode(_) | SinkError::Coverage { .. }) => {
                            Err(Delivery::Bad)
                        }
                        Err(e) => Err(Delivery::Local(e.into())),
                    }
                })?;
                step(Step::WindowStored);
                cursor = at.end;
            }
            self.checkpoint(op)?;
            sink.publish()?;
            step(Step::Published);
        }
        self.checkpoint(op)?;
        node.seal(pin, op.epoch)
    }

    /// Overwrite only the windows that no longer prove themselves. Every write
    /// is verified data at its own offset, so an interruption cannot make the
    /// copy worse, and no second copy's worth of space is needed.
    ///
    /// `None` when the object file is gone.
    fn heal(&self, node: &Node, pin: &Pin, op: &mut Op) -> Result<Option<Receipt>, Error> {
        self.checkpoint(op)?;
        let Some(file) = node.open_damaged(pin)? else {
            return Ok(None);
        };
        // Good data with a bad index needs no bytes from anyone.
        match node.seal(pin, op.epoch) {
            Ok(receipt) => return Ok(Some(receipt)),
            // An unreadable sector also lands here. Overwriting may remap it.
            Err(Error::Damaged) => {}
            Err(e) => return Err(e),
        }
        let mut window = Buffer::default();
        let mut start = 0;
        while start < pin.len {
            let span = Interval {
                start,
                end: pin.len.min(start.saturating_add(self.limits.window_bytes)),
            };
            start = span.end;
            let proven = match node.window(pin, span) {
                Ok(body) => body.is_some(),
                // No index: nothing local can be proven window by window.
                Err(Error::Io(..) | Error::UnsafeFile) => false,
                Err(e) => return Err(e),
            };
            if proven {
                self.checkpoint(op)?;
                continue;
            }
            self.fetch(node, pin, span, op, |body| {
                window.0.clear();
                decode_range(pin, span.start, span.end, body, &mut window)
                    .map_err(|_| Delivery::Bad)?;
                if window.0.len() as u64 != span.len() {
                    return Err(Delivery::Bad);
                }
                file.write_all_at(&window.0, span.start)
                    .map_err(|e| Delivery::Local(at("repair object")(e)))
            })?;
            step(Step::WindowHealed);
        }
        drop(file);
        self.checkpoint(op)?;
        node.seal(pin, op.epoch).map(Some)
    }

    fn checkpoint(&self, op: &Op) -> Result<(), Error> {
        if self.authority.epoch()? == op.epoch {
            Ok(())
        } else {
            Err(Error::PolicyChanged)
        }
    }

    /// Get one window from any approved member. Membership, revocation and the
    /// epoch are read again for every window.
    fn fetch(
        &self,
        target: &Node,
        pin: &Pin,
        at: Interval,
        op: &mut Op,
        mut deliver: impl FnMut(&mut dyn Read) -> Result<(), Delivery>,
    ) -> Result<(), Error> {
        target.extend(self.authority, op.epoch, (self.clock)())?;
        let (upstreams, providers) = self.upstreams(target, pin, op)?;
        // One byte more than a valid body: the decoder probes for a tail.
        let most = wire_upper_bound(pin.len, at.start, at.end)?.saturating_add(1);
        let mut schedule = Scheduler::new(vec![at], self.limits.attempts_per_window);
        while let Poll::Assign(job) = schedule.poll(&providers) {
            let upstream = upstreams[job.provider as usize];
            let hold = op.budget.reserve(most).map_err(Error::Budget)?;
            let mut held = Vec::new();
            let opened: Result<Box<dyn Read + '_>, ()> = match upstream {
                Upstream::Node(i) => {
                    let node = &self.nodes[i];
                    let now = (self.clock)();
                    node.extend(self.authority, op.epoch, now)
                        .and_then(|()| node.salvage_body(pin, at, now))
                        .map(|body| {
                            held = body;
                            Box::new(held.as_slice()) as Box<dyn Read>
                        })
                        .map_err(|_| ())
                }
                Upstream::Source(i) => self.sources[i].proof_body(pin, at).map_err(|_| ()),
            };
            let (read, result) = match opened {
                Err(()) => (0, Err(Delivery::Bad)),
                Ok(body) => {
                    let mut body = Counted {
                        inner: body,
                        left: most,
                    };
                    let result = deliver(&mut body);
                    (most - body.left, result)
                }
            };
            op.budget.commit(hold, read).map_err(Error::Budget)?;
            match result {
                Ok(()) => {
                    schedule.succeed(&job);
                    return Ok(());
                }
                Err(Delivery::Local(e)) => return Err(e),
                Err(Delivery::Bad) => {
                    // The source may have stalled across a policy change.
                    self.checkpoint(op)?;
                    let id = match upstream {
                        Upstream::Node(i) => self.nodes[i].id(),
                        Upstream::Source(i) => self.sources[i].id(),
                    };
                    *op.strikes.entry(id).or_default() += 1;
                    schedule.corrupt(&job);
                }
            }
        }
        Err(Error::Unavailable(at))
    }

    /// Approved suppliers in the order to try them: fewest failures in this
    /// operation, then held copies, external sources and damaged copies.
    fn upstreams(
        &self,
        target: &Node,
        pin: &Pin,
        op: &Op,
    ) -> Result<(Vec<Upstream>, Vec<Provider>), Error> {
        let mut found = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if node.id() == target.id() {
                continue;
            }
            let rank = match node.row(&pin.root)?.map(|r| r.state) {
                Some(State::Held) => 0,
                Some(State::Damaged) => 2,
                _ => continue,
            };
            if let Some(domain) = self.eligible(node, op.epoch)? {
                found.push((rank, node.id(), domain, Upstream::Node(i)));
            }
        }
        for (i, source) in self.sources.iter().enumerate() {
            match self.authority.member(source.id())? {
                Some(m) if m.kind == Kind::Source && !m.revoked => {
                    found.push((1, source.id(), m.domain, Upstream::Source(i)));
                }
                _ => {}
            }
        }
        found.sort_by_key(|(rank, id, ..)| (op.strikes.get(id).copied().unwrap_or(0), *rank, *id));
        Ok(found
            .into_iter()
            .enumerate()
            .map(|(i, (_, _, domain, upstream))| {
                (
                    upstream,
                    Provider {
                        id: i as u64,
                        domain,
                    },
                )
            })
            .unzip())
    }
}

/// Counts what was read and refuses to pass the reservation.
struct Counted<'a> {
    inner: Box<dyn Read + 'a>,
    left: u64,
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let room = usize::try_from(self.left).unwrap_or(usize::MAX);
        let take = buf.len().min(room);
        let n = self.inner.read(&mut buf[..take])?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| io::Error::other("reader returned too much"))?;
        Ok(n)
    }
}

#[derive(Default)]
struct Buffer(Vec<u8>);

impl GroupSink for Buffer {
    fn write_group(&mut self, _: u64, group: &[u8]) -> Result<(), SinkReject> {
        self.0.try_reserve(group.len()).map_err(|_| SinkReject)?;
        self.0.extend_from_slice(group);
        Ok(())
    }
}
