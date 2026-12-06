//! Owned fixture tasks (mjolnir-rurh.9.10 R1). Not product code.
//!
//! [`TaskScope`] is the ONLY strong owner of its tasks. Tasks receive a [`ScopeHandle`] (a `Weak`
//! reference), so no descendant can keep its owner alive. Scopes nest ([`TaskScope::child`]): a
//! parent's [`TaskScope::close`] closes every child first and joins the whole tree within one bound.
//! Every task returns `Result<(), String>`; an `Err` or a panic is a recorded failure, cancellation
//! is not. An owner dropped without `close` (a setup panic, a dropped future at a timeout) is
//! itself closed in `Drop`, aborted and joined within [`DROP_JOIN_BOUND`] on a multi-thread
//! runtime, and records `owner dropped without close` as a failure, handed to the
//! [`TaskScope::on_unclosed_drop`] callback when one is set.
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::task::{JoinError, JoinSet};

pub const DROP_JOIN_BOUND: Duration = Duration::from_secs(5);
const NOTES: usize = 32;
pub const UNCLOSED: &str = "owner dropped without close";

type Node = Arc<Mutex<ScopeState>>;
type OnDrop = Box<dyn FnOnce(Vec<String>) + Send>;

#[derive(Default)]
struct ScopeState {
    set: JoinSet<Result<(), String>>,
    failures: Vec<String>,
    notes: Vec<String>,
    refused: u64,
    closed: bool,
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
    // Behind a Mutex so the scope is Sync (closed by `&self` across awaits in spawned tasks).
    on_drop: Mutex<Option<OnDrop>>,
}

impl Default for TaskScope {
    fn default() -> Self {
        Self { node: Arc::default(), on_drop: Mutex::new(None) }
    }
}

fn take_all(n: &Node, out: &mut Vec<(Node, JoinSet<Result<(), String>>)>) {
    let children = {
        let mut s = lock(n);
        s.closed = true;
        s.reap();
        out.push((n.clone(), std::mem::take(&mut s.set)));
        s.children.clone()
    };
    for c in &children {
        take_all(c, out);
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
            lock(&c.node).closed = true;
        }
        s.children.push(c.node.clone());
        c
    }

    /// Called with every failure if this owner is dropped without `close`.
    pub fn on_unclosed_drop(&mut self, f: impl FnOnce(Vec<String>) + Send + 'static) {
        *self.on_drop.get_mut().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(f));
    }

    /// Reap finished tasks in the whole tree; every failure so far.
    pub fn failures(&self) -> Vec<String> {
        let mut all = Vec::new();
        walk(&self.node, &mut |s| {
            s.reap();
            all.extend(s.failures.iter().cloned());
        });
        all
    }

    /// Tasks still registered anywhere in the tree (finished ones reaped first).
    pub fn live_tasks(&self) -> usize {
        let mut n = 0;
        walk(&self.node, &mut |s| {
            s.reap();
            n += s.set.len();
        });
        n
    }

    /// `{"failures": [...], "refusedGroups": n, "refused": [first notes]}` over the tree.
    pub fn report(&self) -> serde_json::Value {
        let (mut refused, mut notes) = (0, Vec::new());
        walk(&self.node, &mut |s| {
            refused += s.refused;
            notes.extend(s.notes.iter().take(NOTES).cloned());
        });
        notes.truncate(NOTES);
        serde_json::json!({"failures": self.failures(), "refusedGroups": refused, "refused": notes})
    }

    /// Stop spawning in the whole tree, abort everything still running, join it within `bound`.
    /// Failures recorded before the abort are kept; tasks that do not stop within the bound are a
    /// failure. Returns every failure in the tree.
    pub async fn close(&self, bound: Duration) -> Vec<String> {
        let mut sets = Vec::new();
        take_all(&self.node, &mut sets);
        for (_, set) in sets.iter_mut() {
            set.abort_all();
        }
        let drained = tokio::time::timeout(bound, async {
            for (node, set) in sets.iter_mut() {
                while let Some(r) = set.join_next().await {
                    lock(node).record(r);
                }
            }
        })
        .await;
        if drained.is_err() {
            let left: usize = sets.iter().map(|(_, s)| s.len()).sum();
            lock(&self.node).failures.push(format!("{left} owned task(s) did not stop within {bound:?}"));
        }
        self.failures()
    }
}

impl Drop for TaskScope {
    fn drop(&mut self) {
        if lock(&self.node).closed {
            return;
        }
        let joined = match tokio::runtime::Handle::try_current() {
            Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(|| h.block_on(self.close(DROP_JOIN_BOUND)));
                true
            }
            _ => {
                let mut sets = Vec::new();
                take_all(&self.node, &mut sets);
                for (_, set) in sets.iter_mut() {
                    set.abort_all(); // dropped below: aborted, not joined
                }
                false
            }
        };
        let marker = if joined { UNCLOSED.to_string() } else { format!("{UNCLOSED} (aborted, not joined: no multi-thread runtime)") };
        lock(&self.node).failures.push(marker);
        let failures = self.failures();
        match self.on_drop.get_mut().unwrap_or_else(|p| p.into_inner()).take() {
            Some(f) => f(failures),
            None => eprintln!("TaskScope: {UNCLOSED}: {failures:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
        drop(reader); // already closed through the parent: no unclosed marker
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
}
