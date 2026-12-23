use std::time::Duration;

use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use futures_util::StreamExt;
use mjolnir_blob_door::store::S3RangeReader;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const ROOT: [u8; 32] = [0; 32];
const DEADLINE: Duration = Duration::from_secs(5);

async fn mock_origin() -> (S3RangeReader, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = aws_sdk_s3::Config::builder()
        .endpoint_url(format!("http://{}", listener.local_addr().unwrap()))
        .force_path_style(true)
        .region(Region::new("us-west-004"))
        .credentials_provider(Credentials::new("test", "test", None, None, "mock"))
        .behavior_version(BehaviorVersion::latest())
        .build();
    (
        S3RangeReader::new(aws_sdk_s3::Client::from_conf(config), "bucket"),
        listener,
    )
}

async fn request(listener: TcpListener, key: &str, range: &str) -> TcpStream {
    let (mut socket, _) = timeout(DEADLINE, listener.accept()).await.unwrap().unwrap();
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        assert!(headers.len() < 8192);
        headers.push(timeout(DEADLINE, socket.read_u8()).await.unwrap().unwrap());
    }
    let headers = String::from_utf8(headers).unwrap();
    assert_eq!(
        headers.lines().next().unwrap(),
        format!("GET /bucket/{key}?x-id=GetObject HTTP/1.1"),
    );
    assert!(headers
        .lines()
        .any(|line| line.eq_ignore_ascii_case(&format!("range: {range}"))));
    socket
}

#[tokio::test]
async fn precise_blob_and_index_ranges_at_large_offsets() {
    let object_len = 1u64 << 52;
    let hash = mjolnir_blob_door::hash_to_base58(&ROOT);
    for (key, total, start, index) in [
        (format!("blob/b3/{hash}"), object_len, 1 << 40, false),
        (
            format!("proof/v1/b3/{hash}.obao"),
            ((1 << 38) - 1) * 64,
            1 << 32,
            true,
        ),
    ] {
        let (reader, listener) = mock_origin().await;
        let last = start + 2;
        let server = tokio::spawn(async move {
            let mut socket = request(listener, &key, &format!("bytes={start}-{last}")).await;
            socket.write_all(format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{last}/{total}\r\nContent-Length: 3\r\n\r\nabc"
            ).as_bytes()).await.unwrap();
        });
        let mut body = if index {
            reader.read_index(&ROOT, object_len, start..last + 1).await
        } else {
            reader.read_blob(&ROOT, object_len, start..last + 1).await
        }
        .unwrap();
        let mut bytes = Vec::new();
        while let Some(chunk) = body.next().await {
            bytes.extend_from_slice(&chunk.unwrap());
        }
        assert_eq!(bytes, b"abc");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn rejects_ignored_range_and_invalid_metadata_before_waiting_for_body() {
    for response in [
        "HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n",
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/100\r\nContent-Length: 3\r\n\r\n",
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-2/99\r\nContent-Length: 3\r\n\r\n",
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/99\r\nContent-Length: 4\r\n\r\n",
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/99\r\nContent-Range: bytes 1-3/99\r\nContent-Length: 3\r\n\r\n",
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/99\r\nContent-Length: 3\r\nContent-Encoding: gzip\r\n\r\n",
    ] {
        let (reader, listener) = mock_origin().await;
        let server = tokio::spawn(async move {
            let mut socket = request(listener, &mjolnir_blob_door::store::object_key(
                &mjolnir_blob_door::hash_to_base58(&ROOT)), "bytes=1-3").await;
            socket.write_all(response.as_bytes()).await.unwrap();
            assert_eq!(timeout(DEADLINE, socket.read(&mut [0])).await.unwrap().unwrap(), 0);
        });
        assert!(timeout(DEADLINE, reader.read_blob(&ROOT, 99, 1..4)).await.unwrap().is_err());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn truncated_body_cannot_complete() {
    let (reader, listener) = mock_origin().await;
    let server = tokio::spawn(async move {
        let mut socket = request(
            listener,
            &mjolnir_blob_door::store::object_key(&mjolnir_blob_door::hash_to_base58(&ROOT)),
            "bytes=1-3",
        )
        .await;
        socket.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/99\r\nContent-Length: 3\r\n\r\na").await.unwrap();
        socket.shutdown().await.unwrap();
    });
    let mut body = reader.read_blob(&ROOT, 99, 1..4).await.unwrap();
    loop {
        match timeout(DEADLINE, body.next()).await.unwrap() {
            Some(Ok(_)) => {}
            Some(Err(_)) => break,
            None => panic!("truncated body appeared complete"),
        }
    }
    server.await.unwrap();
}

#[tokio::test]
async fn dropping_body_cancels_origin_read() {
    let (reader, listener) = mock_origin().await;
    let server = tokio::spawn(async move {
        let mut socket = request(
            listener,
            &mjolnir_blob_door::store::object_key(&mjolnir_blob_door::hash_to_base58(&ROOT)),
            "bytes=1-3",
        )
        .await;
        socket.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/99\r\nContent-Length: 3\r\n\r\na").await.unwrap();
        assert_eq!(
            timeout(DEADLINE, socket.read(&mut [0]))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    });
    let mut body = timeout(DEADLINE, reader.read_blob(&ROOT, 99, 1..4))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        timeout(DEADLINE, body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        &b"a"[..]
    );
    drop(body);
    server.await.unwrap();
}

#[tokio::test]
async fn rejects_invalid_or_oversized_spans_without_origin_access() {
    let (reader, listener) = mock_origin().await;
    for (total, span) in [
        (99, 7..7),
        (
            99,
            std::ops::Range {
                start: u64::MAX,
                end: 1,
            },
        ),
        (99, 98..100),
        (u64::MAX, 0..u64::MAX),
        (u64::MAX, 0..16 * 1024 * 1024 + 1),
    ] {
        assert!(reader.read_blob(&ROOT, total, span).await.is_err());
    }
    assert!(reader.read_index(&ROOT, 16_384, 0..1).await.is_err());
    assert!(reader
        .read_index(&ROOT, u64::MAX, 0..256 * 1024 + 1)
        .await
        .is_err());
    assert!(timeout(Duration::from_millis(50), listener.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn missing_origin_is_distinct_from_transport_failure() {
    let (reader, listener) = mock_origin().await;
    let serve = async {
        let mut socket = request(
            listener,
            &format!("blob/b3/{}", mjolnir_blob_door::hash_to_base58(&ROOT)),
            "bytes=0-2",
        )
        .await;
        socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
    };
    let ((), result) = tokio::join!(serve, reader.read_blob(&ROOT, 3, 0..3));
    assert!(matches!(
        result,
        Err(mjolnir_blob_door::StoreError::NotFound)
    ));
}

#[tokio::test]
async fn changed_length_is_distinct_from_invalid_range_metadata() {
    for status in [
        "206 Partial Content\r\nContent-Range: bytes 0-2/4",
        "416 Range Not Satisfiable\r\nContent-Range: bytes */2",
    ] {
        let (reader, listener) = mock_origin().await;
        let serve = async {
            let mut socket = request(
                listener,
                &format!("blob/b3/{}", mjolnir_blob_door::hash_to_base58(&ROOT)),
                "bytes=0-2",
            )
            .await;
            socket
                .write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes())
                .await
                .unwrap();
        };
        let ((), result) = tokio::join!(serve, reader.read_blob(&ROOT, 3, 0..3));
        assert!(matches!(
            result,
            Err(mjolnir_blob_door::StoreError::LengthMismatch)
        ));
    }
}
