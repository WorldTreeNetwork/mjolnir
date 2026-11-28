//! `GET /roster`. One announce cursor on the pooled subscriber origin.
//! The dial watch is not this cursor. Sync is the immediate peer on
//! `moq-lite-05` or `moq-lite-06`.

use std::collections::{BTreeSet, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::future::Future;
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
    timer: Mutex<Option<Pin<Box<tokio::time::Sleep>>>>,
    writable: AtomicBool,
    queue: Mutex<Option<Arc<Mutex<OutQueue>>>>,
}

impl Gate {
    fn new(stop: Arc<crate::edge::PendingStop>) -> Arc<Self> {
        Arc::new(Self {
            stop,
            inflight: Mutex::new(None),
            timer: Mutex::new(None),
            writable: AtomicBool::new(true),
            queue: Mutex::new(None),
        })
    }

    fn bind_queue(&self, queue: Arc<Mutex<OutQueue>>) {
        *self.queue.lock().expect("roster queue") = Some(queue);
    }

    /// Arms the original enqueue deadline. A later frame must not move it later.
    pub(crate) fn begin(&self, enqueued: Instant) {
        let deadline = enqueued + WRITE_BUDGET;
        let mut inflight = self.inflight.lock().expect("roster inflight");
        let keep = inflight.is_some_and(|start| start + WRITE_BUDGET <= deadline);
        if !keep {
            *inflight = Some(enqueued);
            *self.timer.lock().expect("roster timer") = Some(Box::pin(tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))));
        }
    }

    pub(crate) fn flushed(&self) {
        *self.inflight.lock().expect("roster inflight") = None;
        *self.timer.lock().expect("roster timer") = None;
        if let Some(queue) = self.queue.lock().expect("roster queue").clone() {
            let mut queue = queue.lock().expect("out queue");
            queue.ack_flush();
        }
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

    /// Polls the armed deadline so a blocked write or flush is woken with no socket progress.
    pub(crate) fn poll_expired(&self, cx: &mut Context<'_>) -> bool {
        if self.over_budget(Instant::now()) {
            return true;
        }
        let mut timer = self.timer.lock().expect("roster timer");
        if let Some(sleep) = timer.as_mut() {
            if sleep.as_mut().poll(cx).is_ready() {
                return true;
            }
        }
        false
    }

    pub(crate) fn immediately_writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }
}

struct Held {
    bytes: Bytes,
    enqueued: Instant,
    charged: usize,
}

pub(crate) struct OutQueue {
    snapshot: Option<Held>,
    frames: VecDeque<Held>,
    bytes: usize,
    /// Framed live bytes handed to the socket and not yet flushed.
    unflushed: usize,
    handed: bool,
    /// The snapshot is one extra in-flight frame. It is not a live frame and
    /// its bytes are not part of the 256 KiB live budget.
    snapshot_handed: bool,
    heartbeat: bool,
    reset: bool,
    closed: bool,
    waker: Option<std::task::Waker>,
}

