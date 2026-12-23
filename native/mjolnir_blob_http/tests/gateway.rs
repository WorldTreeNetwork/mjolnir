// SPDX-License-Identifier: MIT OR Apache-2.0

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use bao_tree::io::outboard::PostOrderMemOutboard;
use bao_tree::io::sync::encode_ranges_validated;
use bao_tree::{BlockSize, ChunkNum, ChunkRanges};
use mjolnir_blob_http::{FetchError, HttpSource};
use mjolnir_blob_transfer::{DecodeError, GroupSink, Interval, Pin, SinkReject, WireBudget, GROUP};

const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Sink {
    groups: Vec<(u64, Vec<u8>)>,
    reject: bool,
}

impl GroupSink for Sink {
    fn write_group(&mut self, offset: u64, group: &[u8]) -> Result<(), SinkReject> {
        if self.reject {
            return Err(SinkReject);
        }
        self.groups.push((offset, group.to_vec()));
        Ok(())
    }
}

struct Proof {
    pin: Pin,
    window: Interval,
    data: Vec<u8>,
    encoded: Vec<u8>,
}

impl Proof {
    fn new(len: u64, start: u64, end: u64) -> Self {
        let data: Vec<u8> = (0..len).map(|i| ((i ^ (i >> 7)) % 251) as u8).collect();
        let board = PostOrderMemOutboard::create(&data, BlockSize::from_chunk_log(4));
        let pin = Pin {
            root: *board.root.as_bytes(),
            len,
        };
        let mut encoded = Vec::new();
        if len != 0 {
            let ranges = ChunkRanges::from(ChunkNum(start / 1024)..ChunkNum(end.div_ceil(1024)));
            encode_ranges_validated(data.as_slice(), &board, &ranges, &mut encoded).unwrap();
        }
        Self {
            pin,
            window: Interval { start, end },
            data,
            encoded,
        }
    }

    fn headers(&self, length: usize) -> String {
        let root = bs58::encode(self.pin.root).into_string();
        let len = self.pin.len;
        let Interval { start, end } = self.window;
        format!(
            "Content-Type: application/vnd.mjolnir.bao-g16-v1\r\n\
             Content-Length: {length}\r\n\
             Mjolnir-Blob-Root: {root}\r\n\
             Mjolnir-Blob-Length: {len}\r\n\
             Mjolnir-Blob-Interval: {start}-{end}\r\n\
             ETag: \"bao-g16-v1:{root}:{len}:{start}-{end}\"\r\n\
             Accept-Ranges: none\r\n\
             Cache-Control: private, no-store, no-transform\r\n"
        )
    }

    fn request_line(&self) -> String {
        let root = bs58::encode(self.pin.root).into_string();
        let len = self.pin.len;
        let Interval { start, end } = self.window;
        format!("GET /storage/proof/v1/b3/{root}?length={len}&start={start}&end={end} HTTP/1.1\r\n")
    }
}

fn mock(
    timeout: Duration,
    respond: impl FnOnce(TcpStream) + Send + 'static,
) -> (HttpSource, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let source = HttpSource::loopback_fixture(
        &format!("http://{}", listener.local_addr().unwrap()),
        timeout,
    )
    .unwrap();
    let task = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut reader = BufReader::new(&stream);
        let mut request = String::new();
        loop {
            let previous = request.len();
            assert_ne!(reader.read_line(&mut request).unwrap(), 0);
            if &request[previous..] == "\r\n" {
                break;
            }
        }
        respond(stream);
        request
    });
    (source, task)
}

fn response(head: String, body: Vec<u8>) -> (HttpSource, thread::JoinHandle<String>) {
    mock(TIMEOUT, move |mut stream| {
        let mut bytes = head.into_bytes();
        bytes.extend(body);
        let _ = stream.write_all(&bytes);
    })
}

fn head(status: u16, headers: &str) -> String {
    format!("HTTP/1.1 {status} Fixture\r\nConnection: close\r\n{headers}\r\n")
}

#[test]
fn streams_pinned_window_and_empty_proof() {
    for proof in [
        Proof::new(3 * GROUP + 7, GROUP, 3 * GROUP + 7),
        Proof::new(0, 0, 0),
    ] {
        let length = proof.encoded.len();
        let (source, task) = response(head(200, &proof.headers(length)), proof.encoded.clone());
        let mut sink = Sink::default();
        let budget = WireBudget::new(length as u64);
        source
            .fetch(&proof.pin, proof.window, &budget, &mut sink)
            .unwrap();
        let request = task.join().unwrap().to_ascii_lowercase();
        assert!(request.starts_with(&proof.request_line().to_ascii_lowercase()));
        assert!(request.contains("\r\naccept-encoding: identity\r\n"));
        for name in ["authorization", "proxy-authorization", "cookie", "range"] {
            assert!(!request.contains(&format!("\r\n{name}:")));
        }
        let expected: Vec<_> = proof.data[proof.window.start as usize..proof.window.end as usize]
            .chunks(GROUP as usize)
            .enumerate()
            .map(|(i, bytes)| (proof.window.start + i as u64 * GROUP, bytes.to_vec()))
            .collect();
        assert_eq!(sink.groups, expected);
        assert_eq!(budget.charged(), length as u64);
        assert_eq!(budget.reserved(), 0);
    }
}

