// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Read a signature-checked Biscuit as a closed blob-use grant.
//!
//! The walk uses Biscuit's typed snapshot. Its text form does not escape
//! strings, so printing and parsing it again would let a value pose as code.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use biscuit_auth::{
    builder::{Binary, Check, CheckKind, Convert, Expression, Fact, Op, Term},
    datalog::SymbolTable,
    format::{convert::proto_snapshot_block_to_token_block, schema::SnapshotBlock},
    Biscuit,
};

use crate::{scope::Member, Denial, HOLDER_AUDIENCE, MAX_ITEMS, PROFILE};

const MAX_BLOCKS: usize = 16;

pub(crate) enum SignedResource {
    Object(Member),
    /// Digest of a manifest the host must supply.
    Manifest([u8; 32]),
}

/// The issuer-signed block.
pub(crate) struct Authority {
    pub holder: String,
    pub service_id: String,
    pub namespace: String,
    pub grant_id: String,
    pub parent: Option<String>,
    pub may_delegate: bool,
    pub budget: u64,
    pub epoch: u64,
    pub expires_at: u64,
    pub resource: SignedResource,
}

/// One recognized check. `D3` gives this set in prose. The accepted Datalog is:
///
/// ```text
/// check if holder($fp), $fp == "<64 lowercase hex>"
/// check if request_op("read")            (or "regrant")
/// check if request_target($t), {"<base58 root>", ...}.contains($t)
/// check if request_interval($s, $e), $s >= START, $e <= END
/// check if request_time($t), $t < UNIX_SECONDS
/// check if request_budget($b), $b <= BYTES
/// ```
pub(crate) enum Restriction {
    Holder(String),
    Read,
    Regrant,
    Targets(BTreeSet<[u8; 32]>),
    Interval(Range<u64>),
    ExpiresAt(u64),
    Budget(u64),
}

/// A signature-checked token, read as a grant.
pub(crate) struct Grant {
    pub authority: Authority,
    /// Every check in the later blocks.
    pub restrictions: Vec<Restriction>,
    /// The same checks as signed, so that a regrant can carry them unchanged.
    #[cfg(any(test, feature = "qualification"))]
    pub checks: Vec<Check>,
}

pub(crate) fn interpret(token: &Biscuit) -> Result<Grant, Denial> {
    if token.block_count() > MAX_BLOCKS {
        return Err(Denial::UnsupportedRestriction);
    }
    if token.external_public_keys().iter().any(Option::is_some) {
        return Err(Denial::Grant);
    }
    let world = token
        .authorizer()
        .map_err(|_| Denial::Grant)?
        .snapshot()
        .map_err(|_| Denial::Grant)?
        .world;
    let symbols = SymbolTable::from(world.symbols).map_err(|_| Denial::Grant)?;
    let (first, rest) = world.blocks.split_first().ok_or(Denial::Grant)?;

    let (facts, checks) = open(first, &symbols).ok_or(Denial::Grant)?;
    let holder = match checks.as_slice() {
        [check] => match restriction(check) {
            Some(Restriction::Holder(holder)) => holder,
            _ => return Err(Denial::Grant),
        },
        _ => return Err(Denial::Grant),
    };
    let authority = authority(facts, holder).ok_or(Denial::Grant)?;

    let mut restrictions = Vec::new();
    #[cfg(any(test, feature = "qualification"))]
    let mut signed = Vec::new();
    for block in rest {
        let (facts, checks) = open(block, &symbols).ok_or(Denial::UnsupportedRestriction)?;
        if !facts.is_empty() {
            return Err(Denial::UnsupportedRestriction);
        }
        for check in &checks {
            restrictions.push(restriction(check).ok_or(Denial::UnsupportedRestriction)?);
        }
        #[cfg(any(test, feature = "qualification"))]
        signed.extend(checks);
    }
    Ok(Grant {
        authority,
        restrictions,
        #[cfg(any(test, feature = "qualification"))]
        checks: signed,
    })
}

/// Facts and checks only. Rules, scopes, contexts and external keys can all
/// change or hide meaning.
fn open(block: &SnapshotBlock, symbols: &SymbolTable) -> Option<(Vec<Fact>, Vec<Check>)> {
    if !block.rules.is_empty()
        || !block.scope.is_empty()
        || block.context.is_some()
        || block.external_key.is_some()
    {
        return None;
    }
    let block = proto_snapshot_block_to_token_block(block).ok()?;
    let facts = block
        .facts
        .iter()
        .map(|fact| Fact::convert_from(fact, symbols))
        .collect::<Result<_, _>>()
        .ok()?;
    // Conversion of a scoped query needs a key table. Refuse scopes first.
    if block
        .checks
        .iter()
        .any(|check| check.queries.iter().any(|query| !query.scopes.is_empty()))
    {
        return None;
    }
    let checks = block
        .checks
        .iter()
        .map(|check| Check::convert_from(check, symbols))
        .collect::<Result<_, _>>()
        .ok()?;
    Some((facts, checks))
}

