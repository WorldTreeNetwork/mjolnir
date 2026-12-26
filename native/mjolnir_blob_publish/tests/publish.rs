//! Mock ingest and public origin on literal loopback. No live network.

use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bao_tree::io::outboard::PostOrderMemOutboard;
use bao_tree::io::sync::encode_ranges_validated;
use bao_tree::{BlockSize, ChunkNum, ChunkRanges};
use dcbor::{CBORCase, CBOR};
use mjolnir_blob_publication::{
    Artifact, Authority, BlobRoot, Delegate, FileName, Head, MediaType, NamespaceId, Operation,
    PublicKey, PublicationName, Release, ReleaseVersion, Role, Sha256Digest, Signed, Signer,
    SoftwareSigner, SourceCommit, Visibility,
};
use mjolnir_blob_publish::{execute, Command, Inputs, RunError, SignerSource, HEAD_LIFETIME};
use sha2::{Digest, Sha256};

const NOW: u64 = 1_800_000_000;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

struct World {
    authority: Vec<u8>,
    releases: HashMap<String, Vec<u8>>,
    objects: HashMap<String, Vec<u8>>,
    head: Option<Vec<u8>>,
    planted_head: Option<Vec<u8>>,
    planted_release: Option<(String, Vec<u8>)>,
    puts: u32,
    release_posts: u32,
    head_posts: u32,
    corrupt: bool,
    lose_put: bool,
    wrong_receipt: bool,
    lost_id: Option<String>,
}

fn seed(label: &str) -> [u8; 32] {
    *blake3::hash(format!("mjolnir-blob-publish/test-v1/{label}").as_bytes()).as_bytes()
}

struct Keys {
    owner: SoftwareSigner,
    ci: SoftwareSigner,
    owner_pub: PublicKey,
    ci_pub: PublicKey,
    namespace: NamespaceId,
}

fn keys() -> Keys {
    let owner = SoftwareSigner::from_ed25519_seed(seed("owner"));
    let ci = SoftwareSigner::from_ed25519_seed(seed("publisher"));
    let owner_pub = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
    let ci_pub = PublicKey::from_identikey(&ci.classical_public_key()).unwrap();
    let namespace = owner_pub.namespace();
    Keys {
        owner,
        ci,
        owner_pub,
        ci_pub,
        namespace,
    }
}

fn authority(keys: &Keys, withdraw: bool) -> Signed<Authority> {
    let mut ops: BTreeSet<Operation> = [Operation::Upload, Operation::Release, Operation::Head]
        .into_iter()
        .collect();
    if withdraw {
        ops.insert(Operation::Withdraw);
    }
    let record = Authority::first(
        &keys.owner_pub,
        NOW,
        NOW + 400 * 86_400,
        vec![Delegate {
            key: keys.ci_pub,
            names: [PublicationName::new("edgebox-image").unwrap()].into(),
            ops,
            nbf: NOW,
            exp: NOW + 90 * 86_400,
        }],
    );
    Signed::sign(&record, &keys.owner).unwrap()
}

fn sample_release(keys: &Keys, build: u64, image: &[u8]) -> (Signed<Release>, Vec<u8>, Vec<u8>) {
    let root = BlobRoot::from_bytes(*blake3::hash(image).as_bytes());
    let sha = Sha256Digest::from_bytes(Sha256::digest(image).into());
    let sum = format!("{sha}  edgebox.img.xz\n");
    let record = format!("format_version=1\ngit_commit={COMMIT}\nimage_sha256={sha}\nimage=edgebox.img.xz\nprofiles=pi\n");
    let release = Release {
        ns: keys.namespace,
        name: PublicationName::new("edgebox-image").unwrap(),
        version: ReleaseVersion::new("2027.01.15").unwrap(),
        build,
        created: NOW,
        commit: Some(COMMIT.parse::<SourceCommit>().unwrap()),
        visibility: Visibility::Public,
        retain_until: NOW + 30 * 86_400,
        artifacts: vec![
            art(
                "image",
                "edgebox.img.xz",
                "application/octet-stream",
                root,
                image.len() as u64,
                sha,
            ),
            art(
                "checksum",
                "edgebox.img.xz.sha256",
                "text/plain",
                BlobRoot::from_bytes(*blake3::hash(sum.as_bytes()).as_bytes()),
                sum.len() as u64,
                Sha256Digest::from_bytes(Sha256::digest(sum.as_bytes()).into()),
            ),
            art(
                "manifest",
                "edgebox.img.xz.manifest",
                "text/plain",
                BlobRoot::from_bytes(*blake3::hash(record.as_bytes()).as_bytes()),
                record.len() as u64,
                Sha256Digest::from_bytes(Sha256::digest(record.as_bytes()).into()),
            ),
        ],
    };
    (
        Signed::sign(&release, &keys.ci).unwrap(),
        sum.into_bytes(),
        record.into_bytes(),
    )
}

