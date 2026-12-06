//! Native (iroh-live) side of the call bridge, review B1 layout and the shared B5 wire surface:
//! `<label>/<path("call")>/<epoch>`, protected tracks under their semantic names, plus a protected
//! `bridge.tracks` manifest in the browser bridge's JSON format. Not product code.
#![allow(dead_code)]
use super::common::*;
use iroh_live::media::*;
use moq_net::broadcast::{Listed, TracksEvent};
use std::time::Duration;

pub struct NativePublisher {
    pub path: String,
    pub local: LocalBroadcast,
    /// Every task the publisher owns. A panic or error in any of them is a fixture failure
    /// (mjolnir-rurh.9.10): poll [`TaskScope::failures`], and [`TaskScope::close`] before teardown.
    pub tasks: TaskScope,
    _keep: Vec<Box<dyn std::any::Any + Send>>,
}

/// A fault injected into the native publisher, for the negative control only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PublisherFault {
    /// Panic in the listing task right after the first listed track's manifest write.
    Panic,
}

impl PublisherFault {
    /// `E2EE_INJECT_PUBLISHER_FAULT`: unset means none; `panic` is the only fault; anything else is
    /// a setup error.
    pub fn from_env() -> Option<Self> {
        match std::env::var("E2EE_INJECT_PUBLISHER_FAULT").as_deref() {
            Err(_) => None,
            Ok("panic") => Some(Self::Panic),
            Ok(other) => panic!("E2EE_INJECT_PUBLISHER_FAULT={other:?}: only \"panic\" is defined"),
        }
    }
}

/// Strictly increasing manifest group starts in milliseconds: `max(now, last + 1)`, the product
/// bridge's rule (clients/call-crypto/bridge.ts `#publish`). The manifest is a timed MILLI track and
/// its group start is the nonce input, so two listings inside one millisecond must not ask for the
/// same start: moq-e2ee refuses that with `Error::Reuse` (the I2 attempt 2-4 panic). Every start is
/// fresh; nothing is rebound or reset.
#[derive(Debug, Default)]
pub struct ManifestClock {
    last: Option<u64>,
}

impl ManifestClock {
    pub fn next(&mut self, now_ms: u64) -> u64 {
        let start = match self.last {
            Some(last) if now_ms <= last => last + 1,
            _ => now_ms,
        };
        self.last = Some(start);
        start
    }
}

/// Write one complete snapshot of `known` in a new manifest group at the clock's next start.
fn write_manifest(
    manifest: &mut moq_e2ee::track::Producer,
    clock: &mut ManifestClock,
    known: &serde_json::Map<String, serde_json::Value>,
) -> Result<u64, String> {
    let now = moq_net::Timestamp::from(moq_net::time::Instant::now());
    let now_ms = u64::try_from(now.as_millis().map_err(|e| format!("clock: {e:?}"))?).map_err(|e| format!("clock: {e}"))?;
    let start = clock.next(now_ms);
    let stamp = moq_net::Timestamp::from_millis(start).map_err(|e| format!("clock: {e:?}"))?;
    let body = serde_json::to_vec(known).map_err(|e| format!("manifest json: {e}"))?;
    let mut g = manifest.append_group(stamp).map_err(|e| format!("append_group({start}): {e:?}"))?;
    g.write_frame(stamp, &body).map_err(|e| format!("write manifest {start}: {e:?}"))?;
    g.finish().map_err(|e| format!("finish manifest {start}: {e:?}"))?;
    Ok(start)
}

/// Owned tasks with failure propagation. Each task returns `Result<(), String>`; an `Err` or a
/// panic is recorded as a failure (never swallowed), cancellation is not. [`Self::close`] stops
/// spawning, aborts every task still running and joins them within a bound.
#[derive(Clone, Default)]
pub struct TaskScope(std::sync::Arc<std::sync::Mutex<ScopeState>>);

