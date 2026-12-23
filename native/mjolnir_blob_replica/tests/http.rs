// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg(feature = "http")]

mod common;
use common::*;
use mjolnir_blob_http::HttpSource;
use mjolnir_blob_replica::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

#[test]
fn gateway_seeds_two_windows_and_repairs_only_the_damaged_tail() {
    let lab = Lab::new(&["a"]);
    let data = bytes(WINDOW as usize + 31, 22);
    let pin = pin_of(&data);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let gateway = HttpSource::loopback_fixture(
        &format!("http://{}", listener.local_addr().unwrap()),
        Duration::from_secs(5),
    )
    .unwrap();
    let original = data.clone();
    let server = std::thread::spawn(move || {
        let root = bs58::encode(pin.root).into_string();
        let len = pin.len;
        let mut costs = vec![];
        for (start, end) in [(0, WINDOW), (WINDOW, len), (WINDOW, len)] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!(
                    "GET /storage/proof/v1/b3/{root}?length={len}&start={start}&end={end} HTTP/1.1"
                )
            );
            for line in lines {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
            }
            let body = encode(&original, &pin, Interval { start, end });
            let n = body.len();
            costs.push(n as u64);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\n\
                 Connection: close\r\n\
                 Content-Length: {n}\r\n\
                 Content-Type: application/vnd.mjolnir.bao-g16-v1\r\n\
                 Mjolnir-Blob-Root: {root}\r\n\
                 Mjolnir-Blob-Length: {len}\r\n\
                 Mjolnir-Blob-Interval: {start}-{end}\r\n\
                 ETag: \"bao-g16-v1:{root}:{len}:{start}-{end}\"\r\n\
                 Accept-Ranges: none\r\n\
                 Cache-Control: private, no-store, no-transform\r\n\
                 \r\n"
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
        costs
    });
    let mut fleet = Fleet::new(&lab.policy, &|| 1000, fleet_limits()).unwrap();
    fleet.attach(lab.create(1)).unwrap();
    fleet
        .add_source(Box::new(GatewaySource {
            member: CANON,
            gateway,
        }))
        .unwrap();
    lab.policy.pin(pin, 1).unwrap();
    let initial = fleet.reconcile(&pin.root).unwrap();
    assert!(initial.coverage.satisfied());
    flip(&lab.object(1, &pin), WINDOW as usize);
    assert_eq!(
        fleet
            .node(id(1))
            .unwrap()
            .scrub(1, u64::MAX)
            .unwrap()
            .damaged
            .len(),
        1
    );
    let repair = fleet.reconcile(&pin.root).unwrap();
    assert!(repair.coverage.satisfied());
    assert!(repair.wire_bytes > 0);
    let costs = server.join().unwrap();
    assert_eq!(initial.wire_bytes, costs[0] + costs[1]);
    assert_eq!(repair.wire_bytes, costs[2]);
    assert_eq!(std::fs::read(lab.object(1, &pin)).unwrap(), data);
}
