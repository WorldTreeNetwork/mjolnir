//! Pooled-session namespace proof on moq-net 4a6f522.
//!
//! An in-memory MoQ session on `kio`'s simulator. No sockets, no Framework host.
//! The server publishes from an origin scoped the way `Cluster::subscriber` scopes
//! a token (`scope(token.root, patterns)`), and `Server::with_publisher` is the
//! handle the relay installs for that subscriber. The client origin is a fresh
//! `Producer::new`, the same shape as `moq_session::dial`.
//!
//! Does not repeat the synthetic absolute-origin cases in `roster-scope`.

use std::future::Future;
use std::time::Duration;

use moq_net::announce::Event;
use moq_net::origin::{Config, RouteOptions};
use moq_net::{Client, Pattern, Patterns, Server, Version};

const ROOT: &str = "t/owner/~open/r1";
const SIBLING: &str = "t/other/~open/r2";
const ALPN: &str = "moq-lite-07-wip";

struct Held {
    origin: moq_net::origin::Producer,
    _session: (moq_net::Session, moq_net::Session),
    _routes: Vec<moq_net::origin::Route>,
}

fn kind(event: &Event) -> &'static str {
    match event {
        Event::Present(_) => "present",
        Event::Absent(_) => "absent",
        Event::Offline(_) => "offline",
        Event::Unavailable(_) => "unavailable",
        Event::Available(_) => "available",
    }
}

fn prefix(event: &Event) -> String {
    let announce = match event {
        Event::Present(a)
        | Event::Absent(a)
        | Event::Offline(a)
        | Event::Unavailable(a)
        | Event::Available(a) => a,
    };
    announce.prefix.to_string()
}

fn spawn_origin() -> moq_net::origin::Producer {
    let (producer, driver) = moq_net::origin::Producer::new(Config::default());
    drop(kio::clock::sim::spawn(moq_net::time::run(driver)));
    producer
}

fn publish(cluster: &moq_net::origin::Producer, path: &str) -> moq_net::origin::Route {
    let route = cluster
        .route(path, RouteOptions::default())
        .unwrap_or_else(|err| panic!("route {path}: {err}"));
    route
        .announce()
        .unwrap_or_else(|err| panic!("announce {path}: {err}"));
    route
}

fn percent_decode_once(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Gateway identity, not a second alphabet. Hidden segments and encoded or
/// control aliases are out. A dot inside a segment stays.
fn accept_suffix(raw: &str) -> bool {
    if raw.is_empty() || raw.contains('%') || raw.contains('\\') {
        return false;
    }
    if raw.chars().any(|c| c.is_control()) {
        return false;
    }
    let full = format!("{ROOT}/{raw}");
    if full.len() > 4096 || full.split('/').count() > 32 {
        return false;
    }
    raw.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.starts_with('.')
    })
}

fn synced(listed: &moq_net::announce::Consumer) -> bool {
    matches!(
        listed.poll_synced(&kio::Waiter::noop()),
        std::task::Poll::Ready(())
    )
}

fn sse_data(suffix: &str) -> String {
    format!("data: {}\n\n", serde_json::to_string(suffix).expect("json"))
}

async fn names(origin: &moq_net::origin::Producer) -> Vec<String> {
    let mut listed = origin.consume().announced();
    let mut out = Vec::new();
    loop {
        match kio::clock::timeout(Duration::from_millis(30), listed.next()).await {
            Ok(Some(event)) => out.push(format!("{} {}", kind(&event), prefix(&event))),
            _ => break,
        }
    }
    out.sort();
    out
}

