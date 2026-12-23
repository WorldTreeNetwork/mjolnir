// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use mjolnir_blob_resolver::{
    publication::{
        Artifact, Authority, BlobRoot, Delegate, FileName, Head, MediaType, Operation, PublicKey,
        PublicationName, Release, ReleaseVersion, Role, Sha256Digest, Signed, Signer,
        SoftwareSigner, Visibility,
    },
    NamespaceId,
};
use sha2::{Digest, Sha256};

use super::{accept, accept_with_headers, cli, listener, stderr, success, Blob};
use super::{
    fs, mpsc, thread, Command, Duration, Output, Path, Stdio, TcpListener, TcpStream, Write, GROUP,
};

struct Publication {
    blob: Blob,
    authority: Signed<Authority>,
    head: Signed<Head>,
    release: Signed<Release>,
    delegate: SoftwareSigner,
}

impl Publication {
    fn new(valid_sha: bool) -> Self {
        let blob = Blob::new(GROUP + 7);
        let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
        let delegate = SoftwareSigner::from_ed25519_seed([2; 32]);
        let owner_key = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
        let key = PublicKey::from_identikey(&delegate.classical_public_key()).unwrap();
        let name = PublicationName::new("edgebox-image").unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let authority = Signed::sign(
            &Authority::first(
                &owner_key,
                now - 600,
                now + 3600,
                vec![Delegate {
                    key,
                    names: BTreeSet::from([name.clone()]),
                    ops: BTreeSet::from([Operation::Release, Operation::Head]),
                    nbf: now - 600,
                    exp: now + 3600,
                }],
            ),
            &owner,
        )
        .unwrap();
        let mut sha: [u8; 32] = Sha256::digest(&blob.bytes).into();
        if !valid_sha {
            sha[0] ^= 1;
        }
        let release = Signed::sign(
            &Release {
                ns: owner_key.namespace(),
                name,
                version: ReleaseVersion::new("2026.12.23").unwrap(),
                build: 1,
                created: now - 60,
                commit: None,
                visibility: Visibility::Public,
                retain_until: now + 3600,
                artifacts: vec![Artifact {
                    role: Role::new("image").unwrap(),
                    root: BlobRoot::from_bytes(*blob.board.root.as_bytes()),
                    length: blob.bytes.len() as u64,
                    sha256: Sha256Digest::from_bytes(sha),
                    media: MediaType::new("application/octet-stream").unwrap(),
                    filename: FileName::new("edgebox.img.xz").unwrap(),
                    encryption: None,
                }],
            },
            &delegate,
        )
        .unwrap();
        let head = Signed::sign(&Head::first(&release, now - 30, now + 1800), &delegate).unwrap();
        Self {
            blob,
            authority,
            head,
            release,
            delegate,
        }
    }

    fn namespace(&self) -> NamespaceId {
        self.release.record().ns
    }

    fn metadata(&self, listener: &TcpListener, suffix: &str) -> TcpStream {
        let (stream, request) = accept(listener);
        assert_eq!(
            request,
            format!(
                "GET /publications/v1/{}/{}/{suffix} HTTP/1.1",
                self.namespace(),
                self.release.record().name
            )
        );
        stream
    }

    fn resolve(&self, listener: &TcpListener) {
        self.serve_head(listener, &self.head, &self.release);
    }

    fn serve_head(&self, listener: &TcpListener, head: &Signed<Head>, release: &Signed<Release>) {
        let mut body = vec![0x83];
        for bytes in [
            self.authority.envelope(),
            head.envelope(),
            release.envelope(),
        ] {
            // A definite-length CBOR byte string in the shortest encoding.
            if let Ok(length) = u8::try_from(bytes.len()) {
                assert!(length >= 24);
                body.extend([0x58, length]);
            } else {
                body.push(0x59);
                body.extend(u16::try_from(bytes.len()).unwrap().to_be_bytes());
            }
            body.extend_from_slice(bytes);
        }
        cbor(&mut self.metadata(listener, "resolve"), &body);
    }

    fn release_request(&self, listener: &TcpListener) -> TcpStream {
        self.metadata(listener, &format!("releases/{}", self.release.id()))
    }

