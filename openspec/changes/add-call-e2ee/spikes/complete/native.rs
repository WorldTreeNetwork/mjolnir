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
    _keep: Vec<Box<dyn std::any::Any + Send>>,
}

/// Publish a real H.264 + Opus `LocalBroadcast` through `Node::publish_with` (Iroh ingress), encrypted.
pub fn publish_native(node: &iroh_live::Node, label: &str, cred: &moq_e2ee::Credential) -> NativePublisher {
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
    let bridge = tokio::spawn(async move {
        let mut listing = plain.tracks().unwrap();
        let mut known = serde_json::Map::new();
        while let Some(ev) = listing.next().await.unwrap() {
            if let TracksEvent::Added { name, info: Listed::Track(info) } = ev {
                println!("native publish: listed {name} timescale {:?}", info.timescale);
                let mut out = protected.create_track(&name, info.clone()).unwrap();
                known.insert(name.to_string(), manifest_entry(&info));
                let stamp = moq_net::Timestamp::from(moq_net::time::Instant::now());
                let mut g = manifest.append_group(stamp).unwrap();
                g.write_frame(stamp, &serde_json::to_vec(&known).unwrap()).unwrap();
                g.finish().unwrap();
                let src = plain.clone();
                tokio::spawn(async move {
                    let mut sub = src.track(&name).unwrap().subscribe(None).await.unwrap();
                    while let Ok(Some(mut g)) = sub.recv_group().await {
                        let Ok(mut dest) = out.create_group(g.start) else { continue };
                        tokio::spawn(async move {
                            while let Ok(Some(f)) = g.read_frame().await {
                                if dest.write_frame(f.timestamp, &f.payload).is_err() {
                                    return;
                                }
                            }
                            let _ = dest.finish();
                        });
                    }
                });
            }
        }
    });
    NativePublisher { path, local, _keep: vec![Box::new(publication), Box::new(bridge)] }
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
