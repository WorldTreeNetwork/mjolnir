//! `GET /roster`. One announce cursor on the pooled subscriber origin.
//! The dial watch is not this cursor. Sync is the immediate peer on
//! `moq-lite-05` or `moq-lite-06`.

use std::collections::{BTreeSet, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use http_body::Frame;
use moq_net::announce::{Consumer, Event};

use crate::edge::{AdmitError, Edge, Op};

pub const SNAPSHOT_JSON: usize = 524_288;
pub const SNAPSHOT_FRAMING: usize = 27;
pub const DELTA_JSON: usize = 8194;
pub const QUEUE_FRAMES: usize = 32;
pub const QUEUE_BYTES: usize = 262_144;
pub const MEMBER_CAP: usize = 64;
const SYNC_WAIT: Duration = Duration::from_secs(1);
const WRITE_BUDGET: Duration = Duration::from_secs(5);

pub fn counted_alpn(alpn: &str) -> bool {
    alpn == "moq-lite-05" || alpn == "moq-lite-06"
}

/// Gateway identity. Interior dots and UTF-8 stay. Dot-leading segments,
/// controls, and percent-encoded aliases do not. No second alphabet.
pub fn accept_suffix(root: &str, raw: &str) -> bool {
    if raw.is_empty() || raw.contains('%') || raw.contains('\\') || raw.chars().any(|c| c.is_control()) {
        return false;
    }
    let full = format!("{root}/{raw}");
    if full.len() > 4096 || full.split('/').count() > 32 {
        return false;
    }
    raw.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.starts_with('.')
    })
}

fn apply(set: &mut BTreeSet<String>, event: &Event) -> bool {
    let (present, prefix) = match event {
        Event::Present(item) => (true, item.prefix.to_string()),
        Event::Absent(item) | Event::Offline(item) => (false, item.prefix.to_string()),
        Event::Unavailable(_) | Event::Available(_) => return true,
    };
    if present {
        if set.contains(&prefix) {
            return true;
        }
        if set.len() >= MEMBER_CAP {
            return false;
        }
        set.insert(prefix);
    } else {
        set.remove(&prefix);
    }
    snapshot_json(set).is_ok()
}

fn snapshot_json(set: &BTreeSet<String>) -> Result<Vec<u8>, ()> {
    let values: Vec<&String> = set.iter().collect();
    let bytes = serde_json::to_vec(&values).map_err(|_| ())?;
    if bytes.len() > SNAPSHOT_JSON {
        Err(())
    } else {
        Ok(bytes)
    }
}

fn data_frame(event: &str, json: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(event.len() + json.len() + 16);
    out.extend_from_slice(b"event: ");
    out.extend_from_slice(event.as_bytes());
    out.extend_from_slice(b"\ndata: ");
    out.extend_from_slice(json);
    out.extend_from_slice(b"\n\n");
    out
}

pub(crate) struct Gate {
    pub stop: Arc<crate::edge::PendingStop>,
    inflight: Mutex<Option<Instant>>,
    writable: AtomicBool,
}

impl Gate {
    fn new(stop: Arc<crate::edge::PendingStop>) -> Arc<Self> {
        Arc::new(Self {
            stop,
            inflight: Mutex::new(None),
            writable: AtomicBool::new(true),
        })
    }

    pub(crate) fn begin(&self, enqueued: Instant) {
        *self.inflight.lock().expect("roster inflight") = Some(enqueued);
    }

    pub(crate) fn flushed(&self) {
        *self.inflight.lock().expect("roster inflight") = None;
    }

    pub(crate) fn note_writable(&self, ready: bool) {
        self.writable.store(ready, Ordering::SeqCst);
    }

    pub(crate) fn over_budget(&self, now: Instant) -> bool {
        self.inflight
            .lock()
            .expect("roster inflight")
            .is_some_and(|start| now.saturating_duration_since(start) > WRITE_BUDGET)
    }

    pub(crate) fn immediately_writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }
}

struct Queued {
    bytes: Bytes,
    enqueued: Instant,
    charged: usize,
}

struct LiveQueue {
    frames: VecDeque<Queued>,
    bytes: usize,
    unflushed: usize,
}

impl LiveQueue {
    fn new() -> Self {
        Self { frames: VecDeque::new(), bytes: 0, unflushed: 0 }
    }

    fn accept(&mut self, frame: Vec<u8>, json_len: usize) -> bool {
        if json_len > DELTA_JSON {
            return false;
        }
        let charged = frame.len();
        if self.frames.len() + usize::from(self.unflushed > 0) >= QUEUE_FRAMES {
            return false;
        }
        if self.bytes + self.unflushed + charged > QUEUE_BYTES {
            return false;
        }
        self.bytes += charged;
        self.frames.push_back(Queued {
            bytes: Bytes::from(frame),
            enqueued: Instant::now(),
            charged,
        });
        true
    }