    fn confirm(&self, listener: &TcpListener) {
        cbor(&mut self.release_request(listener), self.release.envelope());
    }

    fn proof_request(&self, listener: &TcpListener, start: u64, end: u64) -> TcpStream {
        let (stream, request, headers) = accept_with_headers(listener);
        assert_eq!(request, self.blob.request(start, end));
        let release_headers: Vec<_> = headers
            .iter()
            .filter_map(|header| {
                let (name, value) = header.split_once(':')?;
                name.eq_ignore_ascii_case("Mjolnir-Release-Id")
                    .then_some(value.trim())
            })
            .collect();
        assert_eq!(release_headers, [self.release.id().to_string()]);
        stream
    }

    fn proof(&self, listener: &TcpListener, start: u64, end: u64) {
        self.blob.respond(
            &mut self.proof_request(listener, start, end),
            start,
            end,
            false,
        );
    }

    fn command(&self, action: &str, root: &Path, origin: &str) -> Command {
        let mut command = cli();
        command.args([
            action,
            "--namespace",
            &self.namespace().to_string(),
            "--name",
            "edgebox-image",
            "--origin",
            origin,
            "--allow-loopback-fixture",
            "--timeout-seconds",
            "2",
        ]);
        command.arg("--state-dir").arg(root.join("state"));
        command
    }

    fn fetch(&self, root: &Path, origin: &str) -> Command {
        let mut command = self.command("fetch-publication", root, origin);
        command.args([
            "--role",
            "image",
            "--window-bytes",
            &GROUP.to_string(),
            "--wire-budget",
            &(4 * GROUP).to_string(),
        ]);
        command.arg("--output").arg(root.join("image"));
        command
    }

    fn newer_head(&self) -> (Signed<Head>, Signed<Release>) {
        let mut record = self.release.record().clone();
        record.build += 1;
        let release = Signed::sign(&record, &self.delegate).unwrap();
        let previous = self.head.record();
        let head = Signed::sign(
            &Head::following(&self.head, &release, previous.issued + 1, previous.expires).unwrap(),
            &self.delegate,
        )
        .unwrap();
        (head, release)
    }
}

fn cbor(stream: &mut TcpStream, body: &[u8]) {
    write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/cbor\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
    stream.write_all(body).unwrap();
}

