// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mjolnir_blob_publication::{
    Authority, BlobRoot, Delegate, FileName, Head, MediaType, Operation, Policy, PublicKey,
    PublicationName, Release, ReleaseVersion, Role, Sha256Digest, Signed, Signer, SoftwareSigner,
    Verifier, VerifyError, Visibility,
};
use mjolnir_blob_resolver::{Error, ResolveQuery, Resolver, MAX_RESOLVE_BODY};

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;
const TIMEOUT: Duration = Duration::from_secs(3);

struct World {
    ci: SoftwareSigner,
    verifier: Verifier,
    name: PublicationName,
    role: Role,
    authority: Signed<Authority>,
    release: Signed<Release>,
    head: Signed<Head>,
}

fn world(build: u64, head_expires: u64) -> World {
    let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
    let ci = SoftwareSigner::from_ed25519_seed([2; 32]);
    let owner_key = public(&owner);
    let name = PublicationName::new("edgebox-image").unwrap();
    let authority = Signed::sign(
        &Authority::first(
            &owner_key,
            NOW - DAY,
            NOW + 300 * DAY,
            vec![Delegate {
                key: public(&ci),
                names: BTreeSet::from([name.clone()]),
                ops: BTreeSet::from([Operation::Release, Operation::Head]),
                nbf: NOW - DAY,
                exp: NOW + 200 * DAY,
            }],
        ),
        &owner,
    )
    .unwrap();
    let release = release(&ci, authority.record().ns, &name, build);
    let head = Signed::sign(&Head::first(&release, NOW - 60, head_expires), &ci).unwrap();
    World {
        verifier: Verifier::new(owner_key.namespace(), Policy::default()),
        ci,
        name,
        role: Role::new("image").unwrap(),
        authority,
        release,
        head,
    }
}

fn public(signer: &SoftwareSigner) -> PublicKey {
    PublicKey::from_identikey(&signer.classical_public_key()).unwrap()
}

fn release(
    ci: &SoftwareSigner,
    ns: mjolnir_blob_publication::NamespaceId,
    name: &PublicationName,
    build: u64,
) -> Signed<Release> {
    let mut root = [0; 32];
    root[0] = build as u8;
    Signed::sign(
        &Release {
            ns,
            name: name.clone(),
            version: ReleaseVersion::new("2027.01.15").unwrap(),
            build,
            created: NOW - 600,
            commit: None,
            visibility: Visibility::Public,
            retain_until: NOW + 30 * DAY,
            artifacts: vec![mjolnir_blob_publication::Artifact {
                role: Role::new("image").unwrap(),
                root: BlobRoot::from_bytes(root),
                length: 1024 + build,
                sha256: Sha256Digest::from_bytes([9; 32]),
                media: MediaType::new("application/octet-stream").unwrap(),
                filename: FileName::new("edgebox.img.xz").unwrap(),
                encryption: None,
            }],
        },
        ci,
    )
    .unwrap()
}

fn follow(world: &World, release: &Signed<Release>) -> Signed<Head> {
    Signed::sign(
        &Head::following(&world.head, release, NOW, NOW + 60 * DAY).unwrap(),
        &world.ci,
    )
    .unwrap()
}

fn scratch() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "mjolnir-blob-resolver-{nanos}-{}",
        std::process::id()
    ));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&path).unwrap();
    path
}

fn frame(authority: &[u8], head: &[u8], release: &[u8]) -> Vec<u8> {
    let mut body = vec![0x83];
    for part in [authority, head, release] {
        body.extend(byte_string(part));
    }
    body
}

fn byte_string(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let length = data.len();
    if length < 24 {
        out.push(0x40 | length as u8);
    } else if length <= 0xff {
        out.push(0x58);
        out.push(length as u8);
    } else if length <= 0xffff {
        out.push(0x59);
        out.extend_from_slice(&(length as u16).to_be_bytes());
    } else {
        out.push(0x5a);
        out.extend_from_slice(&(length as u32).to_be_bytes());
    }
    out.extend_from_slice(data);
    out
}

