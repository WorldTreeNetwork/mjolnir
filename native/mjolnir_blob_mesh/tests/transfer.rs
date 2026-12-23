// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{net::SocketAddr, time::Duration};

use bao_tree::{
    io::{outboard::PostOrderMemOutboard, sync::encode_ranges_validated},
    BlockSize, ChunkNum, ChunkRanges,
};
use iroh::{
    endpoint::{presets, NetReportConfig, PortmapperConfig},
    protocol::Router,
    Endpoint, RelayMode,
};
use iroh_blobs::{store::mem::MemStore, BlobsProtocol};
use mjolnir_blob_mesh::{
    Access, CancellationToken, Error, Interval, Limits, Location, Network, Pin, ProviderConfig,
    Session,
};
use mjolnir_blob_sink::{Options, SparseSink};
use mjolnir_blob_transfer::{BudgetError, GROUP};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::oneshot,
};

const FIRST: Interval = Interval {
    start: 0,
    end: GROUP,
};
const SECOND: Interval = Interval {
    start: GROUP,
    end: GROUP + 37,
};

fn fixture() -> (Vec<u8>, Pin) {
    let data: Vec<u8> = (0..SECOND.end)
        .map(|n| ((n ^ (n >> 7)) % 251) as u8)
        .collect();
    let pin = Pin {
        root: *blake3::hash(&data).as_bytes(),
        len: data.len() as u64,
    };
    (data, pin)
}

async fn provider_endpoint() -> Endpoint {
    provider_at("127.0.0.1:0".parse().unwrap()).await
}

async fn provider_at(bind: SocketAddr) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup()
        .clear_ip_transports()
        .portmapper_config(PortmapperConfig::Disabled)
        .net_report_config(NetReportConfig::minimal())
        .bind_addr(bind)
        .unwrap()
        .alpns(vec![iroh_blobs::ALPN.to_vec()])
        .bind()
        .await
        .unwrap()
}

fn iroh_provider(endpoint: &Endpoint) -> Location {
    Location::Iroh {
        peer: endpoint.id(),
        advertised: endpoint.bound_sockets()[0],
    }
}

fn entry(id: u64, location: Location) -> ProviderConfig {
    ProviderConfig {
        id,
        domain: id.to_string(),
        location,
    }
}

fn limits() -> Limits {
    Limits {
        attempt_timeout: Duration::from_secs(1),
        ..Limits::default()
    }
}

fn http_provider(listener: &TcpListener) -> Location {
    Location::LoopbackHttp {
        origin: format!("http://{}", listener.local_addr().unwrap()),
        release: None,
    }
}

fn proof(data: &[u8], span: Interval) -> Vec<u8> {
    let board = PostOrderMemOutboard::create(data, BlockSize::from_chunk_log(4));
    let ranges = ChunkRanges::from(ChunkNum(span.start / 1024)..ChunkNum(span.end.div_ceil(1024)));
    let mut body = Vec::new();
    encode_ranges_validated(data, &board, &ranges, &mut body).unwrap();
    body
}

async fn http_once(listener: TcpListener, pin: Pin, span: Interval, body: Vec<u8>) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut socket = BufReader::new(socket);
    let root = bs58::encode(pin.root).into_string();
    let Pin { len, .. } = pin;
    let Interval { start, end } = span;
    let mut line = String::new();
    socket.read_line(&mut line).await.unwrap();
    assert_eq!(
        line,
        format!(
            "GET /storage/proof/v1/b3/{root}?length={len}&start={start}&end={end} HTTP/1.1\r\n"
        ),
    );
    while line != "\r\n" {
        line.clear();
        assert_ne!(socket.read_line(&mut line).await.unwrap(), 0);
    }
    let headers = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\n\
         Content-Type: application/vnd.mjolnir.bao-g16-v1\r\nContent-Length: {}\r\n\
         Mjolnir-Blob-Root: {root}\r\nMjolnir-Blob-Length: {len}\r\n\
         Mjolnir-Blob-Interval: {start}-{end}\r\nETag: \"bao-g16-v1:{root}:{len}:{start}-{end}\"\r\n\
         Accept-Ranges: none\r\nCache-Control: private, no-store, no-transform\r\n\r\n",
        body.len()
    );
    socket
        .get_mut()
        .write_all(headers.as_bytes())
        .await
        .unwrap();
    socket.get_mut().write_all(&body).await.unwrap();
}

