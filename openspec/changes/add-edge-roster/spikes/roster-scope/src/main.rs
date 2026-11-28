//! Isolated check of moq-net 4a6f522 announced() under a full grant root.
//! Not an edge route.

use moq_net::announce::{Consumer, Event};
use moq_net::origin::RouteOptions;
use moq_net::{Instance, Pattern, Patterns};

const ROOT: &str = "t/owner/~open/r1";
const SIBLING: &str = "t/other/~open/r2";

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
        Event::Present(a) | Event::Absent(a) | Event::Offline(a) | Event::Unavailable(a) | Event::Available(a) => a,
    };
    announce.prefix.to_string()
}

fn drain(listed: &mut Consumer) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(event) = listed.try_next() {
        out.push(format!("{} {}", kind(&event), prefix(&event)));
    }
    out
}

#[tokio::main]
async fn main() {
    let producer = moq_tokio::origin::spawn();
    let patterns = Patterns::from(Pattern::all());
    let mut listed = producer
        .consume()
        .scope(ROOT, &patterns)
        .expect("scope")
        .announced();
    println!("root={}", listed.root());
    let idle = drain(&mut listed);
    println!("case=idle events={}", idle.len());
    assert!(idle.is_empty(), "{idle:?}");

    let visible = producer
        .route(format!("{ROOT}/alice/cam"), RouteOptions::default())
        .expect("visible route");
    let hidden = producer
        .route(format!("{ROOT}/alice/.hidden"), RouteOptions::default())
        .expect("hidden route");
    let sibling = producer
        .route(format!("{SIBLING}/bob/cam"), RouteOptions::default())
        .expect("sibling route");
    tokio::task::yield_now().await;
    let seen = drain(&mut listed);
    println!("case=visible-hidden-sibling events={seen:?}");
    assert_eq!(seen, vec!["present alice/cam".to_string()]);

    let mut hidden_view = producer
        .consume()
        .scope(ROOT, &patterns)
        .expect("hidden scope")
        .with_hidden(true)
        .announced();
    tokio::task::yield_now().await;
    let mut hidden_seen = drain(&mut hidden_view);
    hidden_seen.sort();
    println!("case=with-hidden events={hidden_seen:?}");
    assert_eq!(
        hidden_seen,
        vec![
            "present alice/.hidden".to_string(),
            "present alice/cam".to_string(),
        ]
    );

    let mut sibling_view = producer
        .consume()
        .scope(SIBLING, &patterns)
        .expect("sibling scope")
        .announced();
    tokio::task::yield_now().await;
    let sibling_seen = drain(&mut sibling_view);
    println!("case=sibling-grant events={sibling_seen:?}");
    assert_eq!(sibling_seen, vec!["present bob/cam".to_string()]);

    let first = "01900000-0000-7000-8000-000000000001".parse::<Instance>().unwrap();
    let second = "01900000-0000-7000-8000-000000000002".parse::<Instance>().unwrap();
    let old = producer
        .route(
            format!("{ROOT}/carol/cam"),
            RouteOptions::default().with_instance(first, 0),
        )
        .expect("old instance");
    tokio::task::yield_now().await;
    let started = drain(&mut listed);
    println!("case=replacement-start events={started:?}");
    assert_eq!(started, vec!["present carol/cam".to_string()]);

    let new = producer
        .route(
            format!("{ROOT}/carol/cam"),
            RouteOptions::default().with_instance(second, 1),
        )
        .expect("new instance");
    drop(old);
    tokio::task::yield_now().await;
    let during = drain(&mut listed);
    println!("case=replacement-while-covered events={during:?}");
    assert!(during.is_empty(), "{during:?}");

    drop(new);
    tokio::task::yield_now().await;
    let ended = drain(&mut listed);
    println!("case=replacement-last-end events={ended:?}");
    assert_eq!(ended, vec!["absent carol/cam".to_string()]);

    drop(visible);
    drop(hidden);
    drop(sibling);
    println!("roster-scope=pass");
}