fn authority(facts: Vec<Fact>, holder: String) -> Option<Authority> {
    let mut single = BTreeMap::new();
    let mut intervals = Vec::new();
    for fact in facts {
        let name = fact.predicate.name;
        match (name.as_str(), fact.predicate.terms.as_slice()) {
            ("blob_interval", [Term::Integer(start), Term::Integer(end)]) => {
                intervals.push(uint(*start)?..uint(*end)?);
                if intervals.len() > MAX_ITEMS {
                    return None;
                }
            }
            (_, [value]) => {
                if single.insert(name, value.clone()).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let mut facts = Facts(single);
    if facts.text("blob_profile")? != PROFILE
        || facts.text("blob_aud")? != HOLDER_AUDIENCE
        || facts.text("blob_op")? != "read"
    {
        return None;
    }
    let service_id = facts.text("blob_service")?;
    let namespace = facts.text("blob_ns")?;
    if !name_is_valid(&service_id) || !name_is_valid(&namespace) {
        return None;
    }
    let grant_id = facts.text("blob_grant").filter(|id| hex32(id).is_some())?;
    let budget = facts.uint("blob_budget").filter(|budget| *budget > 0)?;
    let epoch = facts.uint("blob_epoch")?;
    let expires_at = facts.uint("blob_exp")?;
    let may_delegate = match facts.0.remove("blob_delegate") {
        None => false,
        Some(Term::Str(value)) if value == "1" => true,
        Some(_) => return None,
    };
    let parent = match facts.0.remove("blob_parent") {
        None => None,
        Some(Term::Str(id)) if hex32(&id).is_some() && id != grant_id => Some(id),
        Some(_) => return None,
    };
    let resource = if facts.0.contains_key("blob_manifest") {
        if !intervals.is_empty() {
            return None;
        }
        SignedResource::Manifest(hex32(&facts.text("blob_manifest")?)?)
    } else {
        SignedResource::Object(Member::new(
            root(&facts.text("blob_root")?)?,
            facts.uint("blob_len")?,
            intervals,
        )?)
    };
    // Anything left over is a fact this verifier does not know.
    facts.0.is_empty().then_some(Authority {
        holder,
        service_id,
        namespace,
        grant_id,
        parent,
        may_delegate,
        budget,
        epoch,
        expires_at,
        resource,
    })
}

struct Facts(BTreeMap<String, Term>);

impl Facts {
    fn text(&mut self, name: &str) -> Option<String> {
        match self.0.remove(name)? {
            Term::Str(value) => Some(value),
            _ => None,
        }
    }

    fn uint(&mut self, name: &str) -> Option<u64> {
        match self.0.remove(name)? {
            Term::Integer(value) => uint(value),
            _ => None,
        }
    }
}

fn restriction(check: &Check) -> Option<Restriction> {
    let ([query], CheckKind::One) = (check.queries.as_slice(), &check.kind) else {
        return None;
    };
    if !query.scopes.is_empty() || query.head.name != "query" || !query.head.terms.is_empty() {
        return None;
    }
    let [fact] = query.body.as_slice() else {
        return None;
    };
    let limits = query.expressions.as_slice();
    match (fact.name.as_str(), fact.terms.as_slice(), limits) {
        ("holder", [Term::Variable(fp)], [limit]) => {
            let (Term::Str(value), Binary::Equal | Binary::HeterogeneousEqual) =
                comparison(limit, fp)?
            else {
                return None;
            };
            hex32(value)?;
            Some(Restriction::Holder(value.clone()))
        }
        ("request_op", [Term::Str(operation)], []) => match operation.as_str() {
            "read" => Some(Restriction::Read),
            "regrant" => Some(Restriction::Regrant),
            _ => None,
        },
        ("request_target", [Term::Variable(target)], [limit]) => {
            let [Op::Value(Term::Set(allowed)), Op::Value(Term::Variable(name)), Op::Binary(Binary::Contains)] =
                limit.ops.as_slice()
            else {
                return None;
            };
            if name != target || !(1..=MAX_ITEMS).contains(&allowed.len()) {
                return None;
            }
            allowed
                .iter()
                .map(|term| match term {
                    Term::Str(value) => root(value),
                    _ => None,
                })
                .collect::<Option<_>>()
                .map(Restriction::Targets)
        }
        ("request_interval", [Term::Variable(start), Term::Variable(end)], [low, high])
            if start != end =>
        {
            let (Term::Integer(from), Binary::GreaterOrEqual) = comparison(low, start)? else {
                return None;
            };
            let (Term::Integer(to), Binary::LessOrEqual) = comparison(high, end)? else {
                return None;
            };
            let (from, to) = (uint(*from)?, uint(*to)?);
            (from < to || (from, to) == (0, 0)).then_some(Restriction::Interval(from..to))
        }
        ("request_time", [Term::Variable(time)], [limit]) => match comparison(limit, time)? {
            (Term::Integer(value), Binary::LessThan) => uint(*value).map(Restriction::ExpiresAt),
            _ => None,
        },
        ("request_budget", [Term::Variable(budget)], [limit]) => match comparison(limit, budget)? {
            (Term::Integer(value), Binary::LessOrEqual) if *value > 0 => {
                uint(*value).map(Restriction::Budget)
            }
            _ => None,
        },
        _ => None,
    }
}

/// `$variable <op> constant`, in that order.
fn comparison<'a>(expression: &'a Expression, variable: &str) -> Option<(&'a Term, &'a Binary)> {
    match expression.ops.as_slice() {
        [Op::Value(Term::Variable(name)), Op::Value(constant), Op::Binary(op)]
            if name == variable =>
        {
            Some((constant, op))
        }
        _ => None,
    }
}

fn uint(value: i64) -> Option<u64> {
    u64::try_from(value).ok()
}

pub(crate) fn name_is_valid(name: &str) -> bool {
    (1..=128).contains(&name.len()) && !name.contains('\0')
}

/// 32 bytes as 64 lowercase hex characters.
fn hex32(value: &str) -> Option<[u8; 32]> {
    let bytes: [u8; 32] = hex::decode(value).ok()?.try_into().ok()?;
    (hex::encode(bytes) == value).then_some(bytes)
}

/// Canonical base58 of 32 bytes.
fn root(value: &str) -> Option<[u8; 32]> {
    if value.len() > 44 {
        return None;
    }
    let bytes: [u8; 32] = bs58::decode(value).into_vec().ok()?.try_into().ok()?;
    (bs58::encode(bytes).into_string() == value).then_some(bytes)
}
