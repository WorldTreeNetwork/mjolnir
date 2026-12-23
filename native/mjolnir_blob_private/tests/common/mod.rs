// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Throwaway keys, a fixed clock, a real ledger file and a counting store.
//! Requests go through the real verifier, ledger and door.

#![allow(dead_code, clippy::single_range_in_vec_init)]

use std::{
    ops::Range,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
        Arc, Mutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{body::Body, http::Request, response::Response, Router};
use biscuit_auth::{datalog::SymbolTable, Biscuit, BlockBuilder, KeyPair};
use bytes::Bytes;
use http_body_util::BodyExt;
use identikey_auth::{Challenge, Signer, SoftwareSigner};
use identikey_capability::{encode_bearer, holder_fingerprint, keypair_from_private_hex};
use mjolnir_blob_auth::{
    token_identity, Adoption, Config, Member, Method, Presentation, ReadProof, Representation,
    Resource, Scope, SessionBinding, TrustedIssuer, Verifier,
};
use mjolnir_blob_conformance::{derive, object_bytes};
use mjolnir_blob_door::{store::RangeSource, BlobStream, StoreError};
use mjolnir_blob_ledger::{
    Account, GrantId, GrantKey, GrantRegistration, IssuerId, Ledger, Namespace,
};
use mjolnir_blob_private::{router, Clock, NoManifests, PrivateReads};
use tower::ServiceExt;

pub const NOW: u64 = 1_000_000;
pub const EXP: u64 = 2_000_000;
pub const EPOCH: u64 = 3;
pub const GROUP: u64 = 16 * 1024;
const SERVICE: &str = "door-1";
const NAMESPACE: &str = "guild";
const ISSUER: &str = "issuer-1";
const CHUNK: usize = 64 * 1024;

pub struct TestClock(pub AtomicU64);

impl Clock for TestClock {
    fn unix(&self) -> u64 {
        self.0.load(SeqCst)
    }
}

/// One stored object. Every call is recorded before anything is returned.
pub struct Store {
    pub object: Vec<u8>,
    pub root: [u8; 32],
    index: Vec<u8>,
    pub reads: Mutex<Vec<(&'static str, Range<u64>)>>,
    /// Streams that have been opened and not dropped.
    pub open: Arc<AtomicUsize>,
    /// Bytes of a span to send before stalling forever.
    pub stall_after: AtomicUsize,
    /// Pause before each chunk.
    pub pace: Mutex<Duration>,
    pub hang: Mutex<bool>,
    pub fail: Mutex<bool>,
}

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

impl Store {
    pub fn new(len: usize) -> Arc<Self> {
        let object = object_bytes(len);
        let derived = derive(&object);
        Arc::new(Self {
            object,
            root: derived.root,
            index: derived.index,
            reads: Mutex::default(),
            open: Arc::default(),
            stall_after: AtomicUsize::new(usize::MAX),
            pace: Mutex::default(),
            hang: Mutex::default(),
            fail: Mutex::default(),
        })
    }

    pub fn count(&self, kind: &str) -> usize {
        let reads = self.reads.lock().unwrap();
        reads.iter().filter(|(read, _)| *read == kind).count()
    }

    pub fn untouched(&self) -> bool {
        self.reads.lock().unwrap().is_empty()
    }

    async fn span(
        &self,
        kind: &'static str,
        bytes: &[u8],
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.reads.lock().unwrap().push((kind, range.clone()));
        if *self.fail.lock().unwrap() {
            return Err(StoreError::Backend("fixture".into()));
        }
        if *self.hang.lock().unwrap() {
            std::future::pending::<()>().await;
        }
        let bytes = Bytes::copy_from_slice(&bytes[range.start as usize..range.end as usize]);
        let stall_after = self.stall_after.load(SeqCst);
        let pace = *self.pace.lock().unwrap();
        self.open.fetch_add(1, SeqCst);
        let open = Open(self.open.clone());
        Ok(Box::pin(async_stream::stream! {
            let _open = open;
            let mut sent = 0;
            while sent < bytes.len() {
                if sent >= stall_after {
                    std::future::pending::<()>().await;
                }
                tokio::time::sleep(pace).await;
                let end = (sent + CHUNK).min(bytes.len());
                yield Ok(bytes.slice(sent..end));
                sent = end;
            }
        }))
    }
}

#[async_trait]
impl RangeSource for Store {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        assert_eq!((*root, len), (self.root, self.object.len() as u64));
        self.span("blob", &self.object, range).await
    }
    async fn read_raw(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        assert_eq!((*root, len), (self.root, self.object.len() as u64));
        self.span("raw", &self.object, range).await
    }
    async fn read_index(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        assert_eq!((*root, len), (self.root, self.object.len() as u64));
        self.span("index", &self.index, range).await
    }
}

#[derive(Clone)]
pub struct Spec {
    pub id: u8,
    pub parent: Option<u8>,
    pub holder: u8,
    pub budget: u64,
    pub expires_at: u64,
    pub intervals: Vec<Range<u64>>,
}

#[derive(Clone)]
pub struct Token {
    pub bytes: Vec<u8>,
    /// What the client believes it holds, and signs.
    pub scope: Scope,
}

pub struct Call<'a> {
    pub token: &'a Token,
    pub holder: u8,
    pub method: Method,
    pub representation: Representation,
    /// The interval the client signs.
    pub interval: Range<u64>,
    pub headers: Vec<(&'static str, String)>,
    pub query: String,
}

pub struct World {
    pub app: Router,
    pub store: Arc<Store>,
    pub clock: Arc<TestClock>,
    pub verifier: Arc<Verifier>,
    /// A second connection, as another process would hold.
    pub admin: Mutex<Ledger>,
    pub dir: tempfile::TempDir,
}

pub fn keys(seed: u8) -> KeyPair {
    keypair_from_private_hex(&hex::encode([seed; 32])).unwrap()
}

pub fn signer(seed: u8) -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([seed; 32])
}