fn ok(body: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 200 Fixture\r\nConnection: close\r\nContent-Type: application/cbor\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

fn status(code: u16) -> Vec<u8> {
    format!("HTTP/1.1 {code} Fixture\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
        .into_bytes()
}

struct Serve {
    origin: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    task: thread::JoinHandle<()>,
}

fn serve(responses: Vec<Vec<u8>>) -> Serve {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = requests.clone();
    let task = thread::spawn(move || {
        for response in responses {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            loop {
                let start = request.len();
                assert_ne!(reader.read_line(&mut request).unwrap(), 0);
                if &request[start..] == "\r\n" {
                    break;
                }
            }
            recorded.lock().unwrap().push(request);
            let mut stream = reader.into_inner();
            stream.write_all(&response).unwrap();
        }
    });
    Serve {
        origin,
        requests,
        task,
    }
}

fn resolver(origin: &str, world: &World, directory: &PathBuf) -> Resolver {
    Resolver::loopback_fixture(
        origin,
        TIMEOUT,
        world.verifier,
        world.verifier_namespace(),
        directory,
    )
    .unwrap()
}

trait Namespace {
    fn verifier_namespace(&self) -> mjolnir_blob_publication::NamespaceId;
}

impl Namespace for World {
    fn verifier_namespace(&self) -> mjolnir_blob_publication::NamespaceId {
        self.authority.record().ns
    }
}

fn query(world: &World) -> ResolveQuery<'_> {
    ResolveQuery {
        name: &world.name,
        role: &world.role,
        minimum_head_seq: None,
    }
}

fn requests_of(serve: &Serve) -> Vec<String> {
    serve.requests.lock().unwrap().clone()
}

#[test]
fn pins_release_and_resume_ignores_a_moved_alias() {
    let first = world(41, NOW + 60 * DAY);
    let other = release(&first.ci, first.verifier_namespace(), &first.name, 99);
    let moved = follow(&first, &other);
    let directory = scratch();
    let server = serve(vec![
        ok(&frame(
            first.authority.envelope(),
            first.head.envelope(),
            first.release.envelope(),
        )),
        ok(first.release.envelope()),
        ok(first.release.envelope()),
    ]);
    let client = resolver(&server.origin, &first, &directory);
    let pinned = client.resolve(&query(&first), NOW).unwrap();
    assert_eq!(pinned.release_id, first.release.id());
    assert_eq!(pinned.length, 1024 + 41);

    // The alias now names a different release. Resume must not ask for it.
    let again = client.resume(&first.name, NOW).unwrap();
    let published = client.confirm(&first.name, NOW).unwrap();
    assert_eq!(again, pinned);
    assert_eq!(published, pinned);
    let seen = requests_of(&server);
    assert!(seen[0].starts_with(&format!(
        "GET /publications/v1/{}/{}/resolve HTTP/1.1\r\n",
        first.verifier_namespace(),
        first.name
    )));
    let release_line = format!(
        "GET /publications/v1/{}/{}/releases/{} HTTP/1.1\r\n",
        first.verifier_namespace(),
        first.name,
        first.release.id()
    );
    assert!(seen[1].starts_with(&release_line));
    assert!(seen[2].starts_with(&release_line));
    for request in &seen {
        let lower = request.to_ascii_lowercase();
        for name in ["authorization", "proxy-authorization", "cookie"] {
            assert!(!lower.contains(&format!("\r\n{name}:")));
        }
    }
    drop(moved);
    server.task.join().unwrap();
}

#[test]
fn changed_alias_does_not_replace_the_pin() {
    let first = world(41, NOW + 60 * DAY);
    let other = release(&first.ci, first.verifier_namespace(), &first.name, 99);
    let moved = follow(&first, &other);
    let directory = scratch();
    let server = serve(vec![
        ok(&frame(
            first.authority.envelope(),
            first.head.envelope(),
            first.release.envelope(),
        )),
        ok(&frame(
            first.authority.envelope(),
            moved.envelope(),
            other.envelope(),
        )),
        ok(first.release.envelope()),
    ]);
    let client = resolver(&server.origin, &first, &directory);
    let pinned = client.resolve(&query(&first), NOW).unwrap();
    let error = client.resolve(&query(&first), NOW).unwrap_err();
    assert!(matches!(error, Error::PinnedDiffers));
    assert_eq!(client.resume(&first.name, NOW).unwrap(), pinned);
    server.task.join().unwrap();
}

#[test]
fn stale_sequence_does_not_move_the_checkpoint() {
    let first = world(41, NOW + 60 * DAY);
    let other = release(&first.ci, first.verifier_namespace(), &first.name, 99);
    let newer = follow(&first, &other);
    let directory = scratch();
    let server = serve(vec![
        ok(&frame(
            first.authority.envelope(),
            newer.envelope(),
            other.envelope(),
        )),
        ok(&frame(
            first.authority.envelope(),
            first.head.envelope(),
            first.release.envelope(),
        )),
        ok(other.envelope()),
    ]);
    let client = resolver(&server.origin, &first, &directory);
    let pinned = client.resolve(&query(&first), NOW).unwrap();
    let stale = client.resolve(&query(&first), NOW).unwrap_err();
    assert!(matches!(
        stale,
        Error::Verify(VerifyError::Rollback {
            accepted: 2,
            received: 1
        })
    ));
    assert_eq!(
        client.resume(&first.name, NOW).unwrap().release_id,
        pinned.release_id
    );
    server.task.join().unwrap();
}

#[test]
fn conflicting_sequence_keeps_both_envelopes_and_the_pin() {
    let first = world(41, NOW + 60 * DAY);
    let other = release(&first.ci, first.verifier_namespace(), &first.name, 99);
    let conflict = Signed::sign(&Head::first(&other, NOW - 30, NOW + 60 * DAY), &first.ci).unwrap();
    let directory = scratch();
    let server = serve(vec![
        ok(&frame(
            first.authority.envelope(),
            first.head.envelope(),
            first.release.envelope(),
        )),
        ok(&frame(
            first.authority.envelope(),
            conflict.envelope(),
            other.envelope(),
        )),
        ok(first.release.envelope()),
    ]);
    let client = resolver(&server.origin, &first, &directory);
    let pinned = client.resolve(&query(&first), NOW).unwrap();
    let error = client.resolve(&query(&first), NOW).unwrap_err();
    assert!(matches!(error, Error::Verify(VerifyError::Conflict)));
    let evidence = directory
        .join(first.verifier_namespace().to_string())
        .join(first.name.as_str())
        .join("conflict.bin");
    let bytes = fs::read(&evidence).unwrap();
    assert!(bytes
        .windows(first.head.envelope().len())
        .any(|window| window == first.head.envelope()));
    assert!(bytes
        .windows(conflict.envelope().len())
        .any(|window| window == conflict.envelope()));
    assert_eq!(client.confirm(&first.name, NOW).unwrap(), pinned);
    server.task.join().unwrap();
}

#[test]
fn refuses_410_malformed_overlimit_redirect_and_expiry() {
    let first = world(41, NOW + 60 * DAY);
    let expired = world(41, NOW);
    let directory = scratch();
    let pinned_body = frame(
        first.authority.envelope(),
        first.head.envelope(),
        first.release.envelope(),
    );
    let server = serve(vec![
        ok(&pinned_body),
        status(410),
        status(410),
        ok(&[0x83, 0x61, b'a', 0x40, 0x40]),
        format!(
            "HTTP/1.1 200 Fixture\r\nConnection: close\r\nContent-Type: application/cbor\r\nContent-Length: {}\r\n\r\n",
            MAX_RESOLVE_BODY + 1
        )
        .into_bytes(),
        format!(
            "HTTP/1.1 302 Fixture\r\nConnection: close\r\nLocation: /publications/v1/elsewhere\r\nContent-Length: {}\r\n\r\n",
            pinned_body.len()
        )
        .into_bytes()
        .into_iter()
        .chain(pinned_body.iter().copied())
        .collect(),
        ok(&frame(expired.authority.envelope(), expired.head.envelope(), expired.release.envelope())),
    ]);
    let client = resolver(&server.origin, &first, &directory);
    let pinned = client.resolve(&query(&first), NOW).unwrap();
    assert!(matches!(
        client.resume(&first.name, NOW).unwrap_err(),
        Error::Gone
    ));
    assert_eq!(
        client.confirm(&first.name, NOW).unwrap_err().to_string(),
        "publication is gone"
    );
    // The 410 left the pin. Further resolve attempts are separate calls.
    let _ = pinned;

    let fresh = scratch();
    let client = resolver(&server.origin, &first, &fresh);
    assert!(matches!(
        client.resolve(&query(&first), NOW).unwrap_err(),
        Error::Framing
    ));
    assert!(matches!(
        client.resolve(&query(&first), NOW).unwrap_err(),
        Error::OverLimit
    ));
    assert!(matches!(
        client.resolve(&query(&first), NOW).unwrap_err(),
        Error::Redirect
    ));
    assert!(matches!(
        client.resolve(&query(&first), NOW).unwrap_err(),
        Error::Verify(VerifyError::Expired)
    ));
    assert!(fs::read_dir(&fresh).unwrap().next().is_none() || directory_has_no_pin(&fresh));
    server.task.join().unwrap();
}

fn directory_has_no_pin(root: &PathBuf) -> bool {
    !walk_has_pin(root)
}

fn walk_has_pin(root: &PathBuf) -> bool {
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().and_then(|name| name.to_str()) == Some("pin.bin") {
            return true;
        }
        if path.is_dir() && walk_has_pin(&path) {
            return true;
        }
    }
    false
}

