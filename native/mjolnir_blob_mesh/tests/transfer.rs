// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use bao_tree::{
    io::{outboard::PostOrderMemOutboard, sync::encode_ranges_validated},
    BlockSize, ChunkNum, ChunkRanges,
};
use iroh::{
    endpoint::{presets, NetReportConfig, PortmapperConfig},
    protocol::Router,
    Endpoint, EndpointAddr, EndpointId, RelayConfig, RelayMap, RelayMode,
};
use iroh_blobs::{store::mem::MemStore, BlobsProtocol};
use iroh_relay::server::{
    Access as Admission, AccessControl, ClientRequest, ConnectionId, RelayConfig as RelayServer,
    Server, ServerConfig,
};
use mjolnir_blob_mesh::{
    Access, ApprovedRelay, CancellationToken, Error, Interval, Limits, Location, Network, Pin,
    ProviderConfig, Session,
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
    let raw_iroh = |location| ProviderConfig {
        id: 2,
        domain: "test-2".into(),
        location,
    };
    let peer = iroh::SecretKey::generate().public();
    for location in [
        Location::Iroh {
            peer,
            advertised: "127.0.0.1:1".parse().unwrap(),
        },
        Location::IrohRelay {
            peer,
            relay: "http://127.0.0.1:1".into(),
        },
    ] {
        assert!(matches!(
            Session::with_relays(
                Access::Public,
                pin,
                Network::Loopback,
                Limits::default(),
                vec![approve("http://127.0.0.1:1")],
                vec![provider(1, Some([1; 32])), raw_iroh(location)]
            ),
            Err(Error::Directory)
        ));
    }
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

const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn approve(url: &str) -> ApprovedRelay {
    ApprovedRelay {
        url: url.into(),
        ip: LOCALHOST,
    }
}

/// Records every relay connection and admits `only`, or everyone.
#[derive(Debug, Clone, Default)]
struct Ledger {
    only: Option<EndpointId>,
    seen: Arc<Mutex<HashMap<ConnectionId, (EndpointId, bool)>>>,
}

impl Ledger {
    fn clients(&self, provider: EndpointId) -> Vec<bool> {
        let seen = self.seen.lock().unwrap();
        let clients = seen.values().filter(|(id, _)| *id != provider);
        clients.map(|(_, open)| *open).collect()
    }

    async fn clients_gone(&self, provider: EndpointId) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.clients(provider).contains(&true) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the client left a relay connection open");
    }
}

impl AccessControl for Ledger {
    async fn on_connect(&self, request: &ClientRequest) -> Admission {
        let id = request.endpoint_id();
        let allow = self.only.is_none_or(|only| only == id);
        let mut seen = self.seen.lock().unwrap();
        seen.insert(request.connection_id(), (id, allow));
        if allow {
            Admission::Allow
        } else {
            Admission::Deny { reason: None }
        }
    }

    fn on_disconnect(&self, _: EndpointId, id: ConnectionId) {
        self.seen.lock().unwrap().get_mut(&id).unwrap().1 = false;
    }
}

async fn relay_server(ledger: &Ledger) -> (Server, String) {
    let mut relay = RelayServer::new((LOCALHOST, 0));
    relay.access = Arc::new(ledger.clone());
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    let server = Server::spawn(config).await.unwrap();
    let url = format!("http://{}", server.http_addr().unwrap());
    (server, url)
}

/// A provider that is reachable on loopback UDP as well as through `relay`.
async fn dual_provider(relay: &str, key: iroh::SecretKey) -> Endpoint {
    let relay = RelayConfig::new(relay.parse().unwrap(), None);
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .relay_mode(RelayMode::Custom(RelayMap::from_iter([relay])))
        .clear_address_lookup()
        .clear_ip_transports()
        .portmapper_config(PortmapperConfig::Disabled)
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .alpns(vec![iroh_blobs::ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), endpoint.online())
        .await
        .unwrap();
    assert_eq!(endpoint.bound_sockets().len(), 1);
    endpoint
}

fn relay_session(pin: Pin, relay: &str, peer: EndpointId, limits: Limits) -> Session {
    Session::with_relays(
        Access::Public,
        pin,
        Network::Loopback,
        limits,
        vec![approve(relay)],
        vec![entry(
            1,
            Location::IrohRelay {
                peer,
                relay: relay.into(),
            },
        )],
    )
    .unwrap()
}