pub fn fingerprint(seed: u8) -> String {
    hex::encode(holder_fingerprint(&signer(seed).classical_public_key().bytes).unwrap())
}

pub fn binding() -> SessionBinding {
    SessionBinding::new([4; 32])
}

pub fn grant_key(id: u8) -> GrantKey {
    GrantKey {
        issuer: IssuerId::parse(ISSUER).unwrap(),
        namespace: Namespace::parse(NAMESPACE).unwrap(),
        grant_id: GrantId::parse(&hex::encode([id; 32])).unwrap(),
    }
}

/// Everything configured except adoption, unless `adoption` says so.
pub fn config(adoption: Adoption) -> Config {
    Config {
        adoption,
        service_id: SERVICE.into(),
        issuers: vec![TrustedIssuer {
            namespace: NAMESPACE.into(),
            label: ISSUER.into(),
            public_key: keys(1).public().to_bytes().try_into().unwrap(),
        }],
    }
}

impl World {
    pub fn new(len: usize) -> Self {
        Self::with(len, config(Adoption::qualification()))
    }

    pub fn with(len: usize, config: Config) -> Self {
        Self::with_manifests(len, config, Arc::new(NoManifests))
    }

    pub fn with_manifests(
        len: usize,
        config: Config,
        manifests: Arc<dyn mjolnir_blob_private::Manifests>,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        // `open_existing` refuses symlinks, and macOS keeps its temp dir behind one.
        let path = dir.path().canonicalize().unwrap().join("ledger");
        let admin = Ledger::open(&path).unwrap();
        let key = grant_key(9);
        admin
            .set_epoch(&key.issuer, &key.namespace, EPOCH as i64)
            .unwrap();
        let store = Store::new(len);
        let clock = Arc::new(TestClock(AtomicU64::new(NOW)));
        let verifier = Arc::new(Verifier::new(config).unwrap());
        let app = router(PrivateReads {
            namespace: NAMESPACE.into(),
            verifier: verifier.clone(),
            ledger: Ledger::open_existing(&path).unwrap(),
            manifests,
            source: store.clone(),
            clock: clock.clone(),
        });
        Self {
            app,
            store,
            clock,
            verifier,
            admin: Mutex::new(admin),
            dir,
        }
    }