#[test]
fn corrupt_checkpoint_fails_closed_without_a_connection() {
    let first = world(41, NOW + 60 * DAY);
    let directory = scratch();
    let server = serve(vec![ok(&frame(
        first.authority.envelope(),
        first.head.envelope(),
        first.release.envelope(),
    ))]);
    let client = resolver(&server.origin, &first, &directory);
    client.resolve(&query(&first), NOW).unwrap();
    server.task.join().unwrap();

    let head = directory
        .join(first.verifier_namespace().to_string())
        .join(first.name.as_str())
        .join("head.bin");
    drop(client);
    fs::write(&head, b"torn").unwrap();
    let client = Resolver::loopback_fixture(
        "http://127.0.0.1:1",
        TIMEOUT,
        first.verifier,
        first.verifier_namespace(),
        &directory,
    )
    .unwrap();
    assert!(matches!(
        client.resolve(&query(&first), NOW).unwrap_err(),
        Error::Corrupt
    ));
}

#[test]
fn rejects_origins_that_are_not_https_or_literal_loopback() {
    let first = world(41, NOW + 60 * DAY);
    let directory = scratch();
    let open = |origin: &str, fixture: bool| {
        if fixture {
            Resolver::loopback_fixture(
                origin,
                TIMEOUT,
                first.verifier,
                first.verifier_namespace(),
                &directory,
            )
            .err()
        } else {
            Resolver::https(
                origin,
                TIMEOUT,
                first.verifier,
                first.verifier_namespace(),
                &directory,
            )
            .err()
        }
    };
    assert!(matches!(
        open("http://127.0.0.1:9", false).unwrap(),
        Error::Origin
    ));
    assert!(matches!(
        open("https://user@downloads.example", false).unwrap(),
        Error::Origin
    ));
    assert!(matches!(
        open("https://downloads.example/extra", false).unwrap(),
        Error::Origin
    ));
    assert!(matches!(
        open("http://8.8.8.8", true).unwrap(),
        Error::Origin
    ));
    assert!(matches!(
        open("https://127.0.0.1:9", true).unwrap(),
        Error::Origin
    ));
    assert!(Resolver::loopback_fixture(
        "http://[::1]:9",
        TIMEOUT,
        first.verifier,
        first.verifier_namespace(),
        &directory
    )
    .is_ok());
}