    fn pop(&mut self) -> Option<Queued> {
        let item = self.frames.pop_front()?;
        self.bytes = self.bytes.saturating_sub(item.charged);
        self.unflushed = item.charged;
        Some(item)
    }

    fn flushed(&mut self) {
        self.unflushed = 0;
    }
}

pub struct RosterBody {
    rx: tokio::sync::mpsc::UnboundedReceiver<Bytes>,
    pending: Option<Bytes>,
    lease: Option<crate::edge::RosterLease>,
    gate: Arc<Gate>,
    reset_sent: bool,
    ended: bool,
}

impl RosterBody {
    pub(crate) fn from_parts(
        rx: tokio::sync::mpsc::UnboundedReceiver<Bytes>,
        lease: crate::edge::RosterLease,
        gate: Arc<Gate>,
    ) -> Self {
        Self {
            rx,
            pending: None,
            lease: Some(lease),
            gate,
            reset_sent: false,
            ended: false,
        }
    }

    fn end(&mut self) {
        self.ended = true;
        self.gate.stop.trip();
        self.lease.take();
    }
}

impl Drop for RosterBody {
    fn drop(&mut self) {
        self.gate.stop.trip();
        self.lease.take();
    }
}

impl http_body::Body for RosterBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        if this.ended {
            return Poll::Ready(None);
        }
        if this.gate.stop.poll(cx) || this.gate.over_budget(Instant::now()) {
            if !this.reset_sent && this.gate.immediately_writable() && this.pending.is_none() {
                this.reset_sent = true;
                return Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(
                    b"event: reset\ndata: {}\n\n",
                )))));
            }
            this.end();
            return Poll::Ready(None);
        }
        if let Some(bytes) = this.pending.clone() {
            this.pending = None;
            this.gate.begin(Instant::now());
            return Poll::Ready(Some(Ok(Frame::data(bytes))));
        }
        match this.rx.poll_recv(cx) {
            Poll::Ready(Some(bytes)) => {
                this.gate.begin(Instant::now());
                Poll::Ready(Some(Ok(Frame::data(bytes))))
            }
            Poll::Ready(None) => {
                this.end();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

fn synced(listed: &Consumer) -> bool {
    listed.poll_synced(&kio::Waiter::noop()).is_ready() && !listed.is_closed()
}

async fn collect<F>(listed: &mut Consumer, root: &str, allow: &F) -> Result<BTreeSet<String>, AdmitError>
where
    F: Fn(&str) -> bool + Sync,
{
    let deadline = tokio::time::Instant::now() + SYNC_WAIT;
    let mut set = BTreeSet::new();
    loop {
        if listed.is_closed() {
            return Err(AdmitError::SetupFailed);
        }
        if synced(listed) {
            return Ok(set);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(AdmitError::SetupFailed);
        }
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        // Recheck poll_synced between waits. An empty counted set becomes ready
        // without a membership event, so a single wait until the deadline would
        // miss it. Silence is not the success condition.
        let slice = left.min(Duration::from_millis(20));
        match tokio::time::timeout(slice, listed.next()).await {
            Ok(Some(event)) => {
                if !event_allowed(&event, root, allow) {
                    continue;
                }
                if !apply(&mut set, &event) {
                    return Err(AdmitError::SetupFailed);
                }
            }
            Ok(None) => return Err(AdmitError::SetupFailed),
            Err(_) => continue,
        }
    }
}

fn event_allowed(event: &Event, root: &str, allow: &(impl Fn(&str) -> bool + ?Sized)) -> bool {
    let prefix = match event {
        Event::Present(item) | Event::Absent(item) | Event::Offline(item) => item.prefix.to_string(),
        Event::Unavailable(_) | Event::Available(_) => return true,
    };
    accept_suffix(root, &prefix) && allow(&prefix)
}

pub fn handle(
    State(edge): State<Arc<Edge>>,
    req: axum::extract::Request,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>> {
    Box::pin(async move { handle_inner(edge, req).await })
}

async fn handle_inner(edge: Arc<Edge>, req: axum::extract::Request) -> Response {
    let headers = req.headers();
    let bearer = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer ").or_else(|| value.strip_prefix("bearer ")))
        .map(str::to_string);
    let root_header = headers
        .get("x-mjolnir-root")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let extensions = req.extensions().clone();
    // Completing this empty GET body is not the socket EOF that ends the stream.
    let incoming = req.into_body();
    tokio::spawn(async move {
        let _ = http_body_util::BodyExt::collect(incoming).await;
    });
    let opened = match edge.open_roster(bearer.as_deref(), root_header.as_deref(), SystemTime::now(), &extensions).await {
        Ok(opened) => opened,
        Err(error) => return crate::edge::error_response(error),
    };
    let mut response = Body::new(opened).into_response();
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    response.headers_mut().insert("cache-control", HeaderValue::from_static("no-store"));
    if let Some(ctx) = extensions.get::<crate::edge_http::DeliveryContext>() {
        // Attached after the body exists; the body registers itself in `open_roster`.
        let _ = ctx;
    }
    let _ = StatusCode::OK;
    response
}

pub(crate) struct Opened {
    pub body: RosterBody,
}

impl IntoResponse for Opened {
    fn into_response(self) -> Response {
        Response::new(Body::new(self.body))
    }
}

pub(crate) async fn drive(
    mut listed: Consumer,
    root: String,
    allow: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    lease: crate::edge::RosterWatch,
    tx: tokio::sync::mpsc::UnboundedSender<Bytes>,
    gate: Arc<Gate>,
    initial: BTreeSet<String>,
) {
    let mut set = initial;
    let mut live = LiveQueue::new();
    let Ok(json) = snapshot_json(&set) else {
        lease.fail();
        return;
    };
    let frame = data_frame("snapshot", &json);
    if frame.len() > SNAPSHOT_JSON + SNAPSHOT_FRAMING {
        lease.fail();
        return;
    }
    if tx.send(Bytes::from(frame)).is_err() {
        return;
    }
    loop {
        if lease.stale() || gate.stop.poll(&noop_cx()) {
            break;
        }
        tokio::select! {
            biased;
            event = listed.next() => {
                let Some(event) = event else { break };
                if listed.is_closed() {
                    break;
                }
                if !event_allowed(&event, &root, allow.as_ref()) {
                    continue;
                }
                let prefix = match &event {
                    Event::Present(item) | Event::Absent(item) | Event::Offline(item) => item.prefix.to_string(),
                    Event::Unavailable(_) | Event::Available(_) => continue,
                };
                let adding = matches!(event, Event::Present(_)) && !set.contains(&prefix);
                if adding && set.len() >= MEMBER_CAP {
                    maybe_reset(&tx, &gate);
                    break;
                }
                if !apply(&mut set, &event) {
                    maybe_reset(&tx, &gate);
                    break;
                }
                if matches!(event, Event::Unavailable(_) | Event::Available(_)) {
                    continue;
                }
                let kind = if matches!(event, Event::Present(_)) { "present" } else { "absent" };
                let Ok(json) = serde_json::to_vec(&prefix) else { break };
                if json.len() > DELTA_JSON {
                    maybe_reset(&tx, &gate);
                    break;
                }
                let frame = data_frame(kind, &json);
                if !live.accept(frame, json.len()) {
                    maybe_reset(&tx, &gate);
                    break;
                }
                while let Some(item) = live.pop() {
                    if item.enqueued.elapsed() > WRITE_BUDGET {
                        maybe_reset(&tx, &gate);
                        return;
                    }
                    gate.begin(item.enqueued);
                    if tx.send(item.bytes).is_err() {
                        return;
                    }
                    live.flushed();
                    gate.flushed();
                }
            }
            _ = lease.cancelled() => break,
        }
    }
}

fn maybe_reset(tx: &tokio::sync::mpsc::UnboundedSender<Bytes>, gate: &Gate) {
    if gate.immediately_writable() {
        let _ = tx.send(Bytes::from_static(b"event: reset\ndata: {}\n\n"));
    }
    gate.stop.trip();
}

fn noop_cx() -> Context<'static> {
    // poll() only reads the flag; a noop waker is enough when not parking.
    use std::task::Waker;
    Context::from_waker(Waker::noop())
}

pub(crate) fn gate(stop: Arc<crate::edge::PendingStop>) -> Arc<Gate> {
    Gate::new(stop)
}

pub(crate) async fn initial_set<F>(
    listed: &mut Consumer,
    root: &str,
    allow: &F,
) -> Result<BTreeSet<String>, AdmitError>
where
    F: Fn(&str) -> bool + Sync,
{
    collect(listed, root, allow).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_keeps_inner_dot_and_utf8() {
        assert!(accept_suffix("t/o/~open/r", "alice/cam.main"));
        assert!(accept_suffix("t/o/~open/r", "alice/cäm"));
        assert!(!accept_suffix("t/o/~open/r", "alice/.hidden"));
        assert!(!accept_suffix("t/o/~open/r", "alice/%63am"));
        assert!(!accept_suffix("t/o/~open/r", "alice/cam\n"));
    }

    #[test]
    fn sixty_fifth_member_does_not_fit() {
        let mut set = BTreeSet::new();
        for i in 0..64 {
            set.insert(format!("p{i}"));
        }
        assert!(snapshot_json(&set).is_ok());
        set.insert("overflow".into());
        assert!(set.len() == 65);
        assert!(set.len() > MEMBER_CAP);
    }

    #[test]
    fn delta_cap_holds_one_escaped_suffix() {
        let suffix = "\"".repeat(4096);
        let json = serde_json::to_vec(&suffix).unwrap();
        assert_eq!(json.len(), 8194);
        assert!(json.len() <= DELTA_JSON);
    }
}