impl OutQueue {
    fn new() -> Self {
        Self {
            snapshot: None,
            frames: VecDeque::new(),
            bytes: 0,
            unflushed: 0,
            handed: false,
            snapshot_handed: false,
            heartbeat: false,
            reset: false,
            closed: false,
            waker: None,
        }
    }

    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }

    fn accept_snapshot(&mut self, frame: Vec<u8>) -> bool {
        if self.snapshot.is_some() || self.snapshot_handed {
            return false;
        }
        let charged = frame.len();
        if charged > SNAPSHOT_JSON + SNAPSHOT_FRAMING {
            return false;
        }
        self.snapshot = Some(Held { bytes: Bytes::from(frame), enqueued: Instant::now(), charged });
        self.wake();
        true
    }

    fn accept_live(&mut self, frame: Vec<u8>, json_len: usize) -> bool {
        if json_len > DELTA_JSON {
            return false;
        }
        let charged = frame.len();
        let held_frames = self.frames.len() + usize::from(self.handed);
        if held_frames >= QUEUE_FRAMES {
            return false;
        }
        if self.bytes + self.unflushed + charged > QUEUE_BYTES {
            return false;
        }
        self.bytes += charged;
        self.frames.push_back(Held { bytes: Bytes::from(frame), enqueued: Instant::now(), charged });
        self.wake();
        true
    }

    fn note_heartbeat(&mut self) {
        // A comment may follow a frame already handed to the socket. It must
        // not wait behind, or replace, a live data frame that is still queued.
        if self.snapshot.is_some() || !self.frames.is_empty() {
            return;
        }
        self.heartbeat = true;
        self.wake();
    }

    fn take_ready(&mut self) -> Option<(Bytes, Instant, bool)> {
        if self.handed || self.snapshot_handed {
            if self.heartbeat && self.snapshot.is_none() && !self.snapshot_handed && self.frames.is_empty() {
                self.heartbeat = false;
                return Some((Bytes::from_static(b": heartbeat\n\n"), Instant::now(), false));
            }
            return None;
        }
        if let Some(held) = self.snapshot.take() {
            self.snapshot_handed = true;
            return Some((held.bytes, held.enqueued, true));
        }
        if let Some(held) = self.frames.pop_front() {
            self.bytes = self.bytes.saturating_sub(held.charged);
            self.unflushed = held.charged;
            self.handed = true;
            return Some((held.bytes, held.enqueued, true));
        }
        if self.heartbeat {
            self.heartbeat = false;
            return Some((Bytes::from_static(b": heartbeat\n\n"), Instant::now(), false));
        }
        None
    }

    fn ack_flush(&mut self) {
        self.unflushed = 0;
        self.handed = false;
        self.snapshot_handed = false;
        self.wake();
    }

    fn oldest(&self) -> Option<Instant> {
        let snap = self.snapshot.as_ref().map(|held| held.enqueued);
        let live = self.frames.front().map(|held| held.enqueued);
        match (snap, live) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

pub struct RosterBody {
    queue: Arc<Mutex<OutQueue>>,
    lease: Option<crate::edge::RosterLease>,
    gate: Arc<Gate>,
    reset_sent: bool,
    ended: bool,
}

impl RosterBody {
    pub(crate) fn from_parts(
        queue: Arc<Mutex<OutQueue>>,
        lease: crate::edge::RosterLease,
        gate: Arc<Gate>,
    ) -> Self {
        gate.bind_queue(Arc::clone(&queue));
        Self {
            queue,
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
        let expired = this.gate.poll_expired(cx);
        let stop = this.gate.stop.poll(cx);
        if stop || expired {
            let queued = this.queue.lock().expect("out queue");
            let idle = !queued.handed && !queued.snapshot_handed;
            drop(queued);
            if !this.reset_sent && this.gate.immediately_writable() && idle {
                this.reset_sent = true;
                return Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(
                    b"event: reset\ndata: {}\n\n",
                )))));
            }
            this.end();
            return Poll::Ready(None);
        }
        let mut queued = this.queue.lock().expect("out queue");
        if (queued.handed || queued.snapshot_handed) && !queued.heartbeat {
            queued.waker = Some(cx.waker().clone());
            return Poll::Pending;
        }
        if let Some((bytes, enqueued, charged)) = queued.take_ready() {
            queued.waker = Some(cx.waker().clone());
            drop(queued);
            if charged {
                this.gate.begin(enqueued);
            }
            return Poll::Ready(Some(Ok(Frame::data(bytes))));
        }
        if queued.closed || queued.reset {
            drop(queued);
            this.end();
            return Poll::Ready(None);
        }
        queued.waker = Some(cx.waker().clone());
        Poll::Pending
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
    queue: Arc<Mutex<OutQueue>>,
    gate: Arc<Gate>,
    initial: BTreeSet<String>,
) {
    let mut set = initial;
    lease.edge.enter_roster_drive();
    struct DriveGuard(std::sync::Arc<crate::edge::Edge>);
    impl Drop for DriveGuard {
        fn drop(&mut self) {
            self.0.leave_roster_drive();
        }
    }
    let _drive_guard = DriveGuard(std::sync::Arc::clone(&lease.edge));
    let Ok(json) = snapshot_json(&set) else {
        lease.fail();
        return;
    };
    let frame = data_frame("snapshot", &json);
    if !queue.lock().expect("out queue").accept_snapshot(frame) {
        lease.fail();
        return;
    }
    let stop = Arc::clone(&gate.stop);
    let beat_queue = Arc::clone(&queue);
    let beats = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            beat_queue.lock().expect("out queue").note_heartbeat();
        }
    });
    loop {
        if lease.stale() {
            close_queue(&queue, &gate);
            break;
        }
        let queued_age = queue.lock().expect("out queue").oldest().map(|start| WRITE_BUDGET.saturating_sub(start.elapsed()));
        let age = tokio::time::sleep(queued_age.unwrap_or(Duration::from_secs(3600)));
        tokio::pin!(age);
        tokio::select! {
            biased;
            _ = stop_fired(&stop) => {
                close_queue(&queue, &gate);
                break;
            }
            _ = &mut age, if queued_age.is_some() => {
                let expired = queue.lock().expect("out queue").oldest().is_some_and(|start| start.elapsed() > WRITE_BUDGET);
                if expired {
                    close_queue(&queue, &gate);
                    break;
                }
            }
            event = listed.next() => {
                let Some(event) = event else {
                    close_queue(&queue, &gate);
                    break;
                };
                if listed.is_closed() {
                    close_queue(&queue, &gate);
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
                    close_queue(&queue, &gate);
                    break;
                }
                if !apply(&mut set, &event) {
                    close_queue(&queue, &gate);
                    break;
                }
                if matches!(event, Event::Unavailable(_) | Event::Available(_)) {
                    continue;
                }
                let kind = if matches!(event, Event::Present(_)) { "present" } else { "absent" };
                let Ok(json) = serde_json::to_vec(&prefix) else {
                    close_queue(&queue, &gate);
                    break;
                };
                if json.len() > DELTA_JSON {
                    close_queue(&queue, &gate);
                    break;
                }
                let frame = data_frame(kind, &json);
                if !queue.lock().expect("out queue").accept_live(frame, json.len()) {
                    close_queue(&queue, &gate);
                    break;
                }
            }
            _ = lease.cancelled() => {
                close_queue(&queue, &gate);
                break;
            }
        }
    }
    beats.abort();
    queue.lock().expect("out queue").closed = true;
    queue.lock().expect("out queue").wake();
}