#[derive(Default)]
struct ScopeState {
    set: tokio::task::JoinSet<Result<(), String>>,
    failures: Vec<String>,
    notes: Vec<String>,
    refused: u64,
    closed: bool,
}

const SCOPE_NOTES: usize = 32;

impl ScopeState {
    fn record(&mut self, joined: Result<Result<(), String>, tokio::task::JoinError>) {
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

impl TaskScope {
    fn lock(&self) -> std::sync::MutexGuard<'_, ScopeState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Spawn an owned task labelled `what`. After [`Self::close`] nothing new is spawned.
    pub fn spawn<F>(&self, what: impl Into<String>, task: F)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let what = what.into();
        let mut s = self.lock();
        if s.closed {
            return;
        }
        s.reap();
        s.set.spawn(async move { task.await.map_err(|e| format!("{what}: {e}")) });
    }

    /// A refused (not failed) group, reported like the product bridge's `group_refused`.
    pub fn refused(&self, note: String) {
        println!("native publish: refused {note}");
        let mut s = self.lock();
        s.refused += 1;
        if s.notes.len() < SCOPE_NOTES {
            s.notes.push(note);
        }
    }

    /// Reap finished tasks and return every failure so far.
    pub fn failures(&self) -> Vec<String> {
        let mut s = self.lock();
        s.reap();
        s.failures.clone()
    }

    /// `{"failures": [...], "refusedGroups": n, "refused": [first notes]}`.
    pub fn report(&self) -> serde_json::Value {
        let mut s = self.lock();
        s.reap();
        serde_json::json!({"failures": s.failures, "refusedGroups": s.refused, "refused": s.notes})
    }

    /// Stop spawning, abort what is still running, join it within `bound`. Failures recorded
    /// before the abort are kept; a task that does not stop within the bound is itself a failure.
    pub async fn close(&self, bound: Duration) -> Vec<String> {
        let mut set = {
            let mut s = self.lock();
            s.closed = true;
            s.reap();
            std::mem::take(&mut s.set)
        };
        set.abort_all();
        let mut joined = Vec::new();
        let drained = tokio::time::timeout(bound, async {
            while let Some(r) = set.join_next().await {
                joined.push(r);
            }
        })
        .await;
        let mut s = self.lock();
        for r in joined {
            s.record(r);
        }
        if drained.is_err() {
            s.failures.push(format!("{} owned task(s) did not stop within {bound:?}", set.len()));
        }
        s.failures.clone()
    }
}

/// Publish a real H.264 + Opus `LocalBroadcast` through `Node::publish_with` (Iroh ingress), encrypted.
/// Every task is owned by the returned [`NativePublisher::tasks`]; none is detached.
pub fn publish_native(
    node: &iroh_live::Node,
    label: &str,
    cred: &moq_e2ee::Credential,
    fault: Option<PublisherFault>,
) -> NativePublisher {
    let source = VideoSource::test_pattern(video::Size::new(320, 180), video::FrameRate::new(30, 1).unwrap()).unwrap();
    let local = LocalBroadcast::new();
    let mut encoding = VideoEncoding::single(VideoRendition::new("video").with_size(video::Size::new(320, 180)));
    encoding.renditions[0].config.kind = video::encode::Kind::Software;
    local.set_video(source, encoding).unwrap();
    local.set_audio(AudioSource::tone(440.0, audio::Layout::Mono).unwrap(), audio_encoding::voice()).unwrap();
    let generation = cred.produce();
    let opaque = cred.path("call").unwrap();
    let path = format!("{label}/{opaque}/{}", generation.epoch());
    let full = format!("t/{}/r1/{path}", owner());
    let (publication, protected) = node
        .publish_with(full.as_str(), iroh_live::Audience::Granted, |b| {
            Ok::<_, moq_e2ee::Error>(moq_e2ee::broadcast::Producer::new(b.clone(), generation))
        })
        .unwrap();
    let mut manifest = protected.create_track("bridge.tracks", timed()).unwrap();
    let plain = local.consume();
    let tasks = TaskScope::default();
    let scope = tasks.clone();
    tasks.spawn("native publisher listing", async move {
        let mut listing = plain.tracks().map_err(|e| format!("tracks: {e:?}"))?;
        let mut known = serde_json::Map::new();
        let mut clock = ManifestClock::default();
        while let Some(ev) = listing.next().await.map_err(|e| format!("listing: {e:?}"))? {
            let TracksEvent::Added { name, info: Listed::Track(info) } = ev else { continue };
            let out = protected.create_track(&name, info.clone()).map_err(|e| format!("create_track {name}: {e:?}"))?;
            known.insert(name.to_string(), manifest_entry(&info));
            let start = write_manifest(&mut manifest, &mut clock, &known).map_err(|e| format!("manifest after {name}: {e}"))?;
            println!("native publish: listed {name} timescale {:?} manifest start {start}", info.timescale);
            if fault == Some(PublisherFault::Panic) {
                panic!("injected publisher panic after listing {name} (negative control)");
            }
            let (src, groups, name) = (plain.clone(), scope.clone(), name.to_string());
            scope.spawn(format!("forward {name}"), async move {
                let mut out = out;
                let mut sub = src.track(&name).map_err(|e| format!("track: {e:?}"))?.subscribe(None).await.map_err(|e| format!("subscribe: {e:?}"))?;
                loop {
                    let mut g = match sub.recv_group().await {
                        Ok(Some(g)) => g,
                        Ok(None) => return Ok(()),
                        Err(e) => return Err(format!("recv_group: {e:?}")),
                    };
                    let start = g.start;
                    // A start at or below one already sealed cannot be sealed again: refused and
                    // reported (as the product bridge's group_refused), never rebound.
                    let mut dest = match out.create_group(start) {
                        Ok(d) => d,
                        Err(moq_e2ee::Error::Reuse) => {
                            groups.refused(format!("{name} group {start}: Reuse"));
                            continue;
                        }
                        Err(e) => return Err(format!("create_group {start}: {e:?}")),
                    };
                    groups.spawn(format!("copy {name} group {start}"), async move {
                        loop {
                            match g.read_frame().await {
                                Ok(Some(f)) => {
                                    dest.write_frame(f.timestamp, &f.payload).map_err(|e| format!("write_frame: {e:?}"))?;
                                }
                                Ok(None) => {
                                    dest.finish().map_err(|e| format!("finish: {e:?}"))?;
                                    return Ok(());
                                }
                                // The source group ended early (superseded/expired locally); not a publisher fault.
                                Err(_) => return Ok(()),
                            }
                        }
                    });
                }
            });
        }
        Ok(())
    });
    NativePublisher { path, local, tasks, _keep: vec![Box::new(publication)] }
}

/// Wait for an announcement under `label` whose opaque matches `cred.path("call")`; return the
/// relative path and the epoch parsed from its last segment (never from a producer object).
pub async fn discover(
    routes: &mut moq_net::origin::Routes,
    label: &str,
    cred: &moq_e2ee::Credential,
    within: Duration,
) -> Option<(String, moq_e2ee::Epoch)> {
    let opaque = cred.path("call").unwrap().to_string();
    let needle = format!("{label}/{opaque}/");
    let deadline = std::time::Instant::now() + within;
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let Ok(Some(event)) = tokio::time::timeout(left, routes.next()).await else { return None };
        let text = format!("{event:?}");
        if let Some(at) = text.find(&needle) {
            let rest: String = text[at + needle.len()..].chars().take(36).collect();
            if let Ok(epoch) = rest.parse::<moq_e2ee::Epoch>() {
                return Some((format!("{needle}{rest}"), epoch));
            }
        }
    }
    None
}