#[tokio::test]
async fn real_iroh_then_loss_and_corrupt_http_retry_only_the_missing_window() {
    let (data, pin) = fixture();
    let endpoint = provider_endpoint().await;
    let store = MemStore::new();
    let tag = store.blobs().add_bytes(data.clone()).await.unwrap();
    assert_eq!(*tag.hash.as_bytes(), pin.root);
    let iroh = iroh_provider(&endpoint);
    let router = Router::builder(endpoint)
        .accept(iroh_blobs::ALPN, BlobsProtocol::new(&store, None))
        .spawn();
    let corrupt = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let correct = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::default(),
        limits(),
        vec![
            entry(1, iroh),
            entry(2, http_provider(&corrupt)),
            entry(3, http_provider(&correct)),
        ],
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("result");
    let cancel = CancellationToken::new();
    let (sink, _) = SparseSink::open(&dest, pin, Options::default()).unwrap();
    session.download(&sink, FIRST, &cancel).await.unwrap();
    let iroh_charge = session.charged();
    assert!(iroh_charge > proof(&data, FIRST).len() as u64 + 8);
    assert_eq!(session.reserved(), 0);
    router.shutdown().await.unwrap();
    drop(sink);

    let (sink, _) = SparseSink::open(&dest, pin, Options::default()).unwrap();
    let good = proof(&data, SECOND);
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    let bad_task = tokio::spawn(http_once(corrupt, pin, SECOND, bad));
    let good_task = tokio::spawn(http_once(correct, pin, SECOND, good.clone()));
    session
        .download(
            &sink,
            Interval {
                start: 0,
                end: pin.len,
            },
            &cancel,
        )
        .await
        .unwrap();
    bad_task.await.unwrap();
    good_task.await.unwrap();
    assert_eq!(session.charged(), iroh_charge + 2 * good.len() as u64);
    assert_eq!(session.reserved(), 0);
    sink.publish().unwrap();
    assert_eq!(std::fs::read(dest).unwrap(), data);
}

#[tokio::test]
async fn cancel_an_inflight_iroh_window_and_settle_the_reservation() {
    let (_, pin) = fixture();
    let endpoint = provider_endpoint().await;
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::default(),
        limits(),
        vec![entry(1, iroh_provider(&endpoint))],
    )
    .unwrap();
    let cancel = CancellationToken::new();
    let (seen, sent) = oneshot::channel();
    let provider = tokio::spawn(async move {
        let conn = endpoint.accept().await.unwrap().await.unwrap();
        let (_send, mut recv) = conn.accept_bi().await.unwrap();
        let frame = recv.read_to_end(1024).await.unwrap();
        let len = frame.len();
        seen.send(len).unwrap();
        conn.closed().await;
    });
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
    let (result, frame) = tokio::join!(session.download(&sink, FIRST, &cancel), async {
        let frame = tokio::time::timeout(Duration::from_secs(3), sent)
            .await
            .unwrap()
            .unwrap();
        cancel.cancel();
        frame
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(session.charged(), frame as u64);
    assert_eq!(session.reserved(), 0);
    assert_eq!(
        sink.missing(FIRST.start, FIRST.end, 1).unwrap().extents,
        [FIRST]
    );
    provider.abort();
}

#[tokio::test]
async fn corrupt_http_consumes_budget_needed_for_the_next_provider() {
    let (data, pin) = fixture();
    let bad_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let good_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let good = proof(&data, FIRST);
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::default(),
        Limits {
            wire_bytes: 2 * good.len() as u64 - 1,
            ..limits()
        },
        vec![
            entry(1, http_provider(&bad_listener)),
            entry(2, http_provider(&good_listener)),
        ],
    )
    .unwrap();
    let bad_task = tokio::spawn(http_once(bad_listener, pin, FIRST, bad));
    let good_task = tokio::spawn(http_once(good_listener, pin, FIRST, good.clone()));
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
    let result = session
        .download(&sink, FIRST, &CancellationToken::new())
        .await;
    assert!(matches!(result, Err(Error::Incomplete { last, .. })
        if matches!(*last, Error::Http(mjolnir_blob_http::FetchError::Budget(BudgetError::Exhausted)))));
    assert_eq!(session.charged(), good.len() as u64);
    assert_eq!(session.reserved(), 0);
    assert_eq!(
        sink.missing(FIRST.start, FIRST.end, 1).unwrap().extents,
        [FIRST]
    );
    bad_task.await.unwrap();
    good_task.await.unwrap();
}

#[test]
fn holder_grant_and_unapproved_routes_fail_closed_before_io() {
    let (_, pin) = fixture();
    let route = || {
        entry(
            1,
            Location::Iroh {
                peer: iroh::SecretKey::generate().public(),
                advertised: "192.0.2.1:7".parse().unwrap(),
            },
        )
    };
    assert!(matches!(
        Session::new(
            Access::HolderBound,
            pin,
            Network::default(),
            limits(),
            vec![route()]
        ),
        Err(Error::HolderBound)
    ));
    assert!(matches!(
        Session::new(
            Access::Public,
            pin,
            Network::default(),
            limits(),
            vec![route()]
        ),
        Err(Error::Directory)
    ));
    let https = entry(
        1,
        Location::Https {
            origin: "https://example.invalid".into(),
            release: None,
        },
    );
    assert!(matches!(
        Session::new(
            Access::Public,
            pin,
            Network::default(),
            limits(),
            vec![https]
        ),
        Err(Error::Directory)
    ));
    assert!(Session::new(
        Access::Public,
        pin,
        Network::Direct {
            bind: "192.0.2.2:0".parse().unwrap()
        },
        limits(),
        vec![route()],
    )
    .is_ok());
}

