// SPDX-License-Identifier: AGPL-3.0-or-later

//! Commit order, reconciliation and reads (design D10, D11, D12 and D14).

use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use dcbor::{CBORCase, CBOR};
use mjolnir_blob_publication::{
    AnySigned, Artifact, Authority, BlobRoot, CurrentAuthority, FileName, Head, NamespaceId,
    Operation, Policy, PublicKey, PublicationName, RecordId, Release, Sha256Digest, Signed,
    UploadIntent, Verifier, VerifyError, MAX_ENVELOPE_BYTES,
};
use rusqlite::{params, Connection, OptionalExtension};

use crate::db::{self, immediate};
use crate::error::{Error, Quarantine, ReadError, Refusal, Unready};
use crate::marker::{digest, Marker, MAX_MARKER_BYTES};
use crate::rules::{self, Check, Mode, Uploads};
use crate::store::{
    commit_key, commit_prefix, envelope_key, JournalStore, StoreError, WriterEpoch,
};
use crate::Clock;

/// Longest receipt life. Recovery holds reclamation for this long.
const MAX_RECEIPT_SECONDS: u64 = 86_400;
const LIST_PAGE: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Distinct objects held by live releases, receipts and uploads.
    pub namespace_bytes: u64,
    pub live_releases_per_name: usize,
    pub names: usize,
}

impl Limits {
    /// The D13 draft values. The byte quota has no default.
    pub const fn with_bytes(namespace_bytes: u64) -> Self {
        Self {
            namespace_bytes,
            live_releases_per_name: 128,
            names: 64,
        }
    }
}

/// Progress of a commit, reported between durable steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The reservation is in SQLite.
    Reserved,
    /// The envelope is confirmed on the store. It decides nothing.
    EnvelopeWritten,
    /// The exact marker is in SQLite, before it is first sent.
    MarkerStaged,
    /// The marker is confirmed on the store: the record **is** committed.
    MarkerWritten,
    /// SQLite shows the commit. The caller has not been told yet.
    Applied,
}

pub struct Config {
    /// An existing private directory, used by this namespace only.
    pub state_dir: PathBuf,
    pub namespace: NamespaceId,
    /// Limits for new records and for serving.
    pub policy: Policy,
    /// Limits for replaying old commits. Never narrower than any `policy` this
    /// namespace has used, or its own history will quarantine it.
    pub history_policy: Policy,
    pub limits: Limits,
    pub store: Arc<dyn JournalStore>,
    pub clock: Arc<dyn Clock>,
    /// Called at each [`Step`] without the state lock held. For metrics and
    /// fault tests. It must not start another mutation.
    pub on_step: Option<Arc<dyn Fn(Step) + Send + Sync>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    New,
    /// These exact bytes were already committed.
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Commit {
    pub id: RecordId,
    pub outcome: Outcome,
}

/// What happened to a reservation left by an interrupted commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reservation {
    Committed(RecordId),
    Aborted(RecordId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reconciled {
    /// Commits in the journal.
    pub commits: u64,
    /// Commits that local state did not have.
    pub imported: u64,
    pub reservation: Option<Reservation>,
}

/// Witness that the stored object and its proof index are both durable.
///
/// The catalog cannot check this. Make one only after streaming both back from
/// the managed bucket and comparing them with the measured digests and the
/// canonical outboard. A length check is not enough, on a dedup hit either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProofReady {
    root: BlobRoot,
    length: u64,
}

impl ProofReady {
    pub const fn confirmed(root: BlobRoot, length: u64) -> Self {
        Self { root, length }
    }
}

/// What ingest measured and confirmed for one upload.
///
/// Build it only in the ingest path, never from a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptEvidence {
    /// The key that signed the upload intent.
    pub issuer: PublicKey,
    pub namespace: NamespaceId,
    pub name: PublicationName,
    /// Measured over the whole body.
    pub root: BlobRoot,
    pub length: u64,
    pub sha256: Sha256Digest,
    /// End of the receipt, at most 24 hours away.
    pub expires: u64,
    pub proof: ProofReady,
}

/// Evidence that a complete upload is durable. Its ID authorizes nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct Receipt {
    pub intent_id: RecordId,
    pub issuer: PublicKey,
    pub namespace: NamespaceId,
    pub name: PublicationName,
    pub root: BlobRoot,
    pub length: u64,
    pub sha256: Sha256Digest,
    pub expires: u64,
}