pub struct Playback {
    pub decoded_frames: usize,
    pub distinct_pixels: usize,
    pub audio_samples: usize,
    pub peak: f32,
    /// Semantic track names from the authenticated manifest.
    pub manifest: Vec<String>,
    /// I2: "codec:<string>" for each video rendition of the authenticated (decrypted) catalog.
    pub codecs: Vec<String>,
    /// Why `codecs` is empty, when it is. Never silently dropped.
    pub codec_error: Option<String>,
}

/// Bound on reading the decrypted catalog after playback finished.
pub const CATALOG_CODEC_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound on catalog groups inspected before giving up.
pub const CATALOG_CODEC_GROUPS: usize = 32;

/// The video codecs of one decrypted Hang catalog frame, as sorted unique "codec:<s>" entries.
/// An error (never an empty Ok) when the plaintext is not JSON or names no video codec.
pub fn catalog_codecs(plaintext: &[u8]) -> Result<Vec<String>, String> {
    let doc: serde_json::Value = serde_json::from_slice(plaintext).map_err(|e| format!("catalog is not JSON: {e}"))?;
    let renditions = doc["video"]["renditions"].as_object().ok_or("catalog has no video renditions")?;
    let mut out: Vec<String> = renditions
        .values()
        .filter_map(|v| v["codec"].as_str())
        .filter(|c| !c.is_empty())
        .map(|c| format!("codec:{c}"))
        .collect();
    out.sort();
    out.dedup();
    if out.is_empty() {
        return Err("video renditions carry no codec".into());
    }
    Ok(out)
}