#[tokio::test]
async fn relay_provider_loss_falls_back_only_to_the_configured_http_provider() {
    let (data, pin) = fixture();
    let ledger = Ledger::default();
    let (server, url) = relay_server(&ledger).await;
    let endpoint = dual_provider(&url, iroh::SecretKey::generate()).await;
    let peer = endpoint.id();
    let store = MemStore::new();
    store.blobs().add_bytes(data.clone()).await.unwrap();
    let router = Router::builder(endpoint)
        .accept(iroh_blobs::ALPN, BlobsProtocol::new(&store, None))
        .spawn();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut session = Session::with_relays(
        Access::Public,
        pin,
        Network::Loopback,
        limits(),
        vec![approve(&url)],
        vec![
            entry(
                1,
                Location::IrohRelay {
                    peer,
                    relay: url.clone(),
                },
            ),
            entry(2, http_provider(&listener)),
        ],
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("result");
    let cancel = CancellationToken::new();
    let (sink, _) = SparseSink::open(&dest, pin, Options::default()).unwrap();
    session.download(&sink, FIRST, &cancel).await.unwrap();
    let relayed = session.charged();
    assert!(relayed > proof(&data, FIRST).len() as u64 + 8);
    assert_eq!(session.reserved(), 0);
    assert_eq!(ledger.clients(peer).len(), 1);
    ledger.clients_gone(peer).await;

    // The provider stays up and reachable by UDP. Only its relay is lost.
    server.shutdown().await.unwrap();
    let body = proof(&data, SECOND);
    let http = tokio::spawn(http_once(listener, pin, SECOND, body.clone()));
    session.download(&sink, SECOND, &cancel).await.unwrap();
    http.await.unwrap();
    assert_eq!(session.charged(), relayed + body.len() as u64);
    assert_eq!(session.reserved(), 0);
    sink.publish().unwrap();
    assert_eq!(std::fs::read(dest).unwrap(), data);
    router.shutdown().await.unwrap();
}

/// Answer one request, holding it for `hold` or until an IP path opens.
async fn serve_and_watch_for_ip(endpoint: Endpoint, reply: Vec<u8>, hold: Duration) -> bool {
    let conn = endpoint.accept().await.unwrap().await.unwrap();
    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
    recv.read_to_end(1024).await.unwrap();
    let direct = tokio::time::timeout(hold, async {
        while !conn.paths().iter().any(|path| path.is_ip()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .is_ok();
    send.write_all(&reply).await.unwrap();
    send.finish().unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(1), conn.closed()).await;
    direct
}

#[tokio::test]
async fn relay_route_never_upgrades_to_an_observed_ip_path() {
    let (data, pin) = fixture();
    let hold = Duration::from_secs(3);
    let (_server, url) = relay_server(&Ledger::default()).await;
    let endpoint = dual_provider(&url, iroh::SecretKey::generate()).await;
    let mut reply = pin.len.to_le_bytes().to_vec();
    reply.extend(proof(&data, FIRST));

    // Control: a stock client given the same relay address does upgrade.
    let provider = tokio::spawn(serve_and_watch_for_ip(
        endpoint.clone(),
        reply.clone(),
        hold,
    ));
    let stock = dual_provider(&url, iroh::SecretKey::generate()).await;
    let addr = EndpointAddr::new(endpoint.id()).with_relay_url(url.parse().unwrap());
    let conn = stock.connect(addr, iroh_blobs::ALPN).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send.write_all(b"control").await.unwrap();
    send.finish().unwrap();
    recv.read_to_end(1 << 20).await.unwrap();
    conn.close(0u32.into(), b"");
    assert!(
        provider.await.unwrap(),
        "the control never found an IP path"
    );
    stock.close().await;

    let limits = Limits {
        attempt_timeout: Duration::from_secs(10),
        ..Limits::default()
    };
    let mut session = relay_session(pin, &url, endpoint.id(), limits);
    let provider = tokio::spawn(serve_and_watch_for_ip(endpoint, reply, hold));
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
    session
        .download(&sink, FIRST, &CancellationToken::new())
        .await
        .unwrap();
    assert!(!provider.await.unwrap(), "the relay route used an IP path");
}

#[tokio::test]
async fn denied_and_redirecting_relays_fail_without_another_route() {
    let (_, pin) = fixture();
    let key = iroh::SecretKey::generate();
    let peer = key.public();
    let ledger = Ledger {
        only: Some(peer),
        ..Ledger::default()
    };
    let (_server, denying) = relay_server(&ledger).await;
    let endpoint = dual_provider(&denying, key).await;
    let reached = tokio::spawn(async move { endpoint.accept().await.is_some() });

    let redirecting = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_url = format!("http://{}", redirecting.local_addr().unwrap());
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let response = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{}/relay\r\nContent-Length: 0\r\n\r\n",
        target.local_addr().unwrap()
    );
    let (asked, was_asked) = oneshot::channel();
    let redirects = tokio::spawn(async move {
        let mut asked = Some(asked);
        loop {
            let (socket, _) = redirecting.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).await.unwrap();
            socket
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
            if let Some(asked) = asked.take() {
                asked.send(line).unwrap();
            }
        }
    });

    for url in [&denying, &redirect_url] {
        let mut session = relay_session(pin, url, peer, limits());
        let dir = tempfile::tempdir().unwrap();
        let (sink, _) =
            SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
        let result = session
            .download(&sink, FIRST, &CancellationToken::new())
            .await;
        assert!(matches!(result, Err(Error::Incomplete { last, .. })
            if matches!(*last, Error::Timeout | Error::Iroh)));
        assert_eq!(session.charged(), 0);
        assert_eq!(session.reserved(), 0);
        assert_eq!(
            sink.missing(FIRST.start, FIRST.end, 1).unwrap().extents,
            [FIRST]
        );
    }
    assert!(
        !ledger.clients(peer).is_empty(),
        "the relay was never asked"
    );
    assert!(was_asked.await.unwrap().starts_with("GET /relay "));
    let followed = tokio::time::timeout(Duration::from_millis(200), target.accept()).await;
    assert!(followed.is_err(), "the client followed a relay redirect");
    assert!(!reached.is_finished(), "the provider was reached directly");
    reached.abort();
    redirects.abort();
}

#[tokio::test]
async fn cancelling_a_relayed_window_settles_and_leaves_the_relay() {
    let (_, pin) = fixture();
    let ledger = Ledger::default();
    let (_server, url) = relay_server(&ledger).await;
    let endpoint = dual_provider(&url, iroh::SecretKey::generate()).await;
    let peer = endpoint.id();
    let mut session = relay_session(pin, &url, peer, Limits::default());
    let cancel = CancellationToken::new();
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("result"), pin, Options::default()).unwrap();
    let (result, frame) = tokio::join!(session.download(&sink, FIRST, &cancel), async {
        let conn = endpoint.accept().await.unwrap().await.unwrap();
        let (_send, mut recv) = conn.accept_bi().await.unwrap();
        let frame = recv.read_to_end(1024).await.unwrap();
        cancel.cancel();
        frame.len()
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(session.charged(), frame as u64);
    assert_eq!(session.reserved(), 0);
    assert_eq!(ledger.clients(peer).len(), 1);
    ledger.clients_gone(peer).await;
}

#[test]
fn relay_routes_need_an_exact_approval_and_one_route_per_peer() {
    let (_, pin) = fixture();
    let peer = iroh::SecretKey::generate().public();
    let public: IpAddr = "192.0.2.1".parse().unwrap();
    let direct = || Network::Direct {
        bind: "192.0.2.2:0".parse().unwrap(),
    };
    let via = |id, relay: &str| {
        entry(
            id,
            Location::IrohRelay {
                peer,
                relay: relay.into(),
            },
        )
    };
    let open = |access, network, relays: Vec<(&str, IpAddr)>, directory| {
        let relays = relays
            .into_iter()
            .map(|(url, ip)| ApprovedRelay {
                url: url.into(),
                ip,
            })
            .collect();
        Session::with_relays(access, pin, network, limits(), relays, directory).map(|_| ())
    };
    const LOCAL: &str = "http://127.0.0.1:7";
    const REMOTE: &str = "https://relay.example";

    let accepted = [
        (Network::Loopback, LOCAL, LOCALHOST),
        (Network::Loopback, "https://localhost:7", LOCALHOST),
        (direct(), REMOTE, public),
        (direct(), "https://192.0.2.1", public),
    ];
    for (network, url, ip) in accepted {
        open(Access::Public, network, vec![(url, ip)], vec![via(1, url)]).unwrap();
    }

    // Approvals that are invalid for the network, even when nothing uses them.
    let unused = || vec![entry(1, iroh_at("127.0.0.1:7"))];
    let invalid = [
        (Network::Loopback, REMOTE, public),
        (Network::Loopback, "https://192.0.2.1", LOCALHOST),
        (Network::Loopback, "http://localhost:7", LOCALHOST),
        (Network::Loopback, "ws://127.0.0.1:7", LOCALHOST),
        (Network::Loopback, "http://127.0.0.1:0", LOCALHOST),
        (Network::Loopback, "https://[::1]", LOCALHOST),
        (direct(), "http://192.0.2.1", public),
        (direct(), "https://192.0.2.9", public),
        (direct(), REMOTE, "0.0.0.0".parse().unwrap()),
        (direct(), "https://user@relay.example", public),
        (direct(), "https://:secret@relay.example", public),
        (direct(), "https://relay.example/path", public),
        (direct(), "https://relay.example/?token=x", public),
        (direct(), "https://relay.example/#x", public),
        (direct(), "relay.example", public),
    ];
    for (network, url, ip) in invalid {
        let directory = match network {
            Network::Loopback => unused(),
            Network::Direct { .. } => vec![entry(1, iroh_at("192.0.2.3:7"))],
        };
        let result = open(Access::Public, network, vec![(url, ip)], directory);
        assert!(matches!(result, Err(Error::Directory)), "{url} at {ip}");
    }

    let denied = |relays, directory| {
        assert!(matches!(
            open(Access::Public, Network::Loopback, relays, directory),
            Err(Error::Directory)
        ));
    };
    let local = || vec![(LOCAL, LOCALHOST)];
    denied(vec![], vec![via(1, LOCAL)]);
    denied(local(), vec![via(1, "http://127.0.0.1:8")]);
    denied(local(), vec![via(1, "https://127.0.0.1:7")]);
    denied(local(), vec![via(1, "not a url")]);
    denied(vec![local()[0], local()[0]], vec![via(1, LOCAL)]);
    let same_peer = || {
        entry(
            2,
            Location::Iroh {
                peer,
                advertised: "127.0.0.1:7".parse().unwrap(),
            },
        )
    };
    denied(local(), vec![via(1, LOCAL), same_peer()]);
    denied(local(), vec![same_peer(), via(1, LOCAL)]);
    denied(local(), vec![via(1, LOCAL), via(2, LOCAL)]);
    assert!(matches!(
        Session::new(
            Access::Public,
            pin,
            Network::Loopback,
            limits(),
            vec![via(1, LOCAL)]
        ),
        Err(Error::Directory)
    ));
    assert!(matches!(
        open(
            Access::HolderBound,
            Network::Loopback,
            local(),
            vec![via(1, LOCAL)]
        ),
        Err(Error::HolderBound)
    ));
}

fn iroh_at(advertised: &str) -> Location {
    Location::Iroh {
        peer: iroh::SecretKey::generate().public(),
        advertised: advertised.parse().unwrap(),
    }
}

#[tokio::test]
async fn one_connection_carries_multiple_windows_and_closes_promptly() {
    let (data, pin) = fixture();
    let peer = provider_endpoint().await;
    let mut session = Session::new(
        Access::Public,
        pin,
        Network::Loopback,
        limits(),
        vec![entry(1, iroh_provider(&peer))],
    )
    .unwrap();
    let provider = tokio::spawn(async move {
        let conn = peer.accept().await.unwrap().await.unwrap();
        for span in [FIRST, SECOND] {
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            recv.read_to_end(1024).await.unwrap();
            send.write_all(&pin.len.to_le_bytes()).await.unwrap();
            send.write_all(&proof(&data, span)).await.unwrap();
            send.finish().unwrap();
        }
        tokio::time::timeout(Duration::from_secs(3), conn.closed())
            .await
            .expect("provider retained completed connection");
    });
    let dir = tempfile::tempdir().unwrap();
    let (sink, _) = SparseSink::open(dir.path().join("object"), pin, Options::default()).unwrap();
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
    provider.await.unwrap();
}
