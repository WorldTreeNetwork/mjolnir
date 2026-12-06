//! Diagnostic progress for the native reader (mjolnir-rurh.9 I2 diagnosis). Bounded stages,
//! counters and first errors; NO key, payload or plaintext media content is recorded. The only
//! decrypted content summarized is the catalog's codec/size metadata. Not product code.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

const MAX_STAGES: usize = 96;
const MAX_KEYS: usize = 160;
const MAX_MSG: usize = 4096;

pub struct Progress {
    t0: Instant,
    s: Mutex<State>,
}

#[derive(Default)]
struct State {
    stages: Vec<serde_json::Value>,
    dropped_stages: u64,
    counters: BTreeMap<String, u64>,
    errors: BTreeMap<String, (u64, String)>,
    names: Vec<String>,
    catalogs: Vec<serde_json::Value>,
}

impl Default for Progress {
    fn default() -> Self {
        Self { t0: Instant::now(), s: Mutex::default() }
    }
}

fn clip(s: &str) -> String {
    if s.len() <= MAX_MSG {
        return s.to_string();
    }
    let mut end = MAX_MSG;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…(+{} bytes)", &s[..end], s.len() - end)
}

impl Progress {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    /// A stage reached, with optional detail (metadata only).
    pub fn stage(&self, name: &str, detail: impl Into<Option<serde_json::Value>>) {
        let ms = self.ms();
        let mut s = self.lock();
        if s.stages.len() >= MAX_STAGES {
            s.dropped_stages += 1;
            return;
        }
        let mut v = serde_json::json!({"stage": name, "ms": ms});
        if let Some(d) = detail.into() {
            v["detail"] = d;
        }
        s.stages.push(v);
    }

    /// A stage reached only the first time `name` is seen (e.g. first decrypted frame of a track).
    pub fn first(&self, name: &str, detail: impl Into<Option<serde_json::Value>>) {
        let key = format!("first:{name}");
        let seen = {
            let mut s = self.lock();
            let seen = s.counters.contains_key(&key);
            if !seen && s.counters.len() < MAX_KEYS {
                s.counters.insert(key, 1);
            }
            seen
        };
        if !seen {
            self.stage(name, detail);
        }
    }

    pub fn inc(&self, key: &str, by: u64) {
        let mut s = self.lock();
        if let Some(v) = s.counters.get_mut(key) {
            *v += by;
        } else if s.counters.len() < MAX_KEYS {
            s.counters.insert(key.to_string(), by);
        }
    }

    /// Count an error under `key`, keeping the first message in full (bounded at 4 KiB).
    pub fn error(&self, key: &str, msg: impl AsRef<str>) {
        let mut s = self.lock();
        if let Some(e) = s.errors.get_mut(key) {
            e.0 += 1;
        } else if s.errors.len() < MAX_KEYS {
            s.errors.insert(key.to_string(), (1, clip(msg.as_ref())));
        }
    }

    pub fn name(&self, n: &str) {
        let mut s = self.lock();
        if s.names.len() < MAX_KEYS && !s.names.iter().any(|x| x == n) {
            s.names.push(n.to_string());
        }
    }

    /// Record a decrypted catalog group's metadata summary (the first 8 distinct ones).
    pub fn catalog(&self, plaintext: &[u8]) {
        let mut summary = catalog_summary(plaintext);
        summary["ms"] = self.ms().into();
        let mut s = self.lock();
        let same = s.catalogs.last().is_some_and(|l| {
            let (mut a, mut b) = (l.clone(), summary.clone());
            a["ms"] = 0.into();
            b["ms"] = 0.into();
            a == b
        });
        if !same && s.catalogs.len() < 8 {
            s.catalogs.push(summary);
        }
    }

    pub fn json(&self) -> serde_json::Value {
        let s = self.lock();
        serde_json::json!({
            "elapsedMs": self.ms(),
            "stages": s.stages,
            "droppedStages": s.dropped_stages,
            "counters": s.counters,
            "errors": s.errors.iter().map(|(k, (n, m))| (k.clone(), serde_json::json!({"count": n, "first": m}))).collect::<serde_json::Map<_, _>>(),
            "manifestNames": s.names,
            "catalogs": s.catalogs,
        })
    }
}

/// Top-level keys plus, per video/audio rendition, only codec and size/rate fields.
pub fn catalog_summary(plaintext: &[u8]) -> serde_json::Value {
    let v: serde_json::Value = match serde_json::from_slice(plaintext) {
        Ok(v) => v,
        Err(e) => return serde_json::json!({"parseError": e.to_string(), "bytes": plaintext.len()}),
    };
    let Some(obj) = v.as_object() else { return serde_json::json!({"notObject": true}) };
    const KEEP: [&str; 7] = ["codec", "codedWidth", "codedHeight", "sampleRate", "numberOfChannels", "bitrate", "framerate"];
    let mut out = serde_json::json!({"keys": obj.keys().collect::<Vec<_>>()});
    for section in ["video", "audio"] {
        let Some(sec) = obj.get(section) else {
            out[section] = serde_json::Value::Null;
            continue;
        };
        let renditions = sec.get("renditions").and_then(|r| r.as_object());
        out[section] = match renditions {
            None => serde_json::json!({"renditions": null, "sectionKeys": sec.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>())}),
            Some(r) => serde_json::json!({"renditions": r.iter().map(|(k, x)| {
                let kept: serde_json::Map<String, serde_json::Value> = KEEP.iter().filter_map(|f| x.get(*f).map(|v| (f.to_string(), v.clone()))).collect();
                (k.clone(), serde_json::Value::Object(kept))
            }).collect::<serde_json::Map<_, _>>()}),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_and_metadata_only() {
        let p = Progress::default();
        for i in 0..200 {
            p.stage("s", serde_json::json!({"i": i}));
            p.inc(&format!("k{i}"), 1);
            p.error(&format!("e{i}"), "x".repeat(10_000));
        }
        p.first("video:first-frame", None);
        p.first("video:first-frame", None);
        let j = p.json();
        assert_eq!(j["stages"].as_array().unwrap().len(), MAX_STAGES);
        assert!(j["droppedStages"].as_u64().unwrap() > 0);
        assert!(j["counters"].as_object().unwrap().len() <= MAX_KEYS);
        assert!(j["errors"]["e0"]["first"].as_str().unwrap().len() < MAX_MSG + 32);
        let cat = br#"{"video":{"renditions":{"v":{"codec":"avc1.42e01e","codedWidth":320,"description":"SECRETBYTES"}}},"audio":{"renditions":{"a":{"codec":"opus","sampleRate":48000}}},"spike":{"displayName":"X"}}"#;
        let s = catalog_summary(cat);
        assert_eq!(s["video"]["renditions"]["v"]["codec"], "avc1.42e01e");
        assert!(!s.to_string().contains("SECRETBYTES") && !s.to_string().contains("displayName"));
        assert_eq!(catalog_summary(br#"{"audio":{}}"#)["video"], serde_json::Value::Null);
    }
}