/// The native reader's published result, bound to the run and the exact publication read.
pub fn playback_json(p: &Playback, path: &str, epoch: &str, run_id: &str) -> serde_json::Value {
    serde_json::json!({
        "runId": run_id, "path": path, "epoch": epoch,
        "manifest": p.manifest, "codecs": p.codecs, "codecError": p.codec_error,
        "decodedFrames": p.decoded_frames, "distinctPixels": p.distinct_pixels,
        "audioSamples": p.audio_samples, "peak": p.peak,
    })
}

/// Publish JSON atomically: a reader sees either no file or the complete document.
pub fn publish_json(path: &std::path::Path, value: &serde_json::Value) -> std::io::Result<()> {
    let tmp = path.with_extension("json.partial");
    std::fs::write(&tmp, value.to_string())?;
    std::fs::rename(&tmp, path)
}

/// Aborts the owned task when dropped, so no catalog reader outlives `read_and_play`.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);
impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Settle the owned catalog task within `bound`: its codecs, or an explicit error.
async fn settle_codecs(task: &mut AbortOnDrop<Result<Vec<String>, String>>, bound: Duration) -> (Vec<String>, Option<String>) {
    match tokio::time::timeout(bound, &mut task.0).await {
        Ok(Ok(Ok(codecs))) => (codecs, None),
        Ok(Ok(Err(e))) => (Vec::new(), Some(e)),
        Ok(Err(join)) => (Vec::new(), Some(format!("catalog task failed: {join}"))),
        Err(_) => {
            task.0.abort();
            (Vec::new(), Some("catalog codec not read within the bound".into()))
        }
    }
}

