//! Owned fixture tasks (mjolnir-rurh.9.10 R1). Not product code.
//!
//! [`TaskScope`] is the ONLY strong owner of its tasks. Tasks receive a [`ScopeHandle`] (a `Weak`
//! reference), so no descendant can keep its owner alive. Scopes nest ([`TaskScope::child`]): a
//! parent's [`TaskScope::close`] closes the whole tree and joins all of it within one bound.
//! Every task returns `Result<(), String>`; an `Err` or a panic is a recorded failure, cancellation
//! is not.
//!
//! **Cancellation safety (re-review f62f189a).** Every `JoinSet` stays in its scope's shared state for
//! the scope's whole life; nothing is ever moved into a `close` future's locals. A drain only reaps
//! in place (`try_join_next` under a short lock, re-checked after each `yield_now`), so a `close` that is
//! itself cancelled (its containing task aborted by a parent's close, or its future dropped) loses
//! no task and no outcome: the tasks stay owned and the results stay recorded where the next
//! closer (the parent's close, a concurrent close, or this owner's `Drop`) finds and finishes them.
//! Several closers may drain the same tree concurrently. `closed` means spawning stopped; `joined`
//! means the subtree drained empty. Closed-but-not-joined is an unfinished drain and is never
//! reported as clean: [`TaskScope::failures`] lists it, and `Drop` resumes it.
//!
//! An owner dropped before its subtree was joined resumes (or starts) the drain in `Drop`, within
//! [`DROP_JOIN_BOUND`] on a multi-thread runtime, and only then hands every failure to the
//! [`TaskScope::on_unclosed_drop`] callback:
//! - never closed (a setup panic, a future dropped at a timeout): [`UNCLOSED`] is a failure;
//! - closed (its own close, or an ancestor's) and the resumed drain joined: nothing was lost, so it
//!   is not a failure; it is counted as `drainsResumed` in [`TaskScope::report`];
//! - closed and the resumed drain could not join: [`INTERRUPTED`] is a failure.
//!
//! Limits, stated honestly: cancellation is cooperative. An abort takes effect at the task's next
//! `.await`; a poll or destructor that blocks keeps running, and the bound then records a failure
//! (`… did not stop within …`) rather than claiming a join. The deadline is wall-clock
//! (`Instant`) and the drain re-checks by yielding, not by a tokio timer: a worker blocked in a
//! destructor can stall the runtime's timer (observed while testing this file), which must not
//! stretch the bound. Without a multi-thread runtime `Drop` can only abort; the tasks then stay in
//! the shared state for a parent's close, if there is one.
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use tokio::task::{JoinError, JoinSet};

pub const DROP_JOIN_BOUND: Duration = Duration::from_secs(5);
const NOTES: usize = 32;
pub const UNCLOSED: &str = "owner dropped without close";
pub const INTERRUPTED: &str = "owner dropped while its close was still draining; the resumed drain did not join";

type Node = Arc<Mutex<ScopeState>>;
type OnDrop = Box<dyn FnOnce(Vec<String>) + Send>;

#[derive(Default)]
struct ScopeState {
    set: JoinSet<Result<(), String>>,
    failures: Vec<String>,
    notes: Vec<String>,
    refused: u64,
    /// Spawning has stopped (a close began).
    closed: bool,
    /// The whole subtree drained empty after closing.
    joined: bool,
    /// A bounded drain gave up with tasks still owned (already recorded as a failure).
    gave_up: bool,
    /// Drains interrupted and then resumed and joined in an owner's `Drop` (no outcome lost).
    resumed: u64,
    children: Vec<Node>,
}

fn lock(n: &Node) -> MutexGuard<'_, ScopeState> {
    n.lock().unwrap_or_else(|p| p.into_inner())
}

impl ScopeState {
    fn record(&mut self, joined: Result<Result<(), String>, JoinError>) {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(e)) => self.failures.push(e),
            Err(j) if j.is_cancelled() => {}
            Err(j) => {
                let payload = j.into_panic();
                let msg = payload
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "non-string panic payload".into());
                self.failures.push(format!("task panicked: {msg}"));
            }
        }
    }
    fn reap(&mut self) {
        while let Some(joined) = self.set.try_join_next() {
            self.record(joined);
        }
    }
}