/// Logs must omit receipt IDs.
impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receipt")
            .field("name", &self.name)
            .field("root", &self.root)
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

type Admitted = Arc<Mutex<HashMap<RecordId, (BlobRoot, u64)>>>;

/// Holds quota and the object for one running upload, until it is dropped.
/// In memory only: a crash also ends the upload.
pub struct Admission {
    admitted: Admitted,
    intent: RecordId,
}

impl Drop for Admission {
    fn drop(&mut self) {
        if let Ok(mut admitted) = self.admitted.lock() {
            admitted.remove(&self.intent);
        }
    }
}

/// Authority, head and release of one name, all read at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub authority: Signed<Authority>,
    pub head: Signed<Head>,
    pub release: Signed<Release>,
    /// The catalog's time when it checked them.
    pub at: u64,
}

impl Snapshot {
    /// The `resolve` body: a dCBOR array of the three exact envelopes.
    pub fn to_body(&self) -> Vec<u8> {
        let parts = [
            self.authority.envelope(),
            self.head.envelope(),
            self.release.envelope(),
        ];
        let parts = parts.map(CBOR::to_byte_string).to_vec();
        CBOR::from(CBORCase::Array(parts)).to_cbor_data()
    }
}

/// One live release, by ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedRelease {
    pub release: Signed<Release>,
    /// Live strictly before this time, unless a later commit changes it.
    pub live_until: u64,
    pub at: u64,
}

impl PinnedRelease {
    /// The member a proof request names. `None` means the request must fail,
    /// even if another release shares the object.
    pub fn by_root(&self, root: BlobRoot) -> Option<&Artifact> {
        let artifacts = &self.release.record().artifacts;
        artifacts.iter().find(|a| a.root == root)
    }

    pub fn by_filename(&self, filename: &FileName) -> Option<&Artifact> {
        let artifacts = &self.release.record().artifacts;
        artifacts.iter().find(|a| a.filename == *filename)
    }
}

/// What holds an object in this namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootReference {
    /// An upload or a reservation holds it now, with no known end.
    pub in_progress: bool,
    /// When the last pin or receipt ends or ended. Past values matter: the
    /// grace period starts there. `None` means nothing on record held it.
    pub until: Option<u64>,
    /// Reclaim nothing before this time: receipts may have been lost.
    pub recovery_hold: u64,
}

struct Inner {
    conn: Connection,
    /// `None` when ready.
    unready: Option<Unready>,
    epoch: Option<WriterEpoch>,
    /// Highest time seen.
    floor: u64,
}

impl Inner {
    fn ready(&self) -> Result<(), Error> {
        self.unready.clone().map_or(Ok(()), |why| Err(why.into()))
    }

    /// Reads go on during an uncertain commit: it is not acknowledged.
    fn readable(&self) -> Result<(), Error> {
        match &self.unready {
            None | Some(Unready::Uncertain) => Ok(()),
            Some(why) => Err(why.clone().into()),
        }
    }

    /// A reservation needs reconciliation. Never improves a worse condition.
    fn uncertain(&mut self) {
        self.unready.get_or_insert(Unready::Uncertain);
    }
}

/// Publication state of one namespace, with one writer.
///
/// Every method takes `&self`. Mutations wait for each other. Reads do not wait
/// for the store. All calls block, so use a blocking thread.
pub struct Catalog {
    namespace: NamespaceId,
    verifier: Verifier,
    history: Verifier,
    skew: u64,
    limits: Limits,
    store: Arc<dyn JournalStore>,
    clock: Arc<dyn Clock>,
    on_step: Option<Arc<dyn Fn(Step) + Send + Sync>>,
    admitted: Admitted,
    /// Serializes mutations. Always taken before `inner`.
    turn: Mutex<()>,
    inner: Mutex<Inner>,
    /// Released last, after the database is closed.
    _lock: File,
}