    pub fn len(&self) -> u64 {
        self.store.object.len() as u64
    }

    pub fn spec(&self) -> Spec {
        Spec {
            id: 9,
            parent: None,
            holder: 2,
            budget: 1 << 40,
            expires_at: EXP,
            intervals: vec![0..self.len()],
        }
    }

    /// Register and mint.
    pub fn issue(&self, spec: &Spec) -> Token {
        let key = grant_key(spec.id);
        let parent = spec.parent.map(grant_key);
        self.admin
            .lock()
            .unwrap()
            .register_grant(&GrantRegistration {
                key,
                parent,
                ceiling: spec.budget as i64,
                epoch: EPOCH as i64,
                expires_at: spec.expires_at as i64,
                now: NOW as i64,
            })
            .unwrap();
        self.mint(spec)
    }

    pub fn mint(&self, spec: &Spec) -> Token {
        self.mint_resource(spec, None)
    }
    pub fn mint_resource(
        &self,
        spec: &Spec,
        manifest: Option<mjolnir_blob_auth::Manifest>,
    ) -> Token {
        self.build_token(spec, manifest, false)
    }
    pub fn build_token(
        &self,
        spec: &Spec,
        manifest: Option<mjolnir_blob_auth::Manifest>,
        delegate: bool,
    ) -> Token {
        let mut lines = vec![
            r#"blob_profile("mjolnir/blob-use/v1")"#.into(),
            r#"blob_aud("mjolnir-blob-holder")"#.into(),
            format!(r#"blob_service("{SERVICE}")"#),
            format!(r#"blob_ns("{NAMESPACE}")"#),
            format!(r#"blob_grant("{}")"#, hex::encode([spec.id; 32])),
            r#"blob_op("read")"#.into(),
            format!("blob_budget({})", spec.budget),
            format!("blob_epoch({EPOCH})"),
            format!("blob_exp({})", spec.expires_at),
            format!(
                r#"check if holder($fp), $fp == "{}""#,
                fingerprint(spec.holder)
            ),
            format!(
                r#"blob_root("{}")"#,
                bs58::encode(self.store.root).into_string()
            ),
            format!("blob_len({})", self.len()),
        ];
        if delegate {
            lines.push(r#"blob_delegate("1")"#.into());
        }
        if let Some(parent) = spec.parent {
            lines.push(format!(r#"blob_parent("{}")"#, hex::encode([parent; 32])));
        }
        for range in &spec.intervals {
            lines.push(format!("blob_interval({}, {})", range.start, range.end));
        }
        if let Some(m) = &manifest {
            lines.retain(|s| {
                !s.starts_with("blob_root(")
                    && !s.starts_with("blob_len(")
                    && !s.starts_with("blob_interval(")
            });
            lines.push(format!(r#"blob_manifest("{}")"#, hex::encode(m.digest())));
        }
        let token = Biscuit::builder()
            .code(lines.join(";\n") + ";")
            .unwrap()
            .build_with_key_pair(&keys(1), SymbolTable::new(), &keys(101))
            .unwrap();
        Token {
            bytes: token.to_vec().unwrap(),
            scope: Scope {
                service_id: SERVICE.into(),
                namespace: NAMESPACE.into(),
                resource: manifest.map(Resource::Manifest).unwrap_or_else(|| {
                    Resource::Object(
                        Member::new(self.store.root, self.len(), spec.intervals.clone()).unwrap(),
                    )
                }),
                budget: spec.budget,
                epoch: EPOCH,
                expires_at: spec.expires_at,
                may_delegate: delegate,
            },
        }
    }

    /// Append a check, and let the client track the narrowed scope.
    pub fn attenuate(&self, token: &Token, check: &str, narrow: impl FnOnce(&mut Scope)) -> Token {
        let biscuit = Biscuit::from(&token.bytes, keys(1).public()).unwrap();
        let block = BlockBuilder::new().code(check).unwrap();
        let mut scope = token.scope.clone();
        narrow(&mut scope);
        Token {
            bytes: biscuit
                .append_with_keypair(&keys(102), block)
                .unwrap()
                .to_vec()
                .unwrap(),
            scope,
        }
    }

    pub fn raw<'a>(&self, token: &'a Token, interval: Range<u64>) -> Call<'a> {
        let mut headers = Vec::new();
        if interval != (0..self.len()) {
            headers.push((
                "range",
                format!("bytes={}-{}", interval.start, interval.end - 1),
            ));
        }
        Call {
            token,
            holder: 2,
            method: Method::Get,
            representation: Representation::Raw,
            interval,
            headers,
            query: String::new(),
        }
    }

    pub fn proof<'a>(&self, token: &'a Token, interval: Range<u64>) -> Call<'a> {
        Call {
            query: format!(
                "?length={}&start={}&end={}",
                self.len(),
                interval.start,
                interval.end
            ),
            headers: Vec::new(),
            representation: Representation::Proof,
            ..self.raw(token, interval)
        }
    }

    /// Answer a fresh challenge and sign the read, as a real client would.
    pub fn request(&self, call: &Call<'_>) -> Request<Body> {
        let issued = self.verifier.issue_challenge(&binding(), NOW).unwrap();
        let challenge = Challenge::from_bytes(&issued.challenge).unwrap();
        let signer = signer(call.holder);
        let response = signer.respond(&challenge).unwrap();
        let scope = &call.token.scope;
        let tuple = ReadProof {
            token_identity: token_identity(&call.token.bytes),
            nonce: challenge.nonce.try_into().unwrap(),
            service_id: &scope.service_id,
            session_id: issued.session_id,
            scope_digest: scope.digest(),
            method: call.method,
            representation: call.representation,
            root: self.store.root,
            length: self.len(),
            interval: call.interval.clone(),
            budget: scope.budget,
            expires_at: scope.expires_at,
            epoch: scope.epoch,
        };
        let signature = signer
            .sign_classical(&tuple.signing_bytes())
            .unwrap()
            .bytes
            .try_into()
            .unwrap();
        let mut request = Request::builder()
            .method(match call.method {
                Method::Get => "GET",
                Method::Head => "HEAD",
            })
            .uri(self.uri(call.representation) + &call.query)
            .header(
                "authorization",
                format!("Bearer {}", encode_bearer(&call.token.bytes)),
            )
            .header(
                "mjolnir-blob-proof",
                Presentation::encode_proof(&response, &signature),
            );
        for (name, value) in &call.headers {
            request = request.header(*name, value);
        }
        request.extension(binding()).body(Body::empty()).unwrap()
    }

    pub fn uri(&self, representation: Representation) -> String {
        let root = bs58::encode(self.store.root).into_string();
        match representation {
            Representation::Raw => format!("/storage/blob/b3/{root}"),
            Representation::Proof => format!("/storage/proof/v1/b3/{root}"),
        }
    }

    pub async fn send(&self, request: Request<Body>) -> Response {
        self.app.clone().oneshot(request).await.unwrap()
    }

    pub async fn call(&self, call: &Call<'_>) -> Response {
        self.send(self.request(call)).await
    }

    pub fn account(&self, id: u8) -> Account {
        self.admin.lock().unwrap().account(&grant_key(id)).unwrap()
    }

    /// Settlement runs on a blocking thread after the body is gone.
    pub async fn settled(&self, id: u8, charged: u64) {
        eventually(|| {
            let account = self.account(id);
            account.outstanding == 0 && account.charged == charged as i64
        })
        .await;
    }

    pub fn sql(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join("ledger")).unwrap()
    }

    pub fn completions(&self) -> Vec<String> {
        self.sql()
            .prepare("SELECT completion FROM reservations ORDER BY rowid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

pub async fn eventually(check: impl Fn() -> bool) {
    for _ in 0..300 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition did not hold within three seconds");
}

pub async fn bytes(response: Response) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

/// Everything a client can observe about a refusal.
pub async fn seen(response: Response) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let status = response.status().as_u16();
    let mut headers: Vec<_> = response
        .headers()
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
        .collect();
    headers.sort();
    (status, headers, bytes(response).await)
}