/// A non-owning way to spawn into a scope; what tasks hold.
#[derive(Clone)]
pub struct ScopeHandle(Weak<Mutex<ScopeState>>);

impl ScopeHandle {
    /// Spawn an owned task labelled `what`. Returns false (and does not run it) once the owner is
    /// closed or gone.
    pub fn spawn<F>(&self, what: impl Into<String>, task: F) -> bool
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(node) = self.0.upgrade() else { return false };
        let what = what.into();
        let mut s = lock(&node);
        if s.closed {
            return false;
        }
        s.reap();
        s.set.spawn(async move { task.await.map_err(|e| format!("{what}: {e}")) });
        true
    }

    /// A refused (not failed) group, reported like the product bridge's `group_refused`.
    pub fn refused(&self, note: String) {
        println!("native publish: refused {note}");
        if let Some(node) = self.0.upgrade() {
            let mut s = lock(&node);
            s.refused += 1;
            if s.notes.len() < NOTES {
                s.notes.push(note);
            }
        }
    }

    pub fn is_live(&self) -> bool {
        self.0.upgrade().is_some_and(|n| !lock(&n).closed)
    }
}

pub struct TaskScope {
    node: Node,
    drop_bound: Duration,
    // Behind a Mutex so the scope is Sync (closed by `&self` across awaits in spawned tasks).
    on_drop: Mutex<Option<OnDrop>>,
}

impl Default for TaskScope {
    fn default() -> Self {
        Self { node: Arc::default(), drop_bound: DROP_JOIN_BOUND, on_drop: Mutex::new(None) }
    }
}

fn walk(n: &Node, f: &mut impl FnMut(&mut ScopeState)) {
    let children = {
        let mut s = lock(n);
        f(&mut s);
        s.children.clone()
    };
    for c in &children {
        walk(c, f);
    }
}

/// One in-place pass: close, abort and reap every scope in the tree. Returns the tasks still owned.
/// Nothing leaves the shared state, so this is safe to interrupt and to run from several closers.
fn sweep(n: &Node) -> usize {
    // Publish ancestor-close intent to the entire subtree before aborting any task.
    // An aborted parent task may immediately drop its child's owner on another worker.
    // Children created after this walk reaches their parent are born closed as well.
    walk(n, &mut |s| s.closed = true);
    let mut left = 0;
    walk(n, &mut |s| {
        s.set.abort_all();
        s.reap();
        left += s.set.len();
    });
    left
}

impl TaskScope {
    pub fn handle(&self) -> ScopeHandle {
        ScopeHandle(Arc::downgrade(&self.node))
    }