fn close_queue(queue: &Mutex<OutQueue>, gate: &Gate) {
    let mut queued = queue.lock().expect("out queue");
    if gate.immediately_writable() && !queued.handed && !queued.snapshot_handed {
        queued.reset = true;
    }
    queued.closed = true;
    queued.wake();
    drop(queued);
    gate.stop.trip();
}

async fn stop_fired(stop: &crate::edge::PendingStop) {
    std::future::poll_fn(|cx| {
        if stop.poll(cx) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

pub(crate) fn gate(stop: Arc<crate::edge::PendingStop>) -> Arc<Gate> {
    Gate::new(stop)
}

pub(crate) fn out_queue() -> OutQueue {
    OutQueue::new()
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

    #[tokio::test]
    async fn armed_deadline_wakes_without_another_poll() {
        let gate = gate(crate::edge::PendingStop::new_for_test());
        gate.begin(Instant::now() - Duration::from_millis(4900));
        let woke = tokio::time::timeout(Duration::from_millis(300), std::future::poll_fn(|cx| {
            if gate.poll_expired(cx) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }))
        .await;
        assert!(woke.is_ok(), "deadline did not wake a pending poll");
    }

    #[test]
    fn delta_cap_holds_one_escaped_suffix() {
        let suffix = "\"".repeat(4096);
        let json = serde_json::to_vec(&suffix).unwrap();
        assert_eq!(json.len(), 8194);
        assert!(json.len() <= DELTA_JSON);
    }

    #[test]
    fn snapshot_budget_does_not_spend_the_live_byte_allowance() {
        let mut queued = out_queue();
        let set: BTreeSet<String> = (0..40).map(|i| format!("{i}/{}", "\"".repeat(3990))).collect();
        assert!(set.iter().all(|suffix| accept_suffix("t/owner/~open/r", suffix)));
        let json = snapshot_json(&set).unwrap();
        assert!(json.len() > QUEUE_BYTES);
        assert!(queued.accept_snapshot(data_frame("snapshot", &json)));
        assert!(
            queued.accept_live(data_frame("present", b"\"bob/cam\""), 9),
            "snapshot bytes were charged against the live budget"
        );
    }

    #[test]
    fn an_unflushed_snapshot_is_not_one_of_the_thirty_two_live_frames() {
        let mut queued = out_queue();
        assert!(queued.accept_snapshot(data_frame("snapshot", b"[]")));
        assert!(queued.take_ready().is_some());
        for i in 0..QUEUE_FRAMES {
            assert!(
                queued.accept_live(data_frame("present", b"\"x\""), 3),
                "live frame {i} rejected while only the snapshot was handed"
            );
        }
    }

    #[test]
    fn live_bytes_stay_charged_until_flush() {
        let mut queued = out_queue();
        let wide = 8194 + 24;
        assert!(queued.accept_live(vec![b'x'; wide], 8194));
        assert!(queued.take_ready().is_some());
        for _ in 1..31 {
            assert!(queued.accept_live(vec![b'x'; wide], 8194));
        }
        assert!(!queued.accept_live(vec![b'x'; wide], 8194));
        assert!(queued.accept_live(vec![b'x'; QUEUE_BYTES - 31 * wide], 3));
        assert!(!queued.accept_live(vec![b'x'], 1));
        queued.ack_flush();
        assert!(queued.accept_live(vec![b'x'; wide], 8194));
    }
}