#[test]
fn rejects_status_fallback_and_bad_metadata_without_consuming_body() {
    let proof = Proof::new(2 * GROUP, GROUP, 2 * GROUP);
    let valid = proof.headers(proof.encoded.len());
    let responses = [
        head(302, "Location: /redirected\r\nContent-Length: 0\r\n"),
        head(206, &valid),
        head(404, &valid),
        head(
            200,
            &format!(
                "Content-Type: application/octet-stream\r\nContent-Length: {}\r\n",
                proof.data.len()
            ),
        ),
        head(
            200,
            &valid.replace("Mjolnir-Blob-Length: 32768", "Mjolnir-Blob-Length: 32769"),
        ),
        head(
            200,
            &valid.replace(
                "Mjolnir-Blob-Interval: 16384-32768",
                "Mjolnir-Blob-Interval: 0-32768",
            ),
        ),
        head(200, &valid.replace("ETag: \"", "ETag: W/\"")),
        head(200, &format!("{valid}Mjolnir-Blob-Root: duplicate\r\n")),
        head(200, &format!("{valid}Content-Encoding: gzip\r\n")),
        head(200, &format!("{valid}Content-Range: bytes 0-1/2\r\n")),
        head(200, &format!("{valid}Transfer-Encoding: chunked\r\n")),
    ];
    for (index, headers) in responses.into_iter().enumerate() {
        let (source, task) = response(headers, proof.encoded.clone());
        let budget = WireBudget::new(u64::MAX);
        let mut sink = Sink::default();
        let error = source
            .fetch(&proof.pin, proof.window, &budget, &mut sink)
            .unwrap_err();
        match index {
            0..=2 => assert!(
                matches!(error, FetchError::Status(302 | 206 | 404)),
                "{error:?}"
            ),
            _ => assert!(
                matches!(error, FetchError::Metadata(_) | FetchError::Transport),
                "{error:?}"
            ),
        }
        task.join().unwrap();
        assert!(sink.groups.is_empty());
        assert_eq!(budget.charged(), 0);
        assert_eq!(budget.reserved(), 0);
    }
}

#[test]
fn charges_corruption_truncation_sink_failure_and_retry() {
    let proof = Proof::new(GROUP, 0, GROUP);
    let budget = WireBudget::new(3 * GROUP + 17);
    let mut corrupt = proof.encoded.clone();
    corrupt[0] ^= 1;
    for (body, reject, charge) in [
        (corrupt, false, GROUP),
        (proof.encoded[..17].to_vec(), false, 17),
        (proof.encoded.clone(), true, GROUP),
    ] {
        let previous = budget.charged();
        let (source, task) = response(head(200, &proof.headers(GROUP as usize)), body);
        let mut sink = Sink {
            reject,
            ..Sink::default()
        };
        let error = source
            .fetch(&proof.pin, proof.window, &budget, &mut sink)
            .unwrap_err();
        if reject {
            assert!(matches!(error, FetchError::Decode(DecodeError::Sink)));
        } else {
            assert!(matches!(error, FetchError::Decode(DecodeError::Hash)));
        }
        task.join().unwrap();
        assert!(sink.groups.is_empty());
        assert_eq!(budget.charged() - previous, charge);
        assert_eq!(budget.reserved(), 0);
    }

    for succeeds in [true, false] {
        let (source, task) = response(
            head(200, &proof.headers(GROUP as usize)),
            proof.encoded.clone(),
        );
        let mut sink = Sink::default();
        let result = source.fetch(&proof.pin, proof.window, &budget, &mut sink);
        if succeeds {
            result.unwrap();
            assert_eq!(sink.groups.len(), 1);
        } else {
            assert!(matches!(result, Err(FetchError::Budget(_))));
            assert!(sink.groups.is_empty());
        }
        task.join().unwrap();
        assert_eq!(budget.charged(), 3 * GROUP + 17);
        assert_eq!(budget.reserved(), 0);
    }
}

#[test]
fn charges_trailing_byte_after_verified_group() {
    let proof = Proof::new(7, 0, 7);
    let (source, task) = response(
        head(200, &proof.headers(8)),
        [proof.encoded, vec![42]].concat(),
    );
    let budget = WireBudget::new(8);
    let mut sink = Sink::default();
    assert!(matches!(
        source.fetch(&proof.pin, proof.window, &budget, &mut sink),
        Err(FetchError::Decode(DecodeError::Trailing))
    ));
    task.join().unwrap();
    assert_eq!(sink.groups, vec![(0, proof.data)]);
    assert_eq!(budget.charged(), 8);
    assert_eq!(budget.reserved(), 0);
}

