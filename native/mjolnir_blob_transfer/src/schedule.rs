//! Missing-extent scheduler.
//!
//! Assigns each gap to one provider at a time. A corrupt delivery penalizes
//! that provider for that gap and puts the gap back. Attempts are capped.
//! Two providers that share a failure domain still count once when the
//! caller asks which domains finished a complete cover.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use crate::plan::Interval;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    pub id: u64,
    /// Equal domains are one failure domain for coverage accounting.
    pub domain: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub provider: u64,
    pub domain: String,
    pub interval: Interval,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// One missing interval is now in flight.
    Assign(Assignment),
    /// Every missing interval is in flight or none remain, and work is out.
    Pending,
    /// No gaps left and nothing is in flight.
    Complete,
    /// Gaps remain and no provider can take them.
    Blocked,
}

#[derive(Debug)]
struct Inflight {
    provider: u64,
    domain: String,
    interval: Interval,
}

/// Schedules gaps. `max_attempts` counts corrupt failures of one interval
/// across providers. Only verified deliveries count toward completion.
pub struct Scheduler {
    missing: Vec<Interval>,
    inflight: Vec<Inflight>,
    /// Providers that already returned a corrupt body for this interval.
    penalized: BTreeMap<(u64, u64), BTreeSet<u64>>,
    attempts: BTreeMap<(u64, u64), u32>,
    // Each window is delivered exactly once. No need for a per-window log.
    first_domain: Option<String>,
    mixed: bool,
    invalid: bool,
    max_attempts: u32,
}

impl Scheduler {
    pub fn new(missing: Vec<Interval>, max_attempts: u32) -> Self {
        let invalid = missing.iter().any(|r| r.start > r.end);
        let missing = normalize_nonempty(missing);
        Self {
            missing,
            inflight: Vec::new(),
            penalized: BTreeMap::new(),
            attempts: BTreeMap::new(),
            first_domain: None,
            mixed: false,
            invalid,
            max_attempts: max_attempts.max(1),
        }
    }

    pub fn missing(&self) -> &[Interval] {
        &self.missing
    }

    /// Domains that verified every original gap. Equal domain names count
    /// once. An empty schedule is covered only for `required == 0`.
    pub fn full_domains(&self) -> usize {
        if !self.missing.is_empty() || !self.inflight.is_empty() {
            return 0;
        }
        usize::from(!self.invalid && !self.mixed && self.first_domain.is_some())
    }

    pub fn covered_by_domains(&self, required: usize) -> bool {
        self.full_domains() >= required
    }

    pub fn poll(&mut self, providers: &[Provider]) -> Poll {
        if self.invalid {
            return Poll::Blocked;
        }
        if self.missing.is_empty() {
            return if self.inflight.is_empty() {
                Poll::Complete
            } else {
                Poll::Pending
            };
        }
        // Do not accumulate failed windows when a provider is unavailable.
        let interval = self.missing[0];
        let window = Interval {
            start: interval.start,
            end: interval
                .end
                .min(interval.start.saturating_add(crate::MAX_INTERVAL)),
        };
        let key = (window.start, window.end);
        let used = self.attempts.get(&key).copied().unwrap_or(0);
        if used >= self.max_attempts {
            return Poll::Blocked;
        }
        let banned = self.penalized.get(&key);
        let Some(provider) = providers
            .iter()
            .find(|provider| banned.is_none_or(|set| !set.contains(&provider.id)))
        else {
            return if self.inflight.is_empty() {
                Poll::Blocked
            } else {
                Poll::Pending
            };
        };
        let assignment = Assignment {
            provider: provider.id,
            domain: provider.domain.clone(),
            interval: window,
        };
        let index = 0;
        if self.missing[index].end == assignment.interval.end {
            self.missing.swap_remove(index);
        } else {
            self.missing[index].start = assignment.interval.end;
        }
        self.inflight.push(Inflight {
            provider: assignment.provider,
            domain: assignment.domain.clone(),
            interval: assignment.interval,
        });
        Poll::Assign(assignment)
    }

    /// The extent verified. It leaves the missing set.
    pub fn succeed(&mut self, assignment: &Assignment) -> bool {
        let Some(pos) = self.position(assignment) else {
            return false;
        };
        let flight = self.inflight.swap_remove(pos);
        let key = (flight.interval.start, flight.interval.end);
        self.attempts.remove(&key);
        self.penalized.remove(&key);
        if let Some(first) = &self.first_domain {
            self.mixed |= *first != flight.domain;
        } else {
            self.first_domain = Some(flight.domain);
        }
        true
    }

    /// Corrupt or short body. The provider is skipped for this interval and
    /// the interval returns to the missing set when attempts remain.
    pub fn corrupt(&mut self, assignment: &Assignment) -> bool {
        let Some(pos) = self.position(assignment) else {
            return false;
        };
        let flight = self.inflight.swap_remove(pos);
        let key = (flight.interval.start, flight.interval.end);
        self.penalized
            .entry(key)
            .or_default()
            .insert(flight.provider);
        let attempts = self.attempts.entry(key).or_insert(0);
        *attempts = attempts.saturating_add(1);
        // An exhausted gap is blocked, never complete. Retry it before
        // scheduling fresh windows so failed state cannot grow with file size.
        self.missing.insert(0, flight.interval);
        true
    }

    fn position(&self, assignment: &Assignment) -> Option<usize> {
        self.inflight.iter().position(|flight| {
            flight.provider == assignment.provider && same(flight.interval, assignment.interval)
        })
    }
}

fn same(a: Interval, b: Interval) -> bool {
    a.start == b.start && a.end == b.end
}

fn normalize_nonempty(spans: Vec<Interval>) -> Vec<Interval> {
    let mut spans: Vec<_> = spans
        .into_iter()
        .filter(|span| span.start < span.end)
        .collect();
    spans.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut out: Vec<Interval> = Vec::new();
    for span in spans {
        if let Some(prev) = out.last_mut() {
            if span.start <= prev.end {
                prev.end = prev.end.max(span.end);
                continue;
            }
        }
        out.push(span);
    }
    out
}