fn art(
    role: &str,
    filename: &str,
    media: &str,
    root: BlobRoot,
    length: u64,
    sha256: Sha256Digest,
) -> Artifact {
    Artifact {
        role: Role::new(role).unwrap(),
        root,
        length,
        sha256,
        media: MediaType::new(media).unwrap(),
        filename: FileName::new(filename).unwrap(),
        encryption: None,
    }
}

fn serve(world: Arc<Mutex<World>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let _ = answer(&mut stream, &world);
        }
    });
    format!("http://{addr}")
}

fn answer(stream: &mut std::net::TcpStream, world: &Mutex<World>) -> std::io::Result<()> {
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte)? == 0 {
            return Ok(());
        }
        header.push(byte[0]);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&header).into_owned();
    let mut lines = text.split("\r\n");
    let request = lines.next().unwrap_or("");
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let mut headers = HashMap::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
    }
    let length = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    if length > 0 {
        stream.read_exact(&mut body)?;
    }
    let bytes = route(method, target, &headers, &body, world);
    stream.write_all(&bytes)
}

fn route(
    method: &str,
    target: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
    world: &Mutex<World>,
) -> Vec<u8> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut world = world.lock().unwrap();
    if method == "POST" && path == "/ingest/v1/challenges" {
        let nonce = bs58::encode([if query.is_empty() { 7u8 } else { 8u8 }; 32]).into_string();
        return json(
            200,
            &format!(r#"{{"nonce":"{nonce}","expires":{}}}"#, NOW + 300),
        );
    }
    if method == "PUT" {
        if let Some(root) = path.strip_prefix("/ingest/v1/objects/") {
            let intent = headers
                .get("mjolnir-upload-intent")
                .map(String::as_str)
                .unwrap_or("");
            let signed =
                Signed::<mjolnir_blob_publication::UploadIntent>::from_text(intent).unwrap();
            assert_eq!(signed.record().root.to_string(), root);
            assert_eq!(signed.record().length, body.len() as u64);
            world.puts += 1;
            world.objects.insert(root.to_string(), body.to_vec());
            if world.lose_put {
                world.lose_put = false;
                world.lost_id = Some(signed.id().to_string());
                return vec![];
            }
            return json(201, &format!(r#"{{"intent_id":"{}"}}"#, signed.id()));
        }
    }
    if let Some(id) = path.strip_prefix("/ingest/v1/receipts/") {
        assert_eq!(method, "GET");
        assert_eq!(world.lost_id.as_deref(), Some(id));
        let proof = Signed::<mjolnir_blob_publication::UploadIntent>::from_text(
            &headers["mjolnir-receipt-proof"],
        )
        .unwrap();
        assert_eq!(proof.record().nonce.as_bytes(), &[8u8; 32]);
        let root = proof.record().root.to_string();
        let data = &world.objects[&root];
        let name = if world.wrong_receipt {
            "other"
        } else {
            proof.record().name.as_str()
        };
        let response = serde_json::json!({"namespace":proof.record().ns.to_string(),"name":name,"intent_id":id,"expires":NOW+86400,"root":root,"length":data.len(),"sha256":hex_sha(data)});
        return json(200, &response.to_string());
    }
    if method == "POST" && path == "/ingest/v1/records" {
        if let Ok(release) = Signed::<Release>::open(body) {
            world.release_posts += 1;
            world
                .releases
                .insert(release.id().to_string(), body.to_vec());
            return json(201, &format!(r#"{{"id":"{}"}}"#, release.id()));
        }
        if let Ok(head) = Signed::<Head>::open(body) {
            world.head_posts += 1;
            if let Some(planted) = world.planted_head.clone() {
                let (id, bytes) = world.planted_release.clone().unwrap();
                world.releases.insert(id, bytes);
                world.head = Some(planted);
                world.planted_head = None;
                return json(409, r#"{"error":"sequence_conflict"}"#);
            }
            world.head = Some(body.to_vec());
            return json(201, &format!(r#"{{"id":"{}"}}"#, head.id()));
        }
        return json(400, "");
    }
    if method == "GET" && path.ends_with("/resolve") {
        let Some(head) = world.head.clone() else {
            return json(404, "");
        };
        let opened = Signed::<Head>::open(&head).unwrap();
        let release = world
            .releases
            .get(&opened.record().release.to_string())
            .unwrap()
            .clone();
        return raw(
            200,
            "application/cbor",
            &bundle(&world.authority, &head, &release),
        );
    }
    if method == "GET" {
        if let Some(rest) = path.split("/releases/").nth(1) {
            let mut bits = rest.splitn(2, '/');
            let id = bits.next().unwrap();
            let file = bits.next();
            let Some(envelope) = world.releases.get(id).cloned() else {
                return json(404, "");
            };
            let Some(filename) = file else {
                return raw(200, "application/cbor", &envelope);
            };
            let release = Signed::<Release>::open(&envelope).unwrap();
            let artifact = release
                .record()
                .artifacts
                .iter()
                .find(|item| item.filename.as_str() == filename)
                .unwrap();
            let mut bytes = world
                .objects
                .get(&artifact.root.to_string())
                .unwrap()
                .clone();
            if world.corrupt && !bytes.is_empty() {
                bytes[0] ^= 0xff;
            }
            return raw(200, "application/octet-stream", &bytes);
        }
    }
    if method == "GET" && path.starts_with("/storage/proof/v1/b3/") {
        return proof_response(&world, path, query);
    }
    json(404, "")
}

fn proof_response(world: &World, path: &str, query: &str) -> Vec<u8> {
    let root = path.rsplit('/').next().unwrap();
    let data = world.objects.get(root).cloned().unwrap_or_default();
    let board = PostOrderMemOutboard::create(&data, BlockSize::from_chunk_log(4));
    assert_eq!(bs58::encode(board.root.as_bytes()).into_string(), root);
    let len = data.len() as u64;
    let mut encoded = Vec::new();
    if len != 0 {
        let ranges = ChunkRanges::from(ChunkNum(0)..ChunkNum(len.div_ceil(1024)));
        encode_ranges_validated(&data, &board, &ranges, &mut encoded).unwrap();
    }
    let start = 0u64;
    let end = len;
    let headers = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: application/vnd.mjolnir.bao-g16-v1\r\n\
         Content-Length: {}\r\n\
         Mjolnir-Blob-Root: {root}\r\n\
         Mjolnir-Blob-Length: {len}\r\n\
         Mjolnir-Blob-Interval: {start}-{end}\r\n\
         ETag: \"bao-g16-v1:{root}:{len}:{start}-{end}\"\r\n\
         Accept-Ranges: none\r\n\
         Cache-Control: private, no-store, no-transform\r\n\
         Connection: close\r\n\r\n",
        encoded.len()
    );
    let _ = query;
    let mut out = headers.into_bytes();
    out.extend(encoded);
    out
}

fn bundle(authority: &[u8], head: &[u8], release: &[u8]) -> Vec<u8> {
    let value: CBOR = CBORCase::Array(vec![
        CBOR::to_byte_string(authority),
        CBOR::to_byte_string(head),
        CBOR::to_byte_string(release),
    ])
    .into();
    value.to_cbor_data()
}

fn json(status: u16, body: &str) -> Vec<u8> {
    raw(status, "application/json", body.as_bytes())
}

fn raw(status: u16, kind: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

struct Fixture {
    dir: PathBuf,
    key: PathBuf,
    authority: PathBuf,
    image: PathBuf,
    checksum: PathBuf,
    record: PathBuf,
    origin: String,
    world: Arc<Mutex<World>>,
    namespace: String,
    keys: Keys,
}

fn fixture(withdraw: bool) -> Fixture {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "mjolnir-blob-publish-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let keys = keys();
    let signed = authority(&keys, withdraw);
    std::fs::write(dir.join("authority"), signed.envelope()).unwrap();
    let mut key = dir.join("key");
    write_secret(&mut key, &seed("publisher"));
    let image = b"edgebox-image-v1".to_vec();
    let sha = hex_sha(&image);
    std::fs::write(dir.join("edgebox.img.xz"), &image).unwrap();
    std::fs::write(
        dir.join("edgebox.img.xz.sha256"),
        format!("{sha}  edgebox.img.xz\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("edgebox.img.xz.manifest"),
        format!("format_version=1\ngit_commit={COMMIT}\nimage_sha256={sha}\nimage=edgebox.img.xz\nprofiles=pi\n"),
    )
    .unwrap();
    let world = Arc::new(Mutex::new(World {
        authority: signed.envelope().to_vec(),
        releases: HashMap::new(),
        objects: HashMap::new(),
        head: None,
        planted_head: None,
        planted_release: None,
        puts: 0,
        release_posts: 0,
        head_posts: 0,
        corrupt: false,
        lose_put: false,
        wrong_receipt: false,
        lost_id: None,
    }));
    let origin = serve(Arc::clone(&world));
    Fixture {
        key: dir.join("key"),
        authority: dir.join("authority"),
        image: dir.join("edgebox.img.xz"),
        checksum: dir.join("edgebox.img.xz.sha256"),
        record: dir.join("edgebox.img.xz.manifest"),
        dir,
        origin,
        world,
        namespace: keys.namespace.to_string(),
        keys,
    }
}

fn write_secret(path: &mut PathBuf, bytes: &[u8; 32]) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&*path)
        .unwrap();
    file.write_all(bytes).unwrap();
}

fn hex_sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn inputs<'a>(fix: &'a Fixture, execute: bool, build: u64) -> Inputs<'a> {
    let origin = if execute {
        Some(fix.origin.as_str())
    } else {
        None
    };
    Inputs {
        signer: SignerSource::KeyFile(&fix.key),
        authority: &fix.authority,
        namespace: &fix.namespace,
        name: "edgebox-image",
        version: "2027.01.15",
        build,
        commit: COMMIT,
        image: &fix.image,
        checksum: &fix.checksum,
        record: &fix.record,
        audience: "blob-ingest",
        now: NOW,
        max_artifact: 1024,
        wire_budget: 1024 * 1024,
        timeout: Duration::from_secs(3),
        loopback: true,
        execute,
        allow_lower_build: false,
        head_ttl: HEAD_LIFETIME,
        ingest: origin,
        public: origin,
    }
}

fn publish(fix: &Fixture, build: u64) -> Result<mjolnir_blob_publish::Outcome, RunError> {
    execute(Command::Publish, &inputs(fix, true, build))
}

#[test]
fn plan_does_not_accept_origins() {
    let fix = fixture(false);
    let mut job = inputs(&fix, false, 4);
    job.ingest = Some(fix.origin.as_str());
    job.public = Some(fix.origin.as_str());
    let error = execute(Command::Plan, &job).unwrap_err();
    assert!(matches!(error, RunError::Input(_)));
    assert_eq!(fix.world.lock().unwrap().puts, 0);
    let outcome = execute(Command::Plan, &inputs(&fix, false, 4)).unwrap();
    assert!(!outcome.network);
    assert!(!outcome.head_moved);
    assert_eq!(outcome.plan.as_ref().unwrap().release.record().build, 4);
    assert_eq!(
        outcome
            .plan
            .as_ref()
            .unwrap()
            .release
            .record()
            .artifacts
            .len(),
        3
    );
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn publish_advances_a_first_head_after_proofs() {
    let fix = fixture(false);
    let outcome = publish(&fix, 41).unwrap();
    assert!(outcome.network && outcome.head_moved && !outcome.stale);
    let world = fix.world.lock().unwrap();
    assert_eq!(
        (world.puts, world.release_posts, world.head_posts),
        (3, 1, 1)
    );
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn older_build_keeps_its_release_and_not_the_head() {
    let fix = fixture(false);
    let image = std::fs::read(fix.dir.join("edgebox.img.xz")).unwrap();
    let (release, sum, record) = sample_release(&fix.keys, 90, &image);
    let head = Signed::sign(&Head::first(&release, NOW, NOW + 60 * 86_400), &fix.keys.ci).unwrap();
    {
        let mut world = fix.world.lock().unwrap();
        world
            .releases
            .insert(release.id().to_string(), release.envelope().to_vec());
        world.head = Some(head.envelope().to_vec());
        for artifact in &release.record().artifacts {
            let bytes: &[u8] = match artifact.role.as_str() {
                "image" => &image,
                "checksum" => &sum,
                "manifest" => &record,
                _ => unreachable!(),
            };
            world
                .objects
                .insert(artifact.root.to_string(), bytes.to_vec());
        }
    }
    let outcome = publish(&fix, 41).unwrap();
    assert!(outcome.stale && !outcome.head_moved);
    let world = fix.world.lock().unwrap();
    assert_eq!(world.release_posts, 1);
    assert_eq!(world.head_posts, 0);
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn sequence_conflict_rechecks_and_does_not_replace_a_newer_build() {
    let fix = fixture(false);
    let image = b"newer-image".to_vec();
    let (release, _, _) = sample_release(&fix.keys, 99, &image);
    let head = Signed::sign(&Head::first(&release, NOW, NOW + 60 * 86_400), &fix.keys.ci).unwrap();
    {
        let mut world = fix.world.lock().unwrap();
        world.planted_head = Some(head.envelope().to_vec());
        world.planted_release = Some((release.id().to_string(), release.envelope().to_vec()));
        for artifact in &release.record().artifacts {
            world
                .objects
                .insert(artifact.root.to_string(), image.clone());
        }
    }
    let outcome = publish(&fix, 41).unwrap();
    assert!(outcome.stale);
    assert_eq!(fix.world.lock().unwrap().head_posts, 1);
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn a_mismatched_download_does_not_move_the_head() {
    let fix = fixture(false);
    fix.world.lock().unwrap().corrupt = true;
    let error = publish(&fix, 41).unwrap_err();
    assert!(matches!(error, RunError::Mismatch));
    assert_eq!(fix.world.lock().unwrap().head_posts, 0);
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn withdraw_right_and_bad_checksum_are_refused() {
    let fix = fixture(true);
    let error = execute(Command::Plan, &inputs(&fix, false, 4)).unwrap_err();
    assert!(matches!(error, RunError::Delegate));
    std::fs::write(fix.dir.join("edgebox.img.xz.sha256"), "00  no\n").unwrap();
    let narrow = fixture(false);
    std::fs::write(narrow.dir.join("edgebox.img.xz.sha256"), "00  no\n").unwrap();
    let error = execute(Command::Plan, &inputs(&narrow, false, 4)).unwrap_err();
    assert!(matches!(error, RunError::Input(_)));
    let shown = error.to_string();
    assert!(!shown.contains("ed25519"));
    assert!(!Path::new(&shown).exists());
    let _ = std::fs::remove_dir_all(&fix.dir);
    let _ = std::fs::remove_dir_all(&narrow.dir);
}

fn forget_bundle(fix: &Fixture) {
    for name in [
        "edgebox.img.xz",
        "edgebox.img.xz.sha256",
        "edgebox.img.xz.manifest",
    ] {
        std::fs::remove_file(fix.dir.join(name)).unwrap();
    }
}

fn renew(fix: &Fixture, build: u64) -> Result<mjolnir_blob_publish::Outcome, RunError> {
    let mut job = inputs(fix, true, build);
    job.image = Path::new("/no/such/image");
    job.checksum = Path::new("/no/such/checksum");
    job.record = Path::new("/no/such/record");
    execute(Command::Renew { check_only: false }, &job)
}

#[test]
fn renewal_without_the_old_files_does_not_sign_a_release() {
    let fix = fixture(false);
    let first = publish(&fix, 41).unwrap();
    let release_id = first.plan.as_ref().unwrap().release.id().to_string();
    forget_bundle(&fix);
    let before = fix.world.lock().unwrap().release_posts;
    let outcome = renew(&fix, 41).unwrap();
    assert!(outcome.network && outcome.head_moved);
    assert_eq!(
        outcome.plan.as_ref().unwrap().release.id().to_string(),
        release_id
    );
    assert!(outcome.summary()["release_id"].as_str().unwrap() == release_id);
    let world = fix.world.lock().unwrap();
    assert_eq!(world.release_posts, before);
    assert_eq!(world.head_posts, 2);
    assert_eq!(world.puts, 3);
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn renew_without_execute_signs_nothing_and_shows_no_release() {
    let fix = fixture(false);
    publish(&fix, 41).unwrap();
    forget_bundle(&fix);
    let mut job = inputs(&fix, false, 41);
    job.ingest = None;
    job.public = None;
    let outcome = execute(Command::Renew { check_only: false }, &job).unwrap();
    assert!(!outcome.network);
    assert!(outcome.plan.is_none());
    assert!(outcome.summary()["release_id"].is_null());
    assert_eq!(outcome.summary()["network"], "not contacted");
    let world = fix.world.lock().unwrap();
    assert_eq!(
        (world.puts, world.release_posts, world.head_posts),
        (3, 1, 1)
    );
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn expired_or_wrong_authority_does_not_move_the_head() {
    let fix = fixture(false);
    publish(&fix, 41).unwrap();
    forget_bundle(&fix);
    let mut later = inputs(&fix, true, 41);
    later.now = NOW + 91 * 86_400;
    let error = execute(Command::Renew { check_only: false }, &later).unwrap_err();
    assert!(matches!(error, RunError::Delegate | RunError::Input(_)));
    let owner = SoftwareSigner::from_ed25519_seed(seed("other-owner"));
    let owner_pub = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
    let other = Signed::sign(
        &Authority::first(
            &owner_pub,
            NOW,
            NOW + 400 * 86_400,
            vec![Delegate {
                key: fix.keys.ci_pub,
                names: [PublicationName::new("edgebox-image").unwrap()].into(),
                ops: [Operation::Upload, Operation::Release, Operation::Head]
                    .into_iter()
                    .collect(),
                nbf: NOW,
                exp: NOW + 90 * 86_400,
            }],
        ),
        &owner,
    )
    .unwrap();
    fix.world.lock().unwrap().authority = other.envelope().to_vec();
    let error = renew(&fix, 41).unwrap_err();
    assert!(matches!(error, RunError::Input(_) | RunError::Record));
    assert_eq!(fix.world.lock().unwrap().head_posts, 1);
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn lower_build_rollback_needs_confirmation_and_uses_no_local_image() {
    let fix = fixture(false);
    let older = publish(&fix, 41).unwrap();
    let older_id = older.plan.as_ref().unwrap().release.id();
    publish(&fix, 90).unwrap();
    forget_bundle(&fix);
    let mut job = inputs(&fix, true, 41);
    let refused = execute(
        Command::Rollback {
            release_id: older_id,
        },
        &job,
    )
    .unwrap_err();
    assert!(matches!(refused, RunError::Input(_)));
    assert_eq!(fix.world.lock().unwrap().head_posts, 2);
    job.allow_lower_build = true;
    let outcome = execute(
        Command::Rollback {
            release_id: older_id,
        },
        &job,
    )
    .unwrap();
    assert!(outcome.head_moved);
    assert_eq!(outcome.plan.as_ref().unwrap().release.id(), older_id);
    assert_eq!(outcome.plan.as_ref().unwrap().release.record().build, 41);
    assert_eq!(fix.world.lock().unwrap().release_posts, 2);
    assert_eq!(fix.world.lock().unwrap().head_posts, 3);
    let repeated = execute(
        Command::Rollback {
            release_id: older_id,
        },
        &job,
    )
    .unwrap();
    assert!(!repeated.head_moved);
    assert_eq!(fix.world.lock().unwrap().head_posts, 3);
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn rollback_conflict_does_not_sign_a_second_head() {
    let fix = fixture(false);
    let older = publish(&fix, 41).unwrap();
    let older_id = older.plan.as_ref().unwrap().release.id();
    publish(&fix, 90).unwrap();
    let image = b"newer-still".to_vec();
    let (release, _, _) = sample_release(&fix.keys, 120, &image);
    let head = Signed::sign(&Head::first(&release, NOW, NOW + 60 * 86_400), &fix.keys.ci).unwrap();
    {
        let mut world = fix.world.lock().unwrap();
        world.planted_head = Some(head.envelope().to_vec());
        world.planted_release = Some((release.id().to_string(), release.envelope().to_vec()));
    }
    let mut job = inputs(&fix, true, 41);
    job.allow_lower_build = true;
    let error = execute(
        Command::Rollback {
            release_id: older_id,
        },
        &job,
    )
    .unwrap_err();
    assert!(matches!(error, RunError::Input(_)));
    let world = fix.world.lock().unwrap();
    assert_eq!(world.head_posts, 3);
    let current = Signed::<Head>::open(world.head.as_ref().unwrap()).unwrap();
    assert_eq!(current.record().release, release.id());
    let _ = std::fs::remove_dir_all(&fix.dir);
}

#[test]
fn lost_put_requires_matching_recovered_receipt_before_commit() {
    for wrong in [true, false] {
        let fix = fixture(false);
        {
            let mut world = fix.world.lock().unwrap();
            world.lose_put = true;
            world.wrong_receipt = wrong;
        }
        let result = publish(&fix, 41);
        let world = fix.world.lock().unwrap();
        if wrong {
            assert!(matches!(result, Err(RunError::Mismatch)));
            assert_eq!(world.release_posts, 0);
            assert_eq!(world.head_posts, 0);
        } else {
            assert!(result.unwrap().head_moved);
            assert_eq!(world.puts, 3);
        }
        let _ = std::fs::remove_dir_all(&fix.dir);
    }
}