#[test]
fn times_out_after_consuming_partial_proof() {
    let proof = Proof::new(GROUP, 0, GROUP);
    let headers = head(200, &proof.headers(GROUP as usize));
    let bytes = proof.encoded[..17].to_vec();
    let (release, wait) = std::sync::mpsc::channel();
    let (source, task) = mock(Duration::from_millis(250), move |mut stream| {
        stream.write_all(headers.as_bytes()).unwrap();
        stream.write_all(&bytes).unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    });
    let budget = WireBudget::new(GROUP);
    let mut sink = Sink::default();
    let result = source.fetch(&proof.pin, proof.window, &budget, &mut sink);
    release.send(()).unwrap();
    task.join().unwrap();
    assert!(matches!(result, Err(FetchError::Timeout)), "{result:?}");
    assert!(sink.groups.is_empty());
    assert_eq!(budget.charged(), 17);
    assert_eq!(budget.reserved(), 0);
}

#[test]
fn rejects_insecure_or_ambiguous_origins() {
    for origin in [
        "http://127.0.0.1",
        "https://user:token@127.0.0.1",
        "https://127.0.0.1/path",
        "https://127.0.0.1/?token=foo",
        "https://127.0.0.1/#fragment",
    ] {
        assert!(matches!(
            HttpSource::new(origin, TIMEOUT),
            Err(FetchError::Origin)
        ));
    }
    for origin in ["http://localhost", "http://192.0.2.1", "https://127.0.0.1"] {
        assert!(matches!(
            HttpSource::loopback_fixture(origin, TIMEOUT),
            Err(FetchError::Origin)
        ));
    }
    HttpSource::loopback_fixture("http://[::1]:1234", TIMEOUT).unwrap();
}

#[test]
fn gives_sink_first_group_before_the_gateway_sends_the_second() {
    struct SignalingSink {
        first: std::sync::mpsc::Sender<()>,
        offsets: Vec<u64>,
    }

    impl GroupSink for SignalingSink {
        fn write_group(&mut self, offset: u64, _: &[u8]) -> Result<(), SinkReject> {
            if self.offsets.is_empty() {
                self.first.send(()).map_err(|_| SinkReject)?;
            }
            self.offsets.push(offset);
            Ok(())
        }
    }

    let proof = Proof::new(2 * GROUP, 0, 2 * GROUP);
    let length = proof.encoded.len();
    let headers = head(200, &proof.headers(length));
    let (first, sent_to_sink) = std::sync::mpsc::channel();
    let (source, task) = mock(TIMEOUT, move |mut stream| {
        // One parent pair precedes the leaves of this two-group proof.
        let (prefix, remainder) = proof.encoded.split_at(64 + GROUP as usize);
        stream.write_all(headers.as_bytes()).unwrap();
        stream.write_all(prefix).unwrap();
        sent_to_sink.recv_timeout(TIMEOUT).unwrap();
        stream.write_all(remainder).unwrap();
    });
    let mut sink = SignalingSink {
        first,
        offsets: Vec::new(),
    };
    let budget = WireBudget::new(length as u64);
    source
        .fetch(&proof.pin, proof.window, &budget, &mut sink)
        .unwrap();
    task.join().unwrap();
    assert_eq!(sink.offsets, vec![0, GROUP]);
    assert_eq!(budget.charged(), length as u64);
}

#[test]
fn release_withdrawal_has_no_root_only_fallback() {
    let proof = Proof::new(32, 0, 32);
    let (source, task) = response(head(410, "Content-Length: 0\r\n"), vec![]);
    let release = [42; 32];
    let mut sink = Sink::default();
    let result = source.for_release(&release).fetch(
        &proof.pin,
        proof.window,
        &WireBudget::new(32),
        &mut sink,
    );
    assert!(matches!(result, Err(FetchError::Status(410))));
    assert!(sink.groups.is_empty());
    let request = task.join().unwrap();
    let id = bs58::encode(release).into_string();
    let values: Vec<_> = request
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("Mjolnir-Release-Id"))
        .map(|(_, v)| v.trim())
        .collect();
    assert_eq!(values, [id.as_str()]);
}

#[test]
fn external_decoder_receives_a_complete_proof_or_a_frame_error() {
    use std::io::Read;
    let proof = Proof::new(2 * GROUP, GROUP, 2 * GROUP);
    for extra in [0, 1] {
        let (source, task) = response(
            head(200, &proof.headers(proof.encoded.len() + extra)),
            proof.encoded.clone(),
        );
        let mut reader = source.unverified_proof(&proof.pin, proof.window).unwrap();
        let mut bytes = Vec::new();
        assert_eq!(reader.read_to_end(&mut bytes).is_ok(), extra == 0);
        assert_eq!(bytes, proof.encoded);
        task.join().unwrap();
    }
}