#[tokio::test]
async fn rejects_a_wrong_iroh_length_before_committing_group_bytes() {
    let (data, pin) = fixture();
    let endpoint = provider_endpoint().await;
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::default(),
        limits(),
        vec![entry(1, iroh_provider(&endpoint))],
    )
    .unwrap();
    let body = proof(&data, FIRST);
    let (frame_sent, frame_received) = oneshot::channel();
    let provider = tokio::spawn(async move {
        let conn = endpoint.accept().await.unwrap().await.unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let frame = recv.read_to_end(1024).await.unwrap();
        let mut reply = (pin.len + 1).to_le_bytes().to_vec();
        reply.extend(body);
        send.write_all(&reply).await.unwrap();
        send.finish().unwrap();
        frame_sent.send(frame.len()).unwrap();
        conn.closed().await;
    });
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
    let result = session
        .download(&sink, FIRST, &CancellationToken::new())
        .await;
    assert!(
        matches!(result, Err(Error::Incomplete { last, .. }) if matches!(*last, Error::Prefix))
    );
    let frame_len = tokio::time::timeout(Duration::from_secs(3), frame_received)
        .await
        .unwrap()
        .unwrap();
    provider.abort();
    assert_eq!(session.charged(), frame_len as u64 + 8);
    assert_eq!(session.reserved(), 0);
    assert_eq!(
        sink.missing(FIRST.start, FIRST.end, 1).unwrap().extents,
        [FIRST]
    );
}

#[tokio::test]
async fn http_cancellation_waits_for_the_blocking_deadline_without_committing() {
    let (_, pin) = fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let timeout = Duration::from_millis(500);
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::default(),
        Limits {
            attempt_timeout: timeout,
            ..limits()
        },
        vec![entry(1, http_provider(&listener))],
    )
    .unwrap();
    let cancel = CancellationToken::new();
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
    let (result, ()) = tokio::join!(session.download(&sink, FIRST, &cancel), async {
        let (socket, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut line = String::new();
        let mut reader = BufReader::new(socket);
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        cancel.cancel();
        // Keep the live socket stalled until the client's read times out.
        tokio::time::sleep(timeout + Duration::from_millis(50)).await;
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(session.reserved(), 0);
    assert_eq!(
        sink.missing(FIRST.start, FIRST.end, 1).unwrap().extents,
        [FIRST]
    );
}

#[test]
fn a_release_bound_session_never_falls_back_to_another_policy() {
    let (_, pin) = fixture();
    let provider = |id, release| ProviderConfig {
        id,
        domain: format!("test-{id}"),
        location: Location::LoopbackHttp {
            origin: "http://127.0.0.1:1".into(),
            release,
        },
    };
    for second in [None, Some([2; 32])] {
        assert!(matches!(
            Session::new(
                Access::Public,
                pin,
                Network::Loopback,
                Limits::default(),
                vec![provider(1, Some([1; 32])), provider(2, second)]
            ),
            Err(Error::Directory)
        ));
    }
}

#[tokio::test]
#[ignore = "requires MESH_FIXTURE_IP on an isolated private test network"]
async fn direct_private_interface_requires_opt_in() {
    let ip: std::net::Ipv4Addr = std::env::var("MESH_FIXTURE_IP").unwrap().parse().unwrap();
    assert!(ip.is_private());
    let bind = SocketAddr::from((ip, 0));
    let provider = provider_at(bind).await;
    let (data, pin) = fixture();
    let store = MemStore::new();
    let tag = store.blobs().add_bytes(data.clone()).await.unwrap();
    assert_eq!(tag.hash.as_bytes(), &pin.root);
    let entry_for_peer = || entry(1, iroh_provider(&provider));
    assert!(matches!(
        Session::new(
            Access::Public,
            pin,
            Network::Loopback,
            limits(),
            vec![entry_for_peer()]
        ),
        Err(Error::Directory)
    ));
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::Direct { bind },
        limits(),
        vec![entry_for_peer()],
    )
    .unwrap();
    let router = Router::builder(provider)
        .accept(iroh_blobs::ALPN, BlobsProtocol::new(&store, None))
        .spawn();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out");
    let (sink, _) = SparseSink::open(&dest, pin, Options::default()).unwrap();
    session
        .download(
            &sink,
            Interval {
                start: 0,
                end: pin.len,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    sink.publish().unwrap();
    assert_eq!(std::fs::read(dest).unwrap(), data);
    assert_eq!(session.reserved(), 0);
    router.shutdown().await.unwrap();
}