    pub fn spawn<F>(&self, what: impl Into<String>, task: F) -> bool
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        self.handle().spawn(what, task)
    }

    pub fn refused(&self, note: String) {
        self.handle().refused(note)
    }

    /// A child scope, closed (and joined) by this scope's `close`, or by its own.
    pub fn child(&self) -> TaskScope {
        let c = TaskScope::default();
        let mut s = lock(&self.node);
        if s.closed {
            // Born closed and empty: it can never own a task, so it is already joined.
            let mut cs = lock(&c.node);
            cs.closed = true;
            cs.joined = true;
        }
        s.children.push(c.node.clone());
        c
    }

    /// The bound for the drain `Drop` resumes (default [`DROP_JOIN_BOUND`]).
    pub fn set_drop_bound(&mut self, bound: Duration) {
        self.drop_bound = bound;
    }

    /// Drains that were interrupted and then resumed and joined in an owner's `Drop`, tree-wide.
    pub fn drains_resumed(&self) -> u64 {
        let mut n = 0;
        walk(&self.node, &mut |s| n += s.resumed);
        n
    }

    /// Called with every failure if this owner is dropped before its subtree was joined. It runs
    /// after the drain `Drop` resumes, so the failures it gets are complete.
    pub fn on_unclosed_drop(&mut self, f: impl FnOnce(Vec<String>) + Send + 'static) {
        *self.on_drop.get_mut().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(f));
    }

    /// Reap finished tasks in the whole tree; every failure so far. A scope that is closed but not
    /// yet joined is listed as a failure, so an unfinished drain never reads as clean.
    pub fn failures(&self) -> Vec<String> {
        let mut all = Vec::new();
        walk(&self.node, &mut |s| {
            s.reap();
            all.extend(s.failures.iter().cloned());
            if s.closed && !s.joined && !s.set.is_empty() {
                all.push(format!("{} owned task(s) closing, not joined", s.set.len()));
            }
        });
        all
    }

    /// Tasks still owned anywhere in the tree (finished ones reaped first). Every owned task is in
    /// the shared state for its whole life, so this count is complete, during a close too.
    pub fn live_tasks(&self) -> usize {
        let mut n = 0;
        walk(&self.node, &mut |s| {
            s.reap();
            n += s.set.len();
        });
        n
    }

    /// Whether the whole subtree has been joined (drained empty after closing).
    pub fn joined(&self) -> bool {
        let mut all = true;
        walk(&self.node, &mut |s| all &= s.joined);
        all
    }

    /// `{"failures": [...], "refusedGroups": n, "refused": [first notes], "drainsResumed": n}` over the tree.
    pub fn report(&self) -> serde_json::Value {
        let (mut refused, mut notes) = (0, Vec::new());
        walk(&self.node, &mut |s| {
            refused += s.refused;
            notes.extend(s.notes.iter().take(NOTES).cloned());
        });
        notes.truncate(NOTES);
        serde_json::json!({"failures": self.failures(), "refusedGroups": refused, "refused": notes, "drainsResumed": self.drains_resumed()})
    }

    /// Close, abort and reap the tree in place until it is empty or `bound` passes. Cancel-safe.
    async fn drain(&self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        loop {
            if sweep(&self.node) == 0 {
                walk(&self.node, &mut |s| s.joined = true);
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::task::yield_now().await;
        }
    }

    /// Stop spawning in the whole tree, abort everything still running, join it within `bound`.
    /// Failures recorded before the abort are kept; tasks that do not stop within the bound are a
    /// failure. Returns every failure in the tree. Idempotent, safe to run concurrently with another
    /// close of the same tree, and safe to cancel: an interrupted close leaves everything owned for
    /// the next closer.
    pub async fn close(&self, bound: Duration) -> Vec<String> {
        if !self.drain(bound).await {
            let left = self.live_tasks();
            let mut s = lock(&self.node);
            s.gave_up = true;
            s.failures.push(format!("{left} owned task(s) did not stop within {bound:?}"));
        }
        self.failures()
    }
}

