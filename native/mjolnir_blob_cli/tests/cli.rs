// SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use bao_tree::io::{outboard::PostOrderMemOutboard, sync::encode_ranges_validated};
use bao_tree::{BlockSize, ChunkNum, ChunkRanges};
use mjolnir_blob_transfer::{Interval, GROUP, MAX_INTERVAL};

#[cfg(feature = "mesh")]
mod mesh;
mod publication;

struct Blob {
    bytes: Vec<u8>,
    board: PostOrderMemOutboard,
    root: String,
}

impl Blob {
    fn new(len: u64) -> Self {
        let bytes: Vec<u8> = (0..len).map(|i| ((i ^ (i >> 7)) % 251) as u8).collect();
        let board = PostOrderMemOutboard::create(&bytes, BlockSize::from_chunk_log(4));
        let root = bs58::encode(board.root.as_bytes()).into_string();
        Self { bytes, board, root }
    }

    fn pin(&self, command: &mut Command) {
        command.args([
            "--root",
            &self.root,
            "--length",
            &self.bytes.len().to_string(),
        ]);
    }

    fn fetch(&self, output: &Path, origin: &str, budget: u64) -> Command {
        let mut command = cli();
        command.arg("fetch");
        self.pin(&mut command);
        command.args(["--origin", origin, "--wire-budget", &budget.to_string()]);
        command.args(["--timeout-seconds", "2", "--retries", "0"]);
        command.arg("--output").arg(output);
        command
    }

    fn body(&self, start: u64, end: u64) -> Vec<u8> {
        let ranges = ChunkRanges::from(ChunkNum(start / 1024)..ChunkNum(end.div_ceil(1024)));
        let mut body = Vec::new();
        encode_ranges_validated(self.bytes.as_slice(), &self.board, &ranges, &mut body).unwrap();
        body
    }

    fn request(&self, start: u64, end: u64) -> String {
        format!(
            "GET /storage/proof/v1/b3/{}?length={}&start={start}&end={end} HTTP/1.1",
            self.root,
            self.bytes.len()
        )
    }

    fn respond(&self, stream: &mut TcpStream, start: u64, end: u64, corrupt: bool) {
        let mut body = self.body(start, end);
        if corrupt {
            *body.last_mut().unwrap() ^= 1;
        }
        let root = &self.root;
        let len = self.bytes.len();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\
             Content-Type: application/vnd.mjolnir.bao-g16-v1\r\n\
             Content-Length: {}\r\nMjolnir-Blob-Root: {root}\r\n\
             Mjolnir-Blob-Length: {len}\r\nMjolnir-Blob-Interval: {start}-{end}\r\n\
             ETag: \"bao-g16-v1:{root}:{len}:{start}-{end}\"\r\n\
             Accept-Ranges: none\r\nCache-Control: private, no-store, no-transform\r\n\r\n",
            body.len(),
        )
        .unwrap();
        // Budget rejection or proof rejection can close the connection early.
        let _ = stream.write_all(&body);
    }
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mjolnir-blob"))
}

fn listener() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    (listener, origin)
}

fn accept(listener: &TcpListener) -> (TcpStream, String) {
    let (stream, request, _) = accept_with_headers(listener);
    (stream, request)
}

fn accept_with_headers(listener: &TcpListener) -> (TcpStream, String, Vec<String>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("fixture did not receive request: {err}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&mut stream);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        assert_ne!(reader.read_line(&mut header).unwrap(), 0);
        if header == "\r\n" {
            break;
        }
        headers.push(header.trim_end().to_owned());
    }
    (stream, request.trim_end().to_owned(), headers)
}

fn proof(blob: Arc<Blob>, ranges: Vec<(Interval, bool)>) -> (String, thread::JoinHandle<()>) {
    let (listener, origin) = listener();
    let fixture = thread::spawn(move || {
        for (Interval { start, end }, corrupt) in ranges {
            let (mut stream, request) = accept(&listener);
            assert_eq!(request, blob.request(start, end));
            blob.respond(&mut stream, start, end, corrupt);
        }
    });
    (origin, fixture)
}