impl Catalog {
    /// Take the local writer lock and open or create the database.
    ///
    /// The result serves nothing until [`reconcile`](Self::reconcile) succeeds.
    pub fn open(config: Config) -> Result<Self, Error> {
        if !rules::covers(&config.history_policy, &config.policy) {
            return Err(Error::Config("history_policy is narrower than policy"));
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(config.state_dir.join("writer.lock"))?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => Error::Locked,
            TryLockError::Error(error) => Error::Io(error),
        })?;
        // A new database cannot tell which receipts were lost with an old one.
        let hold = || config.clock.now().saturating_add(MAX_RECEIPT_SECONDS);
        let conn = db::open(
            &config.state_dir.join("catalog.sqlite"),
            config.namespace,
            hold,
        )?;
        let floor = db::clock_floor(&conn)?;
        Ok(Self {
            namespace: config.namespace,
            verifier: Verifier::new(config.namespace, config.policy),
            history: Verifier::new(config.namespace, config.history_policy),
            skew: config.policy.clock_skew,
            limits: config.limits,
            store: config.store,
            clock: config.clock,
            on_step: config.on_step,
            admitted: Admitted::default(),
            turn: Mutex::new(()),
            inner: Mutex::new(Inner {
                conn,
                unready: Some(Unready::Starting),
                epoch: None,
                floor,
            }),
            _lock: lock,
        })
    }

    pub fn namespace(&self) -> NamespaceId {
        self.namespace
    }

    /// `None` when ready for everything.
    pub fn unready(&self) -> Option<Unready> {
        self.inner()
            .map_or(Some(Unready::Stale), |inner| inner.unready.clone())
    }

    fn inner(&self) -> Result<MutexGuard<'_, Inner>, Error> {
        self.inner
            .lock()
            .map_err(|_| Error::Corrupt("an earlier call panicked"))
    }

    fn take_turn(&self) -> Result<MutexGuard<'_, ()>, Error> {
        self.turn
            .lock()
            .map_err(|_| Error::Corrupt("an earlier call panicked"))
    }

    fn now(&self, inner: &mut Inner) -> u64 {
        inner.floor = inner.floor.max(self.clock.now());
        inner.floor
    }

    fn step(&self, step: Step) {
        if let Some(on_step) = &self.on_step {
            on_step(step);
        }
    }

    fn uploads(&self) -> Result<Uploads, Error> {
        let admitted = self
            .admitted
            .lock()
            .map_err(|_| Error::Corrupt("an earlier call panicked"))?;
        Ok(admitted
            .values()
            .map(|(root, length)| (*root.as_bytes(), *length))
            .collect())
    }

    fn check_live(&self, conn: &Connection, record: &AnySigned, at: u64) -> Result<Check, Error> {
        let uploads = self.uploads()?;
        let mode = Mode::Live {
            limits: &self.limits,
            uploads: &uploads,
        };
        rules::check(conn, &self.verifier, &mode, record, at)
    }

    // --- commit --------------------------------------------------------------

    /// Commit one signed authority, release, head or withdrawal.
    ///
    /// `Ok` means the journal and local state both have it. After any error an
    /// identical retry is safe. If an earlier outcome is unknown, this
    /// reconciles first.
    pub fn commit(&self, envelope: &[u8]) -> Result<Commit, Error> {
        let record = AnySigned::open(envelope).map_err(Refusal::Envelope)?;
        let (id, _) = db::identity(&record).ok_or(Refusal::NotARecord)?;

        let _turn = self.take_turn()?;
        let unready = self.inner()?.unready.clone();
        if matches!(unready, Some(Unready::Uncertain | Unready::Stale)) {
            self.reconcile_in_turn()?;
        }
        {
            let mut inner = self.inner()?;
            inner.ready()?;
            let now = self.now(&mut inner);
            let tx = immediate(&mut inner.conn)?;
            if self.check_live(&tx, &record, now)? == Check::Unchanged {
                return Ok(Commit {
                    id,
                    outcome: Outcome::Unchanged,
                });
            }
            db::reserve(&tx, &record)?;
            db::raise_clock_floor(&tx, now)?;
            if let Err(error) = tx.commit() {
                inner.uncertain();
                return Err(error.into());
            }
        }
        self.step(Step::Reserved);
        self.finish(&record, None)?;
        Ok(Commit {
            id,
            outcome: Outcome::New,
        })
    }

    /// Take a reservation through the store and into local state.
    ///
    /// `staged` is a marker that an earlier attempt may already have sent. It
    /// is sent again unchanged, so a late arrival cannot disagree with it.
    fn finish(&self, record: &AnySigned, staged: Option<(Marker, Vec<u8>)>) -> Result<(), Error> {
        let prepared = self.prepare(record, staged);
        let (marker, bytes) = match prepared {
            Ok(ready) => ready,
            Err(error) => {
                // No marker is in flight, so the reservation can end here.
                self.abort()?;
                return Err(error);
            }
        };
        self.step(Step::MarkerStaged);
        self.send_marker(&marker, &bytes)?;
        self.step(Step::MarkerWritten);

        let mut inner = self.inner()?;
        if let Err(error) = apply(&mut inner, &marker, &bytes, record) {
            // The commit is real but local state does not show it. Serving the
            // old state now could hide a withdrawal.
            inner.unready = Some(Unready::Stale);
            return Err(error);
        }
        drop(inner);
        self.step(Step::Applied);
        Ok(())
    }

    /// Store the envelope, then check everything again and stage the marker.
    fn prepare(
        &self,
        record: &AnySigned,
        staged: Option<(Marker, Vec<u8>)>,
    ) -> Result<(Marker, Vec<u8>), Error> {
        let (id, envelope) = db::identity(record).ok_or(Refusal::NotARecord)?;
        let digest = digest(envelope);
        self.store_envelope(digest, envelope)?;
        self.step(Step::EnvelopeWritten);

        let mut inner = self.inner()?;
        let now = self.now(&mut inner);
        let tx = immediate(&mut inner.conn)?;
        let Check::New { authority } = self.check_live(&tx, record, now)? else {
            return Err(Error::Corrupt("a reserved record is already committed"));
        };
        if let Some(staged) = staged {
            return Ok(staged);
        }
        let tip = db::tip(&tx)?;
        let marker = Marker {
            ns: self.namespace,
            index: tip.index + 1,
            prev: tip.digest,
            envelope: digest,
            record: id,
            authority,
            accepted: now,
        };
        let bytes = marker.encode();
        db::stage_marker(&tx, &bytes)?;
        db::raise_clock_floor(&tx, now)?;
        tx.commit()?;
        Ok((marker, bytes))
    }

    fn abort(&self) -> Result<(), Error> {
        let mut inner = self.inner()?;
        let cleared = immediate(&mut inner.conn).and_then(|tx| {
            db::clear_pending(&tx)?;
            Ok(tx.commit()?)
        });
        if cleared.is_err() {
            inner.uncertain();
        }
        cleared
    }

    fn epoch(&self) -> Result<WriterEpoch, Error> {
        self.inner()?.epoch.ok_or(Unready::Starting.into())
    }

    /// Record what a store failure means for the whole catalog.
    fn store_failed(&self, error: StoreError) -> Error {
        let reason = match error {
            StoreError::NotWritten | StoreError::Unavailable => return Error::StoreUnavailable,
            StoreError::Fenced => Unready::Fenced,
            StoreError::Conflicting => Unready::Quarantined(Quarantine::ConflictingContent),
        };
        match self.inner() {
            Ok(mut inner) => {
                inner.unready = Some(reason.clone());
                reason.into()
            }
            Err(error) => error,
        }
    }

    fn store_envelope(&self, digest: BlobRoot, envelope: &[u8]) -> Result<(), Error> {
        let key = envelope_key(self.namespace, digest);
        let created = self.store.create(self.epoch()?, &key, envelope);
        if let Err(error @ (StoreError::Fenced | StoreError::Conflicting)) = created {
            return Err(self.store_failed(error));
        }
        // The key is the digest, so a late arrival is harmless and the read
        // decides.
        match self.store.read(&key, MAX_ENVELOPE_BYTES) {
            Ok(Some(stored)) if stored == envelope => Ok(()),
            Ok(Some(_)) => Err(self.store_failed(StoreError::Conflicting)),
            Ok(None) => Err(Error::StoreUnavailable),
            Err(error) => Err(self.store_failed(error)),
        }
    }

    fn send_marker(&self, marker: &Marker, bytes: &[u8]) -> Result<(), Error> {
        let key = commit_key(self.namespace, marker.index);
        let created = self.store.create(self.epoch()?, &key, bytes);
        if created == Err(StoreError::Fenced) {
            return Err(self.store_failed(StoreError::Fenced));
        }
        match self.store.read(&key, MAX_MARKER_BYTES) {
            Ok(Some(stored)) if stored == bytes => Ok(()),
            Ok(Some(_)) => {
                // Another commit has this place. Import it before serving.
                self.inner()?.unready = Some(Unready::Stale);
                Err(Error::OutcomeUnknown)
            }
            Ok(None) if created == Err(StoreError::NotWritten) => {
                self.abort()?;
                Err(Error::StoreUnavailable)
            }
            Err(error @ (StoreError::Fenced | StoreError::Conflicting)) => {
                Err(self.store_failed(error))
            }
            // "Not found" is not absence while the create may be in flight.
            Ok(None) | Err(_) => {
                self.inner()?.uncertain();
                Err(Error::OutcomeUnknown)
            }
        }
    }

    // --- reconciliation --------------------------------------------------------

    /// Compare local state with the journal, import what is missing and settle
    /// an interrupted commit. Required after [`open`](Self::open).
    ///
    /// On an error the catalog keeps refusing. Call again after an outage. A
    /// quarantine needs an operator, but calling again after a repair is safe.
    pub fn reconcile(&self) -> Result<Reconciled, Error> {
        let _turn = self.take_turn()?;
        self.reconcile_in_turn()
    }

    fn reconcile_in_turn(&self) -> Result<Reconciled, Error> {
        let result = self.try_reconcile();
        let mut inner = self.inner()?;
        match &result {
            Ok(_) => inner.unready = None,
            Err(Error::Unready(why @ (Unready::Fenced | Unready::Quarantined(_)))) => {
                inner.unready = Some(why.clone());
            }
            Err(_) => {}
        }
        result
    }

    fn try_reconcile(&self) -> Result<Reconciled, Error> {
        let held = {
            let inner = self.inner()?;
            if inner.unready == Some(Unready::Fenced) {
                return Err(Unready::Fenced.into());
            }
            inner.epoch
        };
        // From here no earlier create can land, so "not found" is final.
        let epoch = self
            .store
            .claim_writer(held)
            .map_err(|error| self.store_failed(error))?;
        self.inner()?.epoch = Some(epoch);

        let (tip, pending) = {
            let inner = self.inner()?;
            (db::tip(&inner.conn)?, db::pending(&inner.conn)?)
        };
        let commits = self.count_commits()?;
        if commits < tip.index {
            return Err(Quarantine::Rollback {
                local: tip.index,
                found: commits,
            }
            .into());
        }
        if tip.index > 0 {
            let bytes = self.fetch(&commit_key(self.namespace, tip.index), MAX_MARKER_BYTES)?;
            if bytes.map(|bytes| digest(&bytes)) != tip.digest {
                return Err(Quarantine::Diverged(tip.index).into());
            }
        }

        let ours = pending.as_ref().and_then(|p| db::identity(&p.record));
        let ours = ours.map(|(id, envelope)| (id, digest(envelope)));
        let mut reservation = ours.map(|(id, _)| Reservation::Aborted(id));
        for index in tip.index + 1..=commits {
            let (marker, bytes, record) = self.load_commit(index)?;
            let own = index == tip.index + 1 && ours == Some((marker.record, marker.envelope));
            if own {
                reservation = Some(Reservation::Committed(marker.record));
            }
            self.import(&marker, &bytes, &record, own)?;
        }

        // No marker arrived, so the reservation is still open.
        if let (Some(pending), true) = (pending, commits == tip.index) {
            let staged = pending.marker.and_then(|bytes| {
                let marker = Marker::decode(&bytes)?;
                (marker.index == tip.index + 1 && marker.prev == tip.digest)
                    .then_some((marker, bytes))
            });
            match staged {
                // Never sent. The client will retry if it still wants this.
                None => self.abort()?,
                Some(staged) => match self.finish(&pending.record, Some(staged)) {
                    Ok(()) => reservation = ours.map(|(id, _)| Reservation::Committed(id)),
                    // Absence is confirmed and the record is no longer valid.
                    Err(Error::Refused(_)) => {}
                    Err(error) => return Err(error),
                },
            }
        }

        let inner = self.inner()?;
        self.check_clock(inner.floor)?;
        Ok(Reconciled {
            commits: db::tip(&inner.conn)?.index,
            imported: commits - tip.index,
            reservation,
        })
    }

    /// Refuse to start from a clock that is behind recorded time by more than the
    /// allowed skew. Retention and recovery holds would be wrong.
    fn check_clock(&self, recorded: u64) -> Result<(), Error> {
        if self.clock.now().saturating_add(self.skew) < recorded {
            return Err(Error::ClockBehind);
        }
        Ok(())
    }

    fn fetch(&self, key: &str, limit: usize) -> Result<Option<Vec<u8>>, Error> {
        self.store
            .read(key, limit)
            .map_err(|error| self.store_failed(error))
    }

    /// The journal must hold exactly the keys 1 to N.
    fn count_commits(&self) -> Result<u64, Error> {
        let prefix = commit_prefix(self.namespace);
        let mut count = 0;
        let mut after: Option<String> = None;
        loop {
            let page = self
                .store
                .list(&prefix, after.as_deref(), LIST_PAGE)
                .map_err(|error| self.store_failed(error))?;
            for key in &page {
                count += 1;
                let expected = commit_key(self.namespace, count);
                if *key != expected {
                    let later = key.len() == expected.len()
                        && *key > expected
                        && key[prefix.len()..].bytes().all(|b| b.is_ascii_digit());
                    return Err(if later {
                        Quarantine::Gap(count).into()
                    } else {
                        Quarantine::ForeignKey.into()
                    });
                }
            }
            match page.into_iter().last() {
                Some(last) => after = Some(last),
                None => return Ok(count),
            }
        }
    }

    /// Offline incident inventory only. Includes expired and withdrawn records.
    /// Never treat this as serving permission. Walk through Reconciled::commits.
    pub fn audit_record(&self, index: u64) -> Result<AnySigned, Error> {
        let _turn = self.take_turn()?;
        {
            let inner = self.inner()?;
            inner.ready()?;
            if index == 0 || index > db::tip(&inner.conn)?.index {
                return Err(Error::Config("index outside reconciled history"));
            }
        }
        self.load_commit(index).map(|(_, _, record)| record)
    }

    fn load_commit(&self, index: u64) -> Result<(Marker, Vec<u8>, AnySigned), Error> {
        let bytes = self
            .fetch(&commit_key(self.namespace, index), MAX_MARKER_BYTES)?
            .ok_or(Quarantine::Gap(index))?;
        let marker = Marker::decode(&bytes)
            .filter(|marker| marker.ns == self.namespace && marker.index == index)
            .ok_or(Quarantine::BadMarker(index))?;
        let envelope = self
            .fetch(
                &envelope_key(self.namespace, marker.envelope),
                MAX_ENVELOPE_BYTES,
            )?
            .ok_or(Quarantine::MissingEnvelope(index))?;
        if digest(&envelope) != marker.envelope {
            return Err(Quarantine::BadEnvelope(index).into());
        }
        let record = AnySigned::open(&envelope).map_err(|_| Quarantine::BadEnvelope(index))?;
        if db::identity(&record).map(|(id, _)| id) != Some(marker.record) {
            return Err(Quarantine::BadEnvelope(index).into());
        }
        Ok((marker, bytes, record))
    }

    /// Check one historical commit at its own acceptance time and apply it.
    fn import(
        &self,
        marker: &Marker,
        bytes: &[u8],
        record: &AnySigned,
        own: bool,
    ) -> Result<(), Error> {
        let index = marker.index;
        let mut inner = self.inner()?;
        if db::tip(&inner.conn)?.digest != marker.prev
            || marker.accepted < db::last_accepted(&inner.conn)?
        {
            return Err(Quarantine::BadMarker(index).into());
        }
        let at = marker.accepted;
        self.check_clock(at)?;
        match rules::check(&inner.conn, &self.history, &Mode::Replay, record, at) {
            Ok(Check::New { authority }) if authority == marker.authority => {}
            Ok(Check::New { .. }) => return Err(Quarantine::BadMarker(index).into()),
            Ok(Check::Unchanged) => return Err(Quarantine::Repeated(index).into()),
            Err(Error::Refused(refusal)) => {
                return Err(Quarantine::InvalidHistory { index, refusal }.into())
            }
            Err(error) => return Err(error),
        }
        if !own {
            // Commits we did not make: do not serve a half-imported journal,
            // and assume receipts were lost with the missing state.
            if matches!(inner.unready, None | Some(Unready::Uncertain)) {
                inner.unready = Some(Unready::Stale);
            }
            let hold = self.now(&mut inner).saturating_add(MAX_RECEIPT_SECONDS);
            db::raise_recovery_hold(&inner.conn, hold)?;
        }
        apply(&mut inner, marker, bytes, record)
    }

    // --- uploads -----------------------------------------------------------------

    /// The authority in force now, for checking an upload intent.
    pub fn authority(&self) -> Result<CurrentAuthority, Error> {
        let mut inner = self.inner()?;
        inner.ready()?;
        let now = self.now(&mut inner);
        rules::current_authority(&inner.conn, &self.verifier, now)
    }

    /// Hold quota for an upload before reading its body.
    ///
    /// The caller has already run `authorize_upload` with its audience and spent
    /// the nonce. This checks the signer's right, reuse and quota.
    pub fn admit(&self, intent: &Signed<UploadIntent>) -> Result<Admission, Error> {
        let record = intent.record();
        let mut inner = self.inner()?;
        inner.ready()?;
        let now = self.now(&mut inner);
        self.check_intent(&inner.conn, intent, now)?;
        if receipt(&inner.conn, self.namespace, intent.id())?.is_some() {
            return Err(Refusal::IntentUsed.into());
        }
        let object = (*record.root.as_bytes(), record.length);
        rules::check_bytes(&inner.conn, &self.limits, &self.uploads()?, [object], now)?;
        // `inner` is still held, so two uploads cannot both take the last bytes.
        let mut admitted = self
            .admitted
            .lock()
            .map_err(|_| Error::Corrupt("an earlier call panicked"))?;
        if admitted.contains_key(&intent.id()) {
            return Err(Refusal::IntentUsed.into());
        }
        admitted.insert(intent.id(), (record.root, record.length));
        Ok(Admission {
            admitted: self.admitted.clone(),
            intent: intent.id(),
        })
    }

    fn check_intent(
        &self,
        conn: &Connection,
        intent: &Signed<UploadIntent>,
        now: u64,
    ) -> Result<(), Error> {
        let record = intent.record();
        if record.ns != self.namespace {
            return Err(VerifyError::NamespaceMismatch.into());
        }
        if i64::try_from(record.length).is_err() {
            return Err(Refusal::TooLarge.into());
        }
        rules::current_authority(conn, &self.verifier, now)?.permit(
            &intent.signer(),
            &record.name,
            Operation::Upload,
            now,
        )?;
        if now >= record.expires {
            return Err(VerifyError::Expired.into());
        }
        Ok(())
    }

    /// Store the receipt of a finished, durable upload.
    ///
    /// Checks the signer's current right and the intent's expiry again. The
    /// same evidence for the same intent returns the stored receipt. Different
    /// evidence never replaces it.
    pub fn record_receipt(
        &self,
        intent: &Signed<UploadIntent>,
        evidence: &ReceiptEvidence,
        admission: &Admission,
    ) -> Result<Receipt, Error> {
        if admission.intent != intent.id() || !Arc::ptr_eq(&admission.admitted, &self.admitted) {
            return Err(Refusal::NotAdmitted.into());
        }
        let record = intent.record();
        let mut inner = self.inner()?;
        inner.ready()?;
        let now = self.now(&mut inner);
        let tx = immediate(&mut inner.conn)?;
        self.check_intent(&tx, intent, now)?;
        let matches = evidence.issuer == intent.signer()
            && evidence.namespace == record.ns
            && evidence.name == record.name
            && (evidence.root, evidence.length) == (record.root, record.length)
            && (evidence.proof.root, evidence.proof.length) == (record.root, record.length);
        if !matches {
            return Err(Refusal::EvidenceMismatch.into());
        }
        if evidence.expires <= now || evidence.expires - now > MAX_RECEIPT_SECONDS {
            return Err(Refusal::ReceiptLifetime.into());
        }
        let new = Receipt {
            intent_id: intent.id(),
            issuer: evidence.issuer,
            namespace: evidence.namespace,
            name: evidence.name.clone(),
            root: evidence.root,
            length: evidence.length,
            sha256: evidence.sha256,
            expires: evidence.expires,
        };
        if let Some(stored) = receipt(&tx, self.namespace, intent.id())? {
            let same = stored
                == Receipt {
                    expires: stored.expires,
                    ..new
                };
            return if same {
                Ok(stored)
            } else {
                Err(Refusal::IntentUsed.into())
            };
        }
        let object = (*new.root.as_bytes(), new.length);
        rules::check_bytes(&tx, &self.limits, &self.uploads()?, [object], now)?;
        db::drop_old_receipts(&tx, now)?;
        tx.execute(
            "INSERT INTO receipts VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                new.intent_id.as_bytes(),
                new.issuer.as_bytes(),
                new.name.as_str(),
                new.root.as_bytes(),
                new.length,
                new.sha256.as_bytes(),
                new.expires
            ],
        )?;
        db::raise_clock_floor(&tx, now)?;
        tx.commit()?;
        Ok(new)
    }

    /// A live receipt, by intent ID.
    ///
    /// The ID is not a credential. Before answering a client, check a fresh
    /// signed proof for the receipt's namespace, name, root and length.
    pub fn receipt(&self, intent: RecordId) -> Result<Option<Receipt>, Error> {
        let mut inner = self.inner()?;
        inner.ready()?;
        let now = self.now(&mut inner);
        let found = receipt(&inner.conn, self.namespace, intent)?;
        Ok(found.filter(|receipt| now < receipt.expires))
    }

    // --- reads ---------------------------------------------------------------------

    /// What `name` points at now.
    ///
    /// Never falls back: a withdrawn target is `Withdrawn`, not the release
    /// before it.
    pub fn resolve(&self, name: &PublicationName) -> Result<Snapshot, ReadError> {
        let mut inner = self.inner()?;
        inner.readable()?;
        let at = self.now(&mut inner);
        let conn = &inner.conn;
        let head = db::head(conn, name)?.ok_or(ReadError::NotFound)?;
        let target = db::release(conn, name, head.record().release)?
            .ok_or(Error::Corrupt("a head names a missing release"))?;
        if target.withdrawn {
            return Err(ReadError::Withdrawn);
        }
        let authority = db::authority(conn)?.ok_or(Error::Corrupt("the authority is missing"))?;
        let current = self
            .verifier
            .authority(authority, at)
            .map_err(ReadError::NotCurrent)?;
        current
            .authorize_head(&head, at)
            .map_err(ReadError::NotCurrent)?;
        Ok(Snapshot {
            authority: current.authority().clone(),
            head,
            release: target.signed,
            at,
        })
    }

    /// One release by ID, if it is live. Heads and other releases do not matter.
    pub fn pinned(
        &self,
        name: &PublicationName,
        release: RecordId,
    ) -> Result<PinnedRelease, ReadError> {
        let mut inner = self.inner()?;
        inner.readable()?;
        let at = self.now(&mut inner);
        let found = db::release(&inner.conn, name, release)?.ok_or(ReadError::NotFound)?;
        if found.withdrawn {
            return Err(ReadError::Withdrawn);
        }
        if at >= found.ends {
            return Err(ReadError::Ended);
        }
        Ok(PinnedRelease {
            release: found.signed,
            live_until: found.ends,
            at,
        })
    }

    /// Length of `root` if any live release here names it. For root-only reads
    /// without a release ID. Never use it as a fallback for a refused release.
    pub fn live_root(&self, root: BlobRoot) -> Result<Option<u64>, ReadError> {
        let mut inner = self.inner()?;
        inner.readable()?;
        let at = self.now(&mut inner);
        let pins = db::pin_ends(&inner.conn, root)?;
        Ok(pins
            .into_iter()
            .find(|pin| at < pin.ends)
            .map(|pin| pin.length))
    }

    /// What holds `root` here. Reclamation must combine this over every
    /// namespace, and with grants, leases and the grace period.
    pub fn root_reference(&self, root: BlobRoot) -> Result<RootReference, Error> {
        let mut inner = self.inner()?;
        inner.ready()?;
        self.now(&mut inner);
        let pins = db::pin_ends(&inner.conn, root)?;
        let receipts = db::receipts_end(&inner.conn, root)?;
        Ok(RootReference {
            in_progress: db::is_reserved(&inner.conn, root)?
                || self.uploads()?.contains_key(root.as_bytes()),
            until: pins.into_iter().map(|pin| pin.ends).chain(receipts).max(),
            recovery_hold: db::recovery_hold(&inner.conn)?,
        })
    }
}

