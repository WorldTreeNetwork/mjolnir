//! systemd stops the door with SIGTERM. Run the real binary through that.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use mjolnir_blob_door::{blake3_bytes, hash_to_base58};

struct Door {
    child: Child,
    addr: SocketAddr,
    _cache: tempfile::TempDir,
}

impl Drop for Door {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn door(drain_secs: &str) -> Door {
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_mjolnir-blob-door"))
        .env("BLOB_DOOR_BIND", addr.to_string())
        .env("BLOB_DOOR_BACKEND", "memory")
        .env("BLOB_DOOR_CACHE_DIR", cache.path())
        .env("BLOB_DOOR_DRAIN_SECS", drain_secs)
        .env_remove("BLOB_DOOR_GATEWAY_BIND")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let door = Door {
        child,
        addr,
        _cache: cache,
    };
    let start = Instant::now();
    while TcpStream::connect(addr).is_err() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "door never bound"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    door
}

/// Send the head and first half of a PUT, and wait until the door is reading it.
fn half_put(door: &Door, body: &[u8]) -> TcpStream {
    let mut conn = TcpStream::connect(door.addr).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        conn,
        "PUT /storage/blob/b3/{} HTTP/1.1\r\nhost: door\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        hash_to_base58(&blake3_bytes(body)),
        body.len()
    )
    .unwrap();
    conn.write_all(&body[..body.len() / 2]).unwrap();
    let incoming = door._cache.path().join("incoming");
    let start = Instant::now();
    while std::fs::read_dir(&incoming).unwrap().count() == 0 {
        assert!(start.elapsed() < Duration::from_secs(10), "PUT not started");
        std::thread::sleep(Duration::from_millis(10));
    }
    conn
}

fn terminate(door: &Door) {
    let ok = Command::new("kill")
        .args(["-TERM", &door.child.id().to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

fn wait_refused(addr: SocketAddr) {
    let start = Instant::now();
    while TcpStream::connect(addr).is_ok() {
        assert!(start.elapsed() < Duration::from_secs(5), "still accepting");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn sigterm_lets_an_open_upload_finish() {
    let mut door = door("20");
    let body = vec![7u8; 200_000];
    let mut conn = half_put(&door, &body);
    terminate(&door);
    wait_refused(door.addr);
    conn.write_all(&body[body.len() / 2..]).unwrap();
    let mut reply = String::new();
    conn.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 201"), "{reply}");
    assert!(door.child.wait().unwrap().success());
}

#[test]
fn sigterm_does_not_wait_for_a_stalled_upload() {
    let mut door = door("1");
    let _stalled = half_put(&door, &vec![9u8; 200_000]);
    let start = Instant::now();
    terminate(&door);
    assert!(door.child.wait().unwrap().success());
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(900), "{took:?}");
    assert!(took < Duration::from_secs(8), "{took:?}");
}