impl Drop for TaskScope {
    fn drop(&mut self) {
        let (closed, gave_up) = {
            let s = lock(&self.node);
            (s.closed, s.gave_up)
        };
        if self.joined() {
            return;
        }
        // Resume (or start) the drain here; a parent may be draining the same tree concurrently.
        let joined = if gave_up {
            sweep(&self.node);
            false
        } else {
            match tokio::runtime::Handle::try_current() {
                Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                    let this = &*self;
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        tokio::task::block_in_place(|| h.block_on(this.drain(this.drop_bound)))
                    }))
                    .unwrap_or_else(|_| {
                        sweep(&this.node);
                        false
                    })
                }
                _ => {
                    sweep(&self.node);
                    false
                }
            }
        };
        let base = if closed { INTERRUPTED } else { UNCLOSED };
        let marker = if joined {
            // Closed and fully joined here: every outcome is recorded, so this is not a failure.
            (!closed).then(|| base.to_string())
        } else if gave_up {
            Some(format!("{base} (its close had already given up; tasks aborted, not joined)"))
        } else {
            let left = self.live_tasks();
            Some(format!("{base} ({left} task(s) aborted, not joined in Drop; they stay owned in the shared state for a parent's close)"))
        };
        match marker {
            Some(m) => lock(&self.node).failures.push(m),
            None => lock(&self.node).resumed += 1,
        }
        let failures = self.failures();
        match self.on_drop.get_mut().unwrap_or_else(|p| p.into_inner()).take() {
            Some(f) => f(failures),
            None if !failures.is_empty() => eprintln!("TaskScope: dropped before join: {failures:?}"),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future as _;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// Counts live futures: +1 when made, -1 when the future is dropped (finished or aborted).
    struct Sentinel(Arc<AtomicUsize>);
    impl Sentinel {
        fn new(c: &Arc<AtomicUsize>) -> Self {
            c.fetch_add(1, Ordering::SeqCst);
            Self(c.clone())
        }
    }
    impl Drop for Sentinel {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    fn hang(c: &Arc<AtomicUsize>) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let s = Sentinel::new(c);
        async move {
            let _s = s;
            std::future::pending::<()>().await;
            Ok(())
        }
    }
    const B: Duration = Duration::from_secs(2);

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn parent_close_before_child_close_is_clean() {
        for iteration in 0..10_000 {
            let root = TaskScope::default();
            let child = root.child();
            let live = Arc::new(AtomicUsize::new(0));
            let sentinel = Sentinel::new(&live);
            let (ready, started) = tokio::sync::oneshot::channel();
            root.spawn("reader", async move {
                let _owned = child;
                let _sentinel = sentinel;
                ready.send(()).unwrap();
                std::future::pending::<()>().await;
                Ok(())
            });
            started.await.unwrap();
            let failures = root.close(B).await;
            assert!(root.joined(), "not joined at iteration {iteration}");
            assert_eq!(root.live_tasks(), 0);
            assert_eq!(live.load(Ordering::SeqCst), 0);
            assert!(failures.is_empty(), "iteration {iteration}: {failures:?}");
        }
    }


    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nested_reader_fault_in_a_grandchild_reaches_the_root_and_nothing_is_left() {
        let live = Arc::new(AtomicUsize::new(0));
        let root = TaskScope::default();
        let reader = root.child();
        let (h, l) = (reader.handle(), live.clone());
        reader.spawn("decrypt", async move {
            let (h2, l2) = (h.clone(), l.clone());
            h.spawn("track video", async move {
                h2.spawn("group 7", async { panic!("nested reader fault") });
                h2.spawn("group 8", hang(&l2));
                hang(&l2).await
            });
            hang(&l).await
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(live.load(Ordering::SeqCst) >= 3);
        let f = root.close(B).await;
        assert!(f.iter().any(|x| x.contains("task panicked: nested reader fault")), "{f:?}");
        assert_eq!(live.load(Ordering::SeqCst), 0, "every descendant future dropped");
        assert_eq!(root.live_tasks(), 0);
        assert!(root.joined());
        drop(reader); // already joined through the parent: no unclosed marker
        assert!(!root.failures().iter().any(|x| x.contains(UNCLOSED)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn outer_timeout_then_close_cancels_and_joins_descendants_and_keeps_their_fault() {
        let live = Arc::new(AtomicUsize::new(0));
        let reader = TaskScope::default();
        let (h, l) = (reader.handle(), live.clone());
        let read = async move {
            h.spawn("catalog", hang(&l));
            h.spawn("track video", async { Err("subscribe: refused".to_string()) });
            std::future::pending::<()>().await
        };
        assert!(tokio::time::timeout(Duration::from_millis(100), read).await.is_err(), "outer timeout fires");
        assert_eq!(live.load(Ordering::SeqCst), 1, "the dropped future did not stop the owned task");
        let t = std::time::Instant::now();
        let f = reader.close(B).await;
        assert!(t.elapsed() < B);
        assert_eq!(f, vec!["track video: subscribe: refused".to_string()]);
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(reader.live_tasks(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn setup_panic_after_creation_closes_joins_and_records_the_fault() {
        let live = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let l = live.clone();
        let setup = tokio::spawn(async move {
            let mut s = TaskScope::default();
            s.on_unclosed_drop(move |f| tx.send(f).unwrap());
            s.spawn("forward video", hang(&l));
            s.spawn("forward audio", async { Err("recv_group: closed".to_string()) });
            tokio::time::sleep(Duration::from_millis(50)).await;
            panic!("setup: write admission.txt");
        });
        assert!(setup.await.unwrap_err().is_panic());
        let f = rx.recv_timeout(B).expect("drop guard reported");
        assert!(f.contains(&"forward audio: recv_group: closed".to_string()), "{f:?}");
        assert!(f.iter().any(|x| x == UNCLOSED), "{f:?}");
        assert_eq!(live.load(Ordering::SeqCst), 0, "joined in Drop");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn handles_never_keep_the_owner_alive() {
        let live = Arc::new(AtomicUsize::new(0));
        let s = TaskScope::default();
        let h = s.handle();
        let (h2, l) = (h.clone(), live.clone());
        s.spawn("holds a handle", async move {
            let _keep = h2;
            hang(&l).await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(s);
        assert!(!h.is_live(), "the owner is gone although a task held a handle");
        assert!(!h.spawn("late", async { Ok(()) }));
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn close_is_bounded_and_spawns_after_close_are_refused() {
        let s = TaskScope::default();
        let child = s.child();
        assert!(s.close(B).await.is_empty());
        assert!(!s.spawn("late", async { Err("x".into()) }));
        assert!(!child.spawn("late child", async { Err("x".into()) }));
        assert!(!s.child().spawn("child of closed", async { Err("x".into()) }));
        assert!(s.failures().is_empty());
    }

    fn wait_flag(f: &AtomicBool) {
        let t = Instant::now();
        while !f.load(Ordering::SeqCst) {
            assert!(t.elapsed() < Duration::from_secs(5), "flag never set");
            std::thread::sleep(Duration::from_millis(1)); // the test's own thread, not a worker
        }
    }
    async fn yield_until(f: &AtomicBool) {
        while !f.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    }
    /// Block this thread until `release` is set, at most `ms` (a poll or destructor still executing).
    fn hold(release: &AtomicBool, ms: u64) {
        let t = Instant::now();
        while !release.load(Ordering::SeqCst) && t.elapsed() < Duration::from_millis(ms) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// A destructor still executing: signals `dropping`, holds until released (at most `ms`), and
    /// only then releases its sentinel (fields drop after `Drop::drop`).
    struct SignalDrop(u64, Arc<AtomicBool>, Arc<AtomicBool>, #[allow(dead_code)] Sentinel);
    impl Drop for SignalDrop {
        fn drop(&mut self) {
            self.1.store(true, Ordering::SeqCst);
            hold(&self.2, self.0);
        }
    }
    fn hang_signal_drop(c: &Arc<AtomicUsize>, ms: u64, polled: Arc<AtomicBool>, dropping: Arc<AtomicBool>, release: Arc<AtomicBool>) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let s = SignalDrop(ms, dropping, release, Sentinel::new(c));
        async move {
            let _s = s;
            polled.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
            Ok(())
        }
    }
    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    /// Re-review f62f189a: the cross shape. The reader task owns a child scope and is inside that
    /// child's close (one descendant destructor and one descendant poll are still executing, an
    /// Err is not yet joined) when the parent's close aborts the reader task. Before the parent's
    /// close returns, inside the runtime: every descendant destructor has actually finished, the
    /// Err is kept, the interrupted drain is reported as a failure, and nothing is left owned.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn parent_close_aborting_a_reader_mid_child_close_still_joins_and_keeps_outcomes() {
        let live = Arc::new(AtomicUsize::new(0));
        let root = TaskScope::default();
        let child = root.child();
        let (video_polled, video_dropping, group_in_poll, err_ran, closing, after_close, release) = (flag(), flag(), flag(), flag(), flag(), flag(), flag());
        let (l, vp, vd, gp, er, cl, after, rel) = (live.clone(), video_polled.clone(), video_dropping.clone(), group_in_poll.clone(), err_ran.clone(), closing.clone(), after_close.clone(), release.clone());
        // Descendants are spawned from the test thread (through the child's handle) so they land on
        // the runtime's injection queue: a blocking poll must not sit in the reader worker's
        // non-stealable LIFO slot and starve the reader itself (observed; a tokio scheduling fact,
        // not part of what is tested).
        let ch = child.handle();
        ch.spawn("track video", hang_signal_drop(&l, 1500, vp.clone(), vd, rel.clone())); // destructor will still be executing
        let (l2, gp2, rel2) = (l.clone(), gp.clone(), rel.clone());
        ch.spawn("group 9", async move {
            let _s = Sentinel::new(&l2);
            gp2.store(true, Ordering::SeqCst);
            hold(&rel2, 1500); // a poll still executing
            std::future::pending::<()>().await;
            Ok(())
        });
        let er2 = er.clone();
        ch.spawn("group 10", async move {
            er2.store(true, Ordering::SeqCst);
            Err("frame: auth failed".to_string())
        });
        wait_flag(&video_polled);
        wait_flag(&group_in_poll);
        wait_flag(&err_ran);
        root.spawn("reader", async move {
            let read_scope = child; // the reader task owns the child, as in complete_cross
            cl.store(true, Ordering::SeqCst);
            let f = read_scope.close(B).await; // aborted by the parent while this is pending
            after.store(true, Ordering::SeqCst);
            if f.is_empty() { Ok(()) } else { Err(f.join("; ")) }
        });
        wait_flag(&closing);
        wait_flag(&video_dropping); // the child's close aborted it; its destructor is running now
        assert_eq!(live.load(Ordering::SeqCst), 2, "a destructor and a poll still executing when the parent closes");
        assert!(!after_close.load(Ordering::SeqCst), "child close still pending");
        // The parent's close begins while both are still executing; they finish 100 ms into it.
        let r = release.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            r.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        let f = root.close(B).await;
        let took = t.elapsed();
        assert_eq!(live.load(Ordering::SeqCst), 0, "every descendant destructor finished before close returned: {f:?}");
        assert!(!after_close.load(Ordering::SeqCst), "the reader really was aborted mid child-close");
        // The parent finished the interrupted drain: the real fault is the only failure (the
        // reader's own cancellation is not one), and the resumed drain is visible, not hidden.
        assert_eq!(f, vec!["group 10: frame: auth failed".to_string()], "the Err is kept, nothing else");
        assert_eq!(root.drains_resumed(), 1, "{}", root.report());
        assert!(took < B, "bounded: {took:?}");
        assert_eq!(root.live_tasks(), 0);
        assert!(root.joined());
    }

    /// The same overlap, but a descendant destructor outlives the bound: the parent's close returns
    /// within the (wall-clock) bound with an explicit failure instead of a clean result. Then, still
    /// inside the runtime, the destructor does finish (cooperative cancellation, not a kill).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_drain_that_cannot_finish_in_the_bound_is_an_explicit_failure() {
        let live = Arc::new(AtomicUsize::new(0));
        let root = TaskScope::default();
        let child = root.child();
        let (polled, dropping) = (flag(), flag());
        let (l, p, d) = (live.clone(), polled.clone(), dropping.clone());
        root.spawn("reader", async move {
            let read_scope = child;
            read_scope.spawn("track video", hang_signal_drop(&l, 1500, p.clone(), d, flag())); // never released: holds 1.5 s
            yield_until(&p).await;
            let _ = read_scope.close(Duration::from_secs(5)).await;
            Ok(())
        });
        wait_flag(&dropping);
        let bound = Duration::from_millis(300);
        let t = Instant::now();
        let f = root.close(bound).await;
        assert!(t.elapsed() < bound + Duration::from_millis(200), "bounded: {:?}", t.elapsed());
        assert!(f.iter().any(|x| x.contains("did not stop within")), "{f:?}");
        assert!(!root.joined(), "never reported joined");
        let t = Instant::now();
        while live.load(Ordering::SeqCst) != 0 {
            assert!(t.elapsed() < Duration::from_secs(5), "destructor never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Two closes of one tree at once, then a third: same outcome, each failure once, all joined.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_closes_are_idempotent() {
        let live = Arc::new(AtomicUsize::new(0));
        let root = TaskScope::default();
        let child = root.child();
        let (polled, ran) = (flag(), flag());
        child.spawn("slow", hang_signal_drop(&live, 150, polled.clone(), flag(), flag()));
        let r = ran.clone();
        child.spawn("bad", async move {
            r.store(true, Ordering::SeqCst);
            Err("boom".to_string())
        });
        root.spawn("hang", hang(&live));
        wait_flag(&polled);
        wait_flag(&ran);
        let (a, b) = tokio::join!(root.close(B), child.close(B));
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(a, vec!["bad: boom".to_string()], "recorded once, seen by the parent");
        assert_eq!(b, vec!["bad: boom".to_string()]);
        assert_eq!(root.close(B).await, a, "a later close changes nothing");
        assert!(root.joined() && child.joined());
    }

    /// A close cancelled mid-drain, then the owner dropped: Drop resumes the drain, and the failure
    /// callback runs only after every descendant destructor finished, with the fault and the marker.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn failure_callback_runs_after_the_resumed_drain_with_complete_health() {
        let live = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = TaskScope::default();
        let l = live.clone();
        s.on_unclosed_drop(move |f| tx.send((l.load(Ordering::SeqCst), f)).unwrap());
        let (polled, dropping, ran) = (flag(), flag(), flag());
        s.spawn("track video", hang_signal_drop(&live, 300, polled.clone(), dropping.clone(), flag()));
        let r = ran.clone();
        s.spawn("track audio", async move {
            r.store(true, Ordering::SeqCst);
            Err("recv_group: closed".to_string())
        });
        wait_flag(&polled);
        wait_flag(&ran);
        {
            // Poll the close a few times (it closes, aborts and starts draining), then drop it.
            let mut close = Box::pin(s.close(B));
            for _ in 0..3 {
                std::future::poll_fn(|cx| {
                    assert!(close.as_mut().poll(cx).is_pending(), "close must still be draining");
                    std::task::Poll::Ready(())
                })
                .await;
            }
        }
        wait_flag(&dropping);
        assert!(!s.joined() && s.live_tasks() == 1, "the cancelled close lost nothing");
        assert!(s.failures().iter().any(|x| x.contains("closing, not joined")), "never clean while draining");
        drop(s);
        let (live_at_callback, f) = rx.recv_timeout(B).expect("callback");
        assert_eq!(live_at_callback, 0, "callback ran after the destructor finished");
        assert_eq!(f, vec!["track audio: recv_group: closed".to_string()], "resumed and joined: only the real fault");
    }

    /// A close cancelled mid-drain whose resumed drain in `Drop` cannot join within its bound: an
    /// explicit failure, delivered to the callback, which runs after that bounded drain.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_interrupted_drain_that_cannot_join_in_drop_is_an_explicit_failure() {
        let live = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = TaskScope::default();
        s.set_drop_bound(Duration::from_millis(100));
        s.on_unclosed_drop(move |f| tx.send((Instant::now(), f)).unwrap());
        let (polled, dropping) = (flag(), flag());
        s.spawn("track video", hang_signal_drop(&live, 800, polled.clone(), dropping.clone(), flag()));
        wait_flag(&polled);
        {
            let mut close = Box::pin(s.close(B));
            std::future::poll_fn(|cx| {
                assert!(close.as_mut().poll(cx).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
        }
        wait_flag(&dropping);
        let t = Instant::now();
        drop(s);
        let (at, f) = rx.recv_timeout(B).expect("callback");
        assert!(at.duration_since(t) >= Duration::from_millis(100), "callback after the bounded drain");
        assert!(f.iter().any(|x| x.starts_with(INTERRUPTED)), "{f:?}");
        let t = Instant::now();
        while live.load(Ordering::SeqCst) != 0 {
            assert!(t.elapsed() < Duration::from_secs(5), "destructor never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