async fn join_ready<A, B>(a: A, b: B) -> (A::Output, B::Output)
where
    A: Future,
    B: Future,
{
    let mut a = std::pin::pin!(a);
    let mut b = std::pin::pin!(b);
    let mut left_out = None;
    let mut right_out = None;
    std::future::poll_fn(move |cx| {
        if left_out.is_none() {
            if let std::task::Poll::Ready(value) = a.as_mut().poll(cx) {
                left_out = Some(value);
            }
        }
        if right_out.is_none() {
            if let std::task::Poll::Ready(value) = b.as_mut().poll(cx) {
                right_out = Some(value);
            }
        }
        if left_out.is_some() && right_out.is_some() {
            std::task::Poll::Ready((left_out.take().unwrap(), right_out.take().unwrap()))
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

fn show(lines: &[String]) -> String {
    if lines.is_empty() {
        "empty".to_string()
    } else {
        lines.join(" | ")
    }
}

async fn dial_version(alpn: &str, patterns: &str, run_server: bool, latency: Duration, probe: bool) -> Held {
    let cluster = spawn_origin();
    let routes = vec![
        publish(&cluster, &format!("{ROOT}/alice/cam")),
        publish(&cluster, &format!("{ROOT}/alice/.hidden")),
        publish(&cluster, &format!("{ROOT}/bob/cam")),
        publish(&cluster, &format!("{SIBLING}/carol/cam")),
    ];

    let scoped = cluster
        .scope(
            ROOT,
            &Patterns::from(patterns.parse::<Pattern>().expect("pattern")),
        )
        .unwrap_or_else(|err| panic!("scope {patterns}: {err}"));
    println!("server-scope {patterns} {}", show(&names(&scoped).await));
    let client_origin = spawn_origin();
    let version: Version = alpn.parse().expect("version");
    let mut transport = moq_net::transport::memory::Config::default();
    transport.protocol = Some(version.alpn().to_string());
    transport.latency = latency;
    let (client_io, server_io) = moq_net::transport::memory::pair(transport);
    let dial = Client::new()
        .with_versions(version.into())
        .with_subscriber(client_origin.clone());
    let serve = Server::new()
        .with_versions(version.into())
        .with_publisher(scoped.consume());
    let now = kio::clock::now();
    let client_half = async {
        let (session, driver) = dial
            .connect(now, client_io)
            .await
            .expect("client handshake");
        drop(kio::clock::sim::spawn(moq_net::time::run(driver)));
        session
    };
    let server_half = async {
        let (session, driver) = serve
            .accept(now, server_io)
            .await
            .expect("server handshake");
        if run_server {
            drop(kio::clock::sim::spawn(moq_net::time::run(driver)));
        }
        session
    };
    let (client_session, server_session) = join_ready(client_half, server_half).await;

    let mut probe_cursor = client_origin.consume().announced();
    let mut saw = false;
    if !probe {
        return Held {
            origin: client_origin,
            _session: (client_session, server_session),
            _routes: routes,
        };
    }
    for _ in 0..40 {
        match kio::clock::timeout(Duration::from_millis(50), probe_cursor.next()).await {
            Ok(Some(_)) => saw = true,
            Ok(None) => break,
            Err(_) if saw => break,
            Err(_) => {}
        }
    }
    if probe && run_server && !saw && !patterns.contains(".hidden") {
        panic!("no announcement crossed the session for {patterns} on {alpn}");
    }
    Held {
        origin: client_origin,
        _session: (client_session, server_session),
        _routes: routes,
    }
}

async fn dial(patterns: &str) -> Held {
    dial_version(ALPN, patterns, true, Duration::ZERO, true).await
}

/// Cold roster cursor on Lite06. The dial-shaped watch is the hidden consumer
/// held for the whole read. Sync is `poll_synced` after this cursor has read
/// its own initial events, not a quiet interval.
async fn cold(origin: &moq_net::origin::Producer, label: &str) -> Vec<String> {
    let watch = origin.consume().with_hidden(true).announced();
    let mut roster = origin.consume().announced();
    println!(
        "{label} watch-retained {} synced-before {}",
        !watch.is_closed(),
        synced(&roster)
    );
    let mut lines = Vec::new();
    let mut reads = 0u32;
    while !synced(&roster) && !roster.is_closed() && reads < 32 {
        match kio::clock::timeout(Duration::from_millis(50), roster.next()).await {
            Ok(Some(event)) => lines.push(format!("{} {}", kind(&event), prefix(&event))),
            Ok(None) | Err(_) => break,
        }
        reads += 1;
    }
    lines.sort();
    println!(
        "{label} reads {reads} synced-after {} closed {} {}",
        synced(&roster),
        roster.is_closed(),
        show(&lines)
    );
    lines
}

async fn lite06() {
    let full = dial_version("moq-lite-06", "**", true, Duration::ZERO, true).await;
    let lines = cold(&full.origin, "lite06-cold").await;
    let relative = lines.iter().all(|line| !line.contains(ROOT));
    println!("lite06-relative {relative}");
    let narrow = cold(
        &dial_version("moq-lite-06", "alice/**", true, Duration::ZERO, true)
            .await
            .origin,
        "lite06-narrow",
    )
    .await;
    println!(
        "lite06-narrow-only-alice {}",
        narrow == vec!["present alice/cam".to_string()]
    );

    let quiet = dial_empty().await;
    let empty_lines = cold(&quiet.origin, "lite06-empty").await;
    println!("lite06-empty-events {}", empty_lines.len());

    let stalled = dial_version("moq-lite-06", "**", true, Duration::from_secs(2), false).await;
    let _watch = stalled.origin.consume().with_hidden(true).announced();
    let roster = stalled.origin.consume().announced();
    println!(
        "lite06-delayed synced-at-open {} closed {}",
        synced(&roster),
        roster.is_closed()
    );
    kio::clock::sleep(Duration::from_secs(1)).await;
    println!(
        "lite06-delayed synced-after-1s {} closed {}",
        synced(&roster),
        roster.is_closed()
    );

    let live = dial_version("moq-lite-06", "**", true, Duration::ZERO, true).await;
    let mut ending = live.origin.consume().announced();
    while !synced(&ending) && !ending.is_closed() {
        if kio::clock::timeout(Duration::from_millis(50), ending.next())
            .await
            .ok()
            .flatten()
            .is_none()
        {
            break;
        }
    }
    drop(live);
    kio::clock::sleep(Duration::from_millis(50)).await;
    println!(
        "lite06-closed synced {} closed {}",
        synced(&ending),
        ending.is_closed()
    );
}

async fn dial_empty() -> Held {
    let cluster = spawn_origin();
    let client_origin = spawn_origin();
    let version: Version = "moq-lite-06".parse().expect("version");
    let patterns = Patterns::from(Pattern::all());
    let scoped = cluster.scope(ROOT, &patterns).expect("scope");
    let mut transport = moq_net::transport::memory::Config::default();
    transport.protocol = Some(version.alpn().to_string());
    let (client_io, server_io) = moq_net::transport::memory::pair(transport);
    let dial = Client::new()
        .with_versions(version.into())
        .with_subscriber(client_origin.clone());
    let serve = Server::new()
        .with_versions(version.into())
        .with_publisher(scoped.consume());
    let now = kio::clock::now();
    let client_half = async {
        let (session, driver) = dial.connect(now, client_io).await.expect("empty client");
        drop(kio::clock::sim::spawn(moq_net::time::run(driver)));
        session
    };
    let server_half = async {
        let (session, driver) = serve.accept(now, server_io).await.expect("empty server");
        drop(kio::clock::sim::spawn(moq_net::time::run(driver)));
        session
    };
    let (client_session, server_session) = join_ready(client_half, server_half).await;
    Held {
        origin: client_origin,
        _session: (client_session, server_session),
        _routes: Vec::new(),
    }
}

fn main() {
    kio::clock::sim::run(async {
        let full_held = dial("**").await;
        let full = names(&full_held.origin).await;
        println!("full-root-wire {}", show(&full));

        let rescoped = full_held
            .origin
            .scope(ROOT, &Patterns::from(Pattern::all()))
            .expect("client rescope");
        println!("rescope-full-root {}", show(&names(&rescoped).await));
        let direct: Vec<_> = full
            .iter()
            .filter(|line| line.starts_with("present "))
            .cloned()
            .collect();
        println!("direct-relative {}", show(&direct));

        let narrow = names(&dial("alice/**").await.origin).await;
        println!("narrow-alice {}", show(&narrow));

        let literal = names(&dial("alice/.hidden/**").await.origin).await;
        println!("literal-head {}", show(&literal));
        let literal_kept: Vec<_> = literal
            .iter()
            .filter(|line| {
                line.starts_with("present ") && accept_suffix(line.trim_start_matches("present "))
            })
            .cloned()
            .collect();
        println!("literal-head-every-segment {}", show(&literal_kept));

        let wire_name = "alice/%63am";
        let decoded = percent_decode_once(wire_name).expect("decode");
        println!("percent-decode {wire_name} -> {decoded}");
        println!(
            "accept-decoded {}",
            if accept_suffix(&decoded) {
                "kept"
            } else {
                "dropped"
            }
        );
        println!(
            "accept-literal {}",
            if accept_suffix(wire_name) {
                "kept"
            } else {
                "dropped"
            }
        );
        let evil = "alice/cam\n\nevent: present\ndata: bob/cam";
        println!(
            "accept-controls {}",
            if accept_suffix(evil) {
                "kept"
            } else {
                "dropped"
            }
        );
        let raw = format!("data: {evil}\n\n");
        println!("sse-raw-field-breaks {}", raw.matches("\n\n").count());
        println!("sse-json {}", sse_data(evil).replace('\n', "\\n"));
        println!(
            "accept-inner-dot {}",
            if accept_suffix("alice/cam.main") { "kept" } else { "dropped" }
        );
        println!(
            "accept-utf8 {}",
            if accept_suffix("alice/cäm") { "kept" } else { "dropped" }
        );
        let wide = "a".repeat(4090);
        println!(
            "accept-over-4096 {}",
            if accept_suffix(&wide) { "kept" } else { "dropped" }
        );
        lite06().await;
    });
}