fn gone(stream: &mut TcpStream) {
    stream
        .write_all(b"HTTP/1.1 410 Gone\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
}

fn reject(result: Output, expected: &str, listener: &TcpListener, root: &Path) {
    assert!(!result.status.success());
    assert!(stderr(&result).contains(expected), "{}", stderr(&result));
    assert!(!root.join("image").exists());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn interrupted_publication_resumes_only_gaps_and_abandon_preserves_head() {
    let signed = Publication::new(true);
    let root = tempfile::tempdir().unwrap();
    let (listener, origin) = listener();
    let (finished, resume) = mpsc::channel();
    let (advanced_head, advanced_release) = signed.newer_head();
    thread::scope(|scope| {
        let mut child = signed
            .fetch(root.path(), &origin)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let server = scope.spawn(|| {
            signed.resolve(&listener);
            signed.confirm(&listener);
            signed.proof(&listener, 0, GROUP);
            let blocked = signed.proof_request(&listener, GROUP, GROUP + 7);
            finished.send(()).unwrap();
            blocked
        });
        resume.recv_timeout(Duration::from_secs(10)).unwrap();
        let blocked = server.join().unwrap();
        let abandon = signed
            .command("abandon-pin", root.path(), &origin)
            .output()
            .unwrap();
        assert!(!abandon.status.success());
        assert!(stderr(&abandon).contains("checkpoint directory already in use"));
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        drop(blocked);
        assert!(!root.path().join("image").exists());

        let server = scope.spawn(|| {
            signed.confirm(&listener);
            signed.proof(&listener, GROUP, GROUP + 7);
            assert!(!root.path().join("image").exists());
            signed.confirm(&listener);
            // A subsequent explicit abandon allows the newer head to be resolved.
            signed.serve_head(&listener, &advanced_head, &advanced_release);
            gone(&mut signed.metadata(&listener, &format!("releases/{}", advanced_release.id())));
            signed.resolve(&listener);
        });
        success(signed.fetch(root.path(), &origin).output().unwrap());
        assert_eq!(
            fs::read(root.path().join("image")).unwrap(),
            signed.blob.bytes
        );
        fs::remove_file(root.path().join("image")).unwrap();

        for expected in ["publication is gone", "rollback"] {
            success(
                signed
                    .command("abandon-pin", root.path(), &origin)
                    .output()
                    .unwrap(),
            );
            let result = signed.fetch(root.path(), &origin).output().unwrap();
            assert!(!result.status.success());
            let message = stderr(&result);
            assert!(message.contains(expected), "{message}");
        }
        server.join().unwrap();
    });
}

#[test]
fn publication_withdrawal_stops_proofs_publication_and_future_resume() {
    for during_proof in [true, false] {
        let signed = Publication::new(true);
        let root = tempfile::tempdir().unwrap();
        let (listener, origin) = listener();
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                signed.resolve(&listener);
                signed.confirm(&listener);
                if during_proof {
                    gone(&mut signed.proof_request(&listener, 0, GROUP));
                } else {
                    signed.proof(&listener, 0, GROUP);
                    signed.proof(&listener, GROUP, GROUP + 7);
                    assert!(!root.path().join("image").exists());
                    gone(&mut signed.release_request(&listener));
                }
            });
            let result = signed.fetch(root.path(), &origin).output().unwrap();
            server.join().unwrap();
            let expected = if during_proof {
                "HTTP status 410"
            } else {
                "publication is gone"
            };
            reject(result, expected, &listener, root.path());

            let server = scope.spawn(|| gone(&mut signed.release_request(&listener)));
            let result = signed.fetch(root.path(), &origin).output().unwrap();
            server.join().unwrap();
            reject(result, "publication is gone", &listener, root.path());
        });
    }
}

#[test]
fn signed_sha_mismatch_and_immutable_release_mismatch_leave_no_output() {
    let signed = Publication::new(false);
    let (_, other_release) = signed.newer_head();
    let root = tempfile::tempdir().unwrap();
    let (listener, origin) = listener();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            signed.resolve(&listener);
            signed.confirm(&listener);
            signed.proof(&listener, 0, GROUP);
            signed.proof(&listener, GROUP, GROUP + 7);
        });
        let result = signed.fetch(root.path(), &origin).output().unwrap();
        server.join().unwrap();
        reject(result, "signed SHA-256", &listener, root.path());

        let server = scope.spawn(|| {
            cbor(
                &mut signed.release_request(&listener),
                other_release.envelope(),
            )
        });
        let result = signed.fetch(root.path(), &origin).output().unwrap();
        server.join().unwrap();
        reject(result, "release ID does not match", &listener, root.path());
    });
}

#[test]
fn minimum_head_sequence_rejects_first_contact() {
    let signed = Publication::new(true);
    let root = tempfile::tempdir().unwrap();
    let (listener, origin) = listener();
    thread::scope(|scope| {
        let server = scope.spawn(|| signed.resolve(&listener));
        let result = signed
            .fetch(root.path(), &origin)
            .args(["--minimum-head-seq", "2"])
            .output()
            .unwrap();
        server.join().unwrap();
        reject(result, "below the required minimum", &listener, root.path());
    });
}

#[test]
fn cleartext_requires_literal_loopback_and_private_state() {
    use std::os::unix::fs::PermissionsExt;

    let signed = Publication::new(true);
    let root = tempfile::tempdir().unwrap();
    let (listener, origin) = listener();
    let hostname = origin.replace("127.0.0.1", "localhost");
    let result = signed.fetch(root.path(), &hostname).output().unwrap();
    reject(result, "invalid publication origin", &listener, root.path());

    fs::set_permissions(root.path().join("state"), fs::Permissions::from_mode(0o755)).unwrap();
    let result = signed.fetch(root.path(), &origin).output().unwrap();
    reject(
        result,
        "state directory must be private",
        &listener,
        root.path(),
    );
}