/// Decrypt a protected broadcast (manifest-driven) into a local mirror and play it with the
/// native iroh-live player. Fails if the codec is not one the native player decodes.
pub async fn read_and_play(
    table: &moq_net::origin::Consumer,
    path: &str,
    cred: &moq_e2ee::Credential,
    epoch: moq_e2ee::Epoch,
    frames: usize,
) -> anyhow::Result<Playback> {
    let remote = table.follow(path, None).unwrap().available().await?.ok_or_else(|| anyhow::anyhow!("no broadcast"))?;
    let cg = cred.consume(epoch);
    let metadata = remote.clone();
    let sealed = moq_e2ee::broadcast::Consumer::new(remote, cg.clone());
    let mirror_origin = moq_tokio::origin::spawn();
    let mirror_route = mirror_origin.route("local", moq_net::origin::RouteOptions::hidden()).unwrap();
    let mirror = mirror_route.broadcast().clone();
    let consumer = mirror.consume();
    let names = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = names.clone();
    // I2: the codec(s) the publisher actually emitted, from the DECRYPTED Hang catalog (a second
    // subscription to catalog.json; the mirror keeps its own). Reported as "codec:<string>".
    // Owned: aborted on every exit path (AbortOnDrop), awaited with a bound before the result.
    let mut catalog_task = {
        let catalog_reader = moq_e2ee::broadcast::Consumer::new(metadata.clone(), cg.clone());
        AbortOnDrop(tokio::spawn(async move {
            let pending = catalog_reader.subscribe("catalog.json", None).map_err(|e| format!("catalog subscribe: {e}"))?;
            let mut track = pending.await.map_err(|e| format!("catalog subscribe: {e}"))?;
            let mut last = String::from("catalog track ended before any group");
            for _ in 0..CATALOG_CODEC_GROUPS {
                let mut g = match track.recv_group().await {
                    Ok(Some(g)) => g,
                    Ok(None) => return Err(last),
                    Err(e) => return Err(format!("catalog group: {e}")),
                };
                match g.read_frame().await {
                    Ok(Some(f)) => match catalog_codecs(&f.plaintext) {
                        Ok(codecs) => return Ok(codecs),
                        Err(e) => last = e,
                    },
                    Ok(None) => last = "catalog group had no frame".into(),
                    Err(e) => return Err(format!("catalog frame: {e}")),
                }
            }
            Err(format!("no codec in {CATALOG_CODEC_GROUPS} catalog groups: {last}"))
        }))
    };
    let decrypt = tokio::spawn(async move {
        let mut manifest = sealed.subscribe("bridge.tracks", None).unwrap().await.unwrap();
        let mut made = std::collections::HashSet::new();
        while let Ok(Some(mut g)) = manifest.recv_group().await {
            let Ok(Some(f)) = g.read_frame().await else { continue };
            let map: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&f.plaintext).unwrap();
            for (name, _meta) in map {
                if !made.insert(name.clone()) {
                    continue;
                }
                seen.lock().unwrap().push(name.clone());
                let info = metadata.track(cg.name(&name).unwrap().as_str()).unwrap().info().await.unwrap();
                let dest = mirror.create_track(name.as_str(), info).unwrap();
                let mut sub = sealed.subscribe(&name, None).unwrap().await.unwrap();
                tokio::spawn(async move {
                    let mut newest: Option<u64> = None;
                    while let Ok(Some(mut g)) = sub.recv_group().await {
                        if newest.is_some_and(|n| g.start() <= n) {
                            continue;
                        }
                        newest = Some(g.start());
                        let Ok(mut d) = dest.create_group(moq_net::group::Info { start: g.start() }) else { continue };
                        tokio::spawn(async move {
                            while let Ok(Some(f)) = g.read_frame().await {
                                if d.write_frame(f.timestamp, f.plaintext).is_err() {
                                    return;
                                }
                            }
                            let _ = d.finish();
                        });
                    }
                });
            }
        }
    });
    let result = async {
        let player = RemoteBroadcast::from_consumer(consumer).play(PlayerConfig::default().with_audio(AudioMode::Decode))?;
        let mut vf = player.video_frames();
        let mut af = player.audio_frames();
        let mut sums = std::collections::HashSet::new();
        let mut decoded = 0;
        for _ in 0..frames {
            let Some(f) = vf.next().await else { break };
            decoded += 1;
            let pixels = f.surface.to_i420()?;
            sums.insert(pixels.data().iter().enumerate().fold(0u64, |a, (i, b)| a.wrapping_add((i as u64 + 1) * u64::from(*b))));
        }
        let (mut samples, mut peak) = (0, 0f32);
        for _ in 0..20 {
            let Some(f) = af.next().await else { break };
            samples += f.samples.len();
            for x in f.samples.iter() {
                peak = peak.max(x.abs());
            }
        }
        let (codecs, codec_error) = settle_codecs(&mut catalog_task, CATALOG_CODEC_TIMEOUT).await;
        anyhow::Ok(Playback {
            decoded_frames: decoded,
            distinct_pixels: sums.len(),
            audio_samples: samples,
            peak,
            manifest: Vec::new(),
            codecs,
            codec_error,
        })
    }
    .await;
    decrypt.abort();
    drop(catalog_task); // aborts the catalog reader if playback failed before it settled
    // Only the manifest names are filled in here; the codec fields are preserved.
    result.map(|mut p| {
        p.manifest = names.lock().unwrap().clone();
        p
    })
}