fn apply(
    inner: &mut Inner,
    marker: &Marker,
    bytes: &[u8],
    record: &AnySigned,
) -> Result<(), Error> {
    let tx = immediate(&mut inner.conn)?;
    db::apply(&tx, marker, bytes, record)?;
    tx.commit()?;
    inner.floor = inner.floor.max(marker.accepted);
    Ok(())
}

fn receipt(
    conn: &Connection,
    namespace: NamespaceId,
    intent: RecordId,
) -> Result<Option<Receipt>, Error> {
    conn.query_row(
        "SELECT issuer, name, root, length, sha256, expires_at FROM receipts
         WHERE intent_id = ?1",
        [intent.as_bytes()],
        |row| {
            Ok((
                PublicKey::from_bytes(row.get(0)?),
                row.get::<_, String>(1)?,
                BlobRoot::from_bytes(row.get(2)?),
                row.get(3)?,
                Sha256Digest::from_bytes(row.get(4)?),
                row.get(5)?,
            ))
        },
    )
    .optional()?
    .map(|(issuer, name, root, length, sha256, expires)| {
        Ok(Receipt {
            intent_id: intent,
            issuer,
            namespace,
            name: PublicationName::new(name).map_err(|_| Error::Corrupt("stored name"))?,
            root,
            length,
            sha256,
            expires,
        })
    })
    .transpose()
}

mod public;

#[cfg(test)]
mod tests;