fn success(result: Output) {
    assert!(result.status.success(), "{}", stderr(&result));
}

fn stderr(result: &Output) -> String {
    String::from_utf8_lossy(&result.stderr).into_owned()
}

#[test]
fn killed_process_resumes_gaps_and_rechecks_disk() {
    for (mutate, hard_kill) in [(false, false), (true, true)] {
        let len = MAX_INTERVAL + 7;
        let blob = Arc::new(Blob::new(len));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image");
        let (fixture, origin) = listener();
        let (ready, second_request) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let server_blob = Arc::clone(&blob);
        let server = thread::spawn(move || {
            let (mut stream, request) = accept(&fixture);
            assert_eq!(request, server_blob.request(0, MAX_INTERVAL));
            server_blob.respond(&mut stream, 0, MAX_INTERVAL, false);
            let (_stream, request) = accept(&fixture);
            assert_eq!(request, server_blob.request(MAX_INTERVAL, len));
            ready.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        let mut child = blob
            .fetch(&path, &origin, len + 8 * GROUP)
            .arg("--allow-loopback-fixture")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        second_request
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        if hard_kill {
            child.kill().unwrap();
            assert!(!child.wait_with_output().unwrap().status.success());
        } else {
            assert!(Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status()
                .unwrap()
                .success());
            let result = child.wait_with_output().unwrap();
            assert_eq!(result.status.code(), Some(130), "{}", stderr(&result));
        }
        release.send(()).unwrap();
        server.join().unwrap();
        assert!(!path.exists());

        let last = (
            Interval {
                start: MAX_INTERVAL,
                end: len,
            },
            false,
        );
        let mut requests = vec![last];
        if mutate {
            let part = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|candidate| candidate.extension().is_some_and(|ext| ext == "part"))
                .unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(part)
                .unwrap()
                .write_all_at(&[0xff], 0)
                .unwrap();
            requests.insert(
                0,
                (
                    Interval {
                        start: 0,
                        end: GROUP,
                    },
                    false,
                ),
            );
        }
        let (origin, server) = proof(Arc::clone(&blob), requests);
        success(
            blob.fetch(&path, &origin, 2 * GROUP)
                .arg("--allow-loopback-fixture")
                .output()
                .unwrap(),
        );
        server.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), blob.bytes);
        let mut verify = cli();
        verify.arg("verify");
        blob.pin(&mut verify);
        success(verify.arg(&path).output().unwrap());
    }
}

#[test]
fn range_failover_requires_fresh_proofs_and_charges_corruption() {
    let blob = Arc::new(Blob::new(3 * GROUP + 7));
    let interval = Interval {
        start: GROUP,
        end: 2 * GROUP,
    };
    let body_len = blob.body(interval.start, interval.end).len() as u64;
    for sufficient in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slice");
        let (bad, bad_server) = proof(Arc::clone(&blob), vec![(interval, true)]);
        let (good, good_server) = proof(Arc::clone(&blob), vec![(interval, false)]);
        let budget = if sufficient { 2 * body_len } else { body_len };
        let result = blob
            .fetch(&path, &bad, budget)
            .args([
                "--allow-loopback-fixture",
                "--origin",
                &good,
                "--range",
                &format!("{GROUP}:{}", 2 * GROUP),
            ])
            .output()
            .unwrap();
        bad_server.join().unwrap();
        good_server.join().unwrap();
        if sufficient {
            assert!(stderr(&result).contains("published verified range"));
            success(result);
            assert_eq!(
                fs::read(path).unwrap(),
                blob.bytes[GROUP as usize..2 * GROUP as usize]
            );
        } else {
            assert!(!result.status.success());
            assert!(stderr(&result).contains("wire budget reservation failed"));
            assert!(!path.exists());
        }
    }
}