#[cfg(test)]
mod codec_tests {
    use super::*;

    const HANG: &str = r#"{"video":{"renditions":{"video":{"codec":"avc1.42e01f","codedWidth":320}}},"audio":{"renditions":{"audio":{"codec":"opus"}}}}"#;

    #[test]
    fn reads_every_video_rendition_codec_from_the_decrypted_catalog() {
        assert_eq!(catalog_codecs(HANG.as_bytes()).unwrap(), vec!["codec:avc1.42e01f".to_string()]);
        let two = r#"{"video":{"renditions":{"a":{"codec":"vp8"},"b":{"codec":"avc1.640028"},"c":{"codec":"vp8"}}}}"#;
        assert_eq!(catalog_codecs(two.as_bytes()).unwrap(), vec!["codec:avc1.640028".to_string(), "codec:vp8".to_string()]);
    }

    #[test]
    fn refuses_non_json_and_codec_less_catalogs_explicitly() {
        assert!(catalog_codecs(b"\x00ciphertext").unwrap_err().contains("not JSON"));
        assert!(catalog_codecs(br#"{"audio":{}}"#).unwrap_err().contains("no video renditions"));
        assert!(catalog_codecs(br#"{"video":{"renditions":{"v":{"codec":""}}}}"#).unwrap_err().contains("no codec"));
    }

    #[test]
    fn serialized_playback_keeps_names_and_codecs() {
        let p = Playback {
            decoded_frames: 20,
            distinct_pixels: 7,
            audio_samples: 960,
            peak: 0.5,
            manifest: vec!["catalog.json".into(), "video".into(), "audio".into()],
            codecs: catalog_codecs(HANG.as_bytes()).unwrap(),
            codec_error: None,
        };
        let json = playback_json(&p, "alice/x/e", "e", "run-1");
        assert_eq!(json["manifest"], serde_json::json!(["catalog.json", "video", "audio"]));
        assert_eq!(json["codecs"], serde_json::json!(["codec:avc1.42e01f"]));
        assert_eq!(json["runId"], "run-1");
    }

    #[tokio::test]
    async fn catalog_task_settles_with_an_error_or_aborts_within_the_bound() {
        let mut failed = AbortOnDrop(tokio::spawn(async { Err::<Vec<String>, String>("catalog subscribe: refused".into()) }));
        assert_eq!(
            settle_codecs(&mut failed, CATALOG_CODEC_TIMEOUT).await,
            (Vec::new(), Some("catalog subscribe: refused".into()))
        );
        let mut hung = AbortOnDrop(tokio::spawn(std::future::pending::<Result<Vec<String>, String>>()));
        let (codecs, err) = settle_codecs(&mut hung, Duration::from_millis(50)).await;
        assert!(codecs.is_empty() && err.unwrap().contains("bound"));
        let joined = (&mut hung.0).await;
        assert!(joined.unwrap_err().is_cancelled(), "timed-out catalog task is aborted, not left running");
    }
}

#[cfg(test)]
mod publisher_tests {
    //! mjolnir-rurh.9.10: the manifest start rule and owned-task failure propagation.
    use super::*;

    fn protected_manifest() -> moq_e2ee::track::Producer {
        let generation = label_credential([17; 32], 1, "nat").produce();
        let broadcast = moq_e2ee::broadcast::Producer::new(moq_net::broadcast::Info::new().produce(), generation);
        broadcast.create_track("bridge.tracks", timed()).unwrap()
    }

    #[test]
    fn clock_is_strictly_increasing_within_one_millisecond_and_across_a_backward_clock() {
        let mut c = ManifestClock::default();
        assert_eq!([c.next(1000), c.next(1000), c.next(1000), c.next(999), c.next(1500)], [1000, 1001, 1002, 1003, 1500]);
    }

    #[tokio::test]
    async fn root_cause_two_appends_in_one_millisecond_are_refused_as_reuse() {
        // The I2 attempt 2-4 panic, reproduced on real moq-e2ee: same millisecond, same start.
        let mut manifest = protected_manifest();
        let stamp = moq_net::Timestamp::from_millis(1_800_000_000_000).unwrap();
        manifest.append_group(stamp).unwrap().finish().unwrap();
        assert!(matches!(manifest.append_group(stamp), Err(moq_e2ee::Error::Reuse)));
    }

    #[tokio::test]
    async fn fixed_back_to_back_manifest_writes_get_fresh_starts() {
        let mut manifest = protected_manifest();
        let mut clock = ManifestClock::default();
        let mut known = serde_json::Map::new();
        let mut starts = Vec::new();
        for name in ["catalog.json", "catalog", "opus", "video", "audio"] {
            known.insert(name.into(), serde_json::json!({}));
            starts.push(write_manifest(&mut manifest, &mut clock, &known).unwrap());
        }
        assert!(starts.windows(2).all(|w| w[1] > w[0]), "strictly increasing: {starts:?}");
        // Spent starts stay spent: re-asking for the first one is still refused (no reset).
        let first = moq_net::Timestamp::from_millis(starts[0]).unwrap();
        assert!(matches!(manifest.append_group(first), Err(moq_e2ee::Error::Reuse)));
    }

    #[tokio::test]
    async fn negative_control_injected_panic_is_a_failure_not_swallowed() {
        let scope = TaskScope::default();
        scope.spawn("listing", async { panic!("injected publisher panic (negative control)") });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let f = scope.failures();
        assert_eq!(f.len(), 1, "{f:?}");
        assert!(f[0].contains("task panicked") && f[0].contains("injected"), "{f:?}");
        assert_eq!(scope.close(Duration::from_secs(1)).await, f, "close keeps the failure");
    }

    #[tokio::test]
    async fn nested_task_error_and_panic_propagate() {
        let scope = TaskScope::default();
        let inner = scope.clone();
        scope.spawn("forward video", async move {
            inner.spawn("copy video group 7", async { Err("write_frame: Closed".to_string()) });
            inner.spawn("copy audio group 8", async { panic!("nested") });
            Ok(())
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut f = scope.close(Duration::from_secs(1)).await;
        f.sort();
        assert_eq!(f, vec!["copy video group 7: write_frame: Closed".to_string(), "task panicked: nested".to_string()]);
    }

    #[tokio::test]
    async fn close_aborts_hung_tasks_within_the_bound_and_refuses_new_spawns() {
        let scope = TaskScope::default();
        scope.spawn("hung", std::future::pending());
        let t = std::time::Instant::now();
        assert!(scope.close(Duration::from_secs(1)).await.is_empty(), "cancellation is not a failure");
        assert!(t.elapsed() < Duration::from_secs(1));
        scope.spawn("late", async { Err("must not run".to_string()) });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(scope.failures().is_empty(), "nothing spawns after close");
    }

    #[test]
    fn refused_groups_are_counted_and_reported() {
        let scope = TaskScope::default();
        scope.refused("video group 3: Reuse".into());
        let r = scope.report();
        assert_eq!(r["refusedGroups"], 1);
        assert_eq!(r["failures"], serde_json::json!([]));
    }
}