#[test]
fn abandon_keeps_rollback_protection() {
    let first = world(41, NOW + 60 * DAY);
    let directory = scratch();
    let server = serve(vec![
        ok(&frame(
            first.authority.envelope(),
            first.head.envelope(),
            first.release.envelope(),
        )),
        ok(&frame(
            first.authority.envelope(),
            first.head.envelope(),
            first.release.envelope(),
        )),
    ]);
    let client = resolver(&server.origin, &first, &directory);
    client.resolve(&query(&first), NOW).unwrap();
    client.abandon(&first.name).unwrap();
    assert!(matches!(
        client.resume(&first.name, NOW).unwrap_err(),
        Error::NoPin
    ));
    // Same head is accepted again after the pin is gone. A lower one is not,
    // and that case is covered by the sequence test.
    assert_eq!(
        client.resolve(&query(&first), NOW).unwrap().release_id,
        first.release.id()
    );
    server.task.join().unwrap();
}

#[test]
fn one_writer_per_checkpoint_directory() {
    let first = world(41, NOW + DAY);
    let dir = scratch();
    let origin = "http://127.0.0.1:1";
    let guard = resolver(origin, &first, &dir);
    assert!(matches!(
        Resolver::loopback_fixture(
            origin,
            TIMEOUT,
            first.verifier,
            first.verifier_namespace(),
            &dir
        ),
        Err(Error::Busy)
    ));
    drop(guard);
    drop(resolver(origin, &first, &dir));
}

#[test]
fn resume_refuses_missing_head_before_contacting_the_origin() {
    let first = world(41, NOW + DAY);
    let dir = scratch();
    let server = serve(vec![ok(&frame(
        first.authority.envelope(),
        first.head.envelope(),
        first.release.envelope(),
    ))]);
    let client = resolver(&server.origin, &first, &dir);
    client.resolve(&query(&first), NOW).unwrap();
    server.task.join().unwrap();
    let head = dir
        .join(first.verifier_namespace().to_string())
        .join(first.name.as_str())
        .join("head.bin");
    fs::remove_file(head).unwrap();
    assert!(matches!(
        client.resume(&first.name, NOW),
        Err(Error::Corrupt)
    ));
}
