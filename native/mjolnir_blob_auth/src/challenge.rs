// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! D5 challenges: fresh, bound to one transport session, usable once.
//!
//! Outstanding challenges live in memory. A restart discards them.

use std::{
    collections::HashMap,
    fmt,
    sync::{Mutex, MutexGuard},
};

use identikey_auth::{
    verify_response, AuthError, Challenge, NonceStore, Response, Verified, VerifyPolicy, VERSION,
};
use rand_core::{OsRng, RngCore};

use crate::{cbor, Denial};

const TTL_SECS: u64 = 30;
const MAX_OUTSTANDING: usize = 64;

/// Identifies the authenticated transport session, for example a TLS exporter
/// value. The host derives it. A peer address is not a session binding.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionBinding([u8; 32]);

impl SessionBinding {
    pub fn new(value: [u8; 32]) -> Self {
        Self(value)
    }
}

/// What the client receives.
pub struct IssuedChallenge {
    pub challenge: Vec<u8>,
    pub session_id: [u8; 32],
    pub expires_at: u64,
}

impl IssuedChallenge {
    /// dCBOR `[Challenge bytes, session id]`.
    pub fn to_bytes(&self) -> Vec<u8> {
        cbor::array(vec![
            cbor::bytes(&self.challenge),
            cbor::bytes(&self.session_id),
        ])
        .to_cbor_data()
    }
}

impl fmt::Debug for IssuedChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedChallenge").finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct Outstanding {
    nonce: [u8; 32],
    session_id: [u8; 32],
    binding: SessionBinding,
    expires_at: u64,
}

/// A challenge that has been answered and can never be answered again.
pub(crate) struct Consumed {
    pub nonce: [u8; 32],
    pub session_id: [u8; 32],
    pub verified: Verified,
}

type Book = HashMap<Vec<u8>, Outstanding>;

pub(crate) struct Challenges {
    audience: String,
    book: Mutex<Book>,
}

impl Challenges {
    pub(crate) fn new(audience: String) -> Self {
        Self {
            audience,
            book: Mutex::default(),
        }
    }

    pub(crate) fn issue(
        &self,
        binding: &SessionBinding,
        now: u64,
    ) -> Result<IssuedChallenge, Denial> {
        let (mut nonce, mut session_id) = ([0; 32], [0; 32]);
        OsRng
            .try_fill_bytes(&mut nonce)
            .and_then(|()| OsRng.try_fill_bytes(&mut session_id))
            .map_err(|_| Denial::Entropy)?;
        self.issue_with(binding, now, nonce, session_id)
    }

    pub(crate) fn issue_with(
        &self,
        binding: &SessionBinding,
        now: u64,
        nonce: [u8; 32],
        session_id: [u8; 32],
    ) -> Result<IssuedChallenge, Denial> {
        let expires_at = now.checked_add(TTL_SECS).ok_or(Denial::Clock)?;
        let challenge = Challenge {
            version: VERSION,
            audience: self.audience.clone(),
            nonce: nonce.to_vec(),
            issued_at: now,
            expires_at,
        }
        .to_bytes();
        let mut book = self.book.lock().map_err(|_| Denial::Internal)?;
        book.retain(|_, entry| entry.expires_at >= now);
        if book.len() >= MAX_OUTSTANDING {
            return Err(Denial::ChallengeCapacity);
        }
        book.insert(
            challenge.clone(),
            Outstanding {
                nonce,
                session_id,
                binding: binding.clone(),
                expires_at,
            },
        );
        Ok(IssuedChallenge {
            challenge,
            session_id,
            expires_at,
        })
    }

    /// Verify possession, then consume the challenge. Two callers can both
    /// reach the signature check. Only one can remove the entry.
    pub(crate) fn answer(
        &self,
        response: &Response,
        binding: &SessionBinding,
        now: u64,
    ) -> Result<Consumed, Denial> {
        // Exact issued bytes, so the challenge itself is never peer-controlled.
        let entry = self
            .book
            .lock()
            .map_err(|_| Denial::Internal)?
            .get(&response.challenge_bytes)
            .cloned()
            .ok_or(Denial::Challenge)?;
        if entry.binding != *binding {
            return Err(Denial::Session);
        }
        // identikey-auth 0.1.0 pins fips204 0.4 (RUSTSEC-2026-0682).
        // Refuse the entire presentation. Never strip an optional signature.
        if response.pq.is_some() {
            return Err(Denial::Response);
        }
        let mut store = OneChallenge {
            book: &self.book,
            key: &response.challenge_bytes,
        };
        let verified = verify_response(
            response,
            &self.audience,
            now,
            0,
            VerifyPolicy::PqOptional,
            &mut store,
        )
        .map_err(|error| match error {
            AuthError::NonceReplay | AuthError::TimeWindow => Denial::Challenge,
            _ => Denial::Response,
        })?;
        Ok(Consumed {
            nonce: entry.nonce,
            session_id: entry.session_id,
            verified,
        })
    }
}

/// `verify_response` consumes through this after its signature checks pass.
struct OneChallenge<'a> {
    book: &'a Mutex<Book>,
    key: &'a [u8],
}

impl OneChallenge<'_> {
    fn lock(&self) -> Result<MutexGuard<'_, Book>, AuthError> {
        self.book
            .lock()
            .map_err(|_| AuthError::Backend("challenge state unavailable".into()))
    }
}

impl NonceStore for OneChallenge<'_> {
    /// Unused: only [`Challenges::issue_with`] records a challenge.
    fn record_issued(&mut self, _: &[u8], _: u64) {}

    fn consume(&mut self, nonce: &[u8], now: u64) -> Result<(), AuthError> {
        let entry = self
            .lock()?
            .remove(self.key)
            .ok_or(AuthError::NonceReplay)?;
        if entry.nonce != nonce {
            return Err(AuthError::NonceReplay);
        }
        if now > entry.expires_at {
            return Err(AuthError::TimeWindow);
        }
        Ok(())
    }

    fn gc(&mut self, _: u64) {}
}