#[test]
fn rolling_aliases_and_redirects_are_excluded() {
    let blob = Blob::new(GROUP);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    let (fixture, origin) = listener();
    let no_fixture = blob.fetch(&path, &origin, GROUP).output().unwrap();
    assert!(!no_fixture.status.success());
    assert!(stderr(&no_fixture).contains("invalid gateway origin"));
    let with_alias_path = blob
        .fetch(&path, &format!("{origin}/latest"), GROUP)
        .arg("--allow-loopback-fixture")
        .output()
        .unwrap();
    assert!(!with_alias_path.status.success());
    let result = cli()
        .args([
            "fetch",
            "--root",
            "latest",
            "--length",
            "16384",
            "--wire-budget",
            "16384",
            "--allow-loopback-fixture",
            "--origin",
            &origin,
            "--output",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(stderr(&result).contains("expected a base58-encoded 32-byte root"));
    assert_eq!(
        fixture.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    let request = blob.request(0, GROUP);
    let (alias_listener, alias_origin) = listener();
    let server = thread::spawn(move || {
        let (mut stream, actual) = accept(&fixture);
        assert_eq!(actual, request);
        write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: {alias_origin}/latest\r\nContent-Length: 0\r\n\r\n"
        )
        .unwrap();
    });
    let result = blob
        .fetch(&path, &origin, GROUP)
        .arg("--allow-loopback-fixture")
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(!result.status.success());
    assert!(stderr(&result).contains("unexpected HTTP status 302"));
    assert_eq!(
        alias_listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(!path.exists());
}

#[test]
fn range_does_not_reuse_whole_download_journal() {
    use mjolnir_blob_sink::{Options, SparseSink};
    use mjolnir_blob_transfer::Pin;

    let blob = Arc::new(Blob::new(2 * GROUP + 7));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    let pin = Pin {
        root: *blob.board.root.as_bytes(),
        len: blob.bytes.len() as u64,
    };
    let interval = Interval {
        start: GROUP,
        end: pin.len,
    };
    let (sink, _) = SparseSink::open(&path, pin, Options::default()).unwrap();
    let body = blob.body(interval.start, interval.end);
    sink.receive(interval.start, interval.end, body.as_slice())
        .unwrap();
    drop(sink);

    let (origin, server) = proof(Arc::clone(&blob), vec![(interval, false)]);
    let range = format!("{}:{}", interval.start, interval.end);
    let result = blob
        .fetch(&path, &origin, 0)
        .args(["--allow-loopback-fixture", "--range", &range])
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(!result.status.success());
    assert!(stderr(&result).contains("wire budget reservation failed"));
    assert!(!path.exists());

    let (origin, server) = proof(Arc::clone(&blob), vec![(interval, false)]);
    success(
        blob.fetch(&path, &origin, body.len() as u64)
            .args(["--allow-loopback-fixture", "--range", &range])
            .output()
            .unwrap(),
    );
    server.join().unwrap();
    assert_eq!(fs::read(path).unwrap(), blob.bytes[GROUP as usize..]);
}

#[test]
fn small_windows_cover_the_tail_without_widening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windowed");
    let blob = Arc::new(Blob::new(GROUP + 5));
    let (origin, server) = proof(
        blob.clone(),
        vec![
            (
                Interval {
                    start: 0,
                    end: GROUP,
                },
                false,
            ),
            (
                Interval {
                    start: GROUP,
                    end: GROUP + 5,
                },
                false,
            ),
        ],
    );
    let result = blob
        .fetch(&path, &origin, 2 * GROUP)
        .args(["--allow-loopback-fixture", "--window-bytes", "16384"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stderr(&result));
    server.join().unwrap();
    assert_eq!(std::fs::read(path).unwrap(), blob.bytes);
}

#[cfg(not(feature = "mesh"))]
#[test]
fn mesh_command_is_absent_from_default_build() {
    let help = cli().arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(!String::from_utf8_lossy(&help.stdout).contains("fetch-mesh"));
}
