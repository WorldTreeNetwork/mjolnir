// Modified by the Mjolnir contributors for World Tree Network Foundation in 2026.
//! Feature `kf-selftest` only. Drives the pinned gate and `JoinWatch` and
//! writes the harness logs. Not linked into the gateway.

use std::io::Write;
use std::sync::{Arc, Mutex};

use moq_webrtc::{Cause, Gate, JoinWatch, Keyframes, Send, cause_names, log_gate, log_viewer_pli};

struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Shared {
    type Writer = Shared;

    fn make_writer(&'a self) -> Self::Writer {
        Self(Arc::clone(&self.0))
    }
}

fn send_one(gate: &mut Gate, policy: &Keyframes, now: kio::clock::Instant) -> Send {
    assert!(gate.ready(policy, now), "the cause is due");
    gate.poll_send(policy, now, true)
        .expect("the writer accepts")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: kf-selftest <selftest-patch.log> <selftest-common.log>");
        std::process::exit(2);
    }
    let trace = Arc::new(Mutex::new(Vec::<u8>::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(Shared(Arc::clone(&trace)))
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("tracing");

    let policy = Keyframes::trial();
    let now = kio::clock::Instant::now();
    for (label, cause) in [
        ("startup", Cause::Startup),
        ("step", Cause::Step),
        ("loss", Cause::Loss),
        ("join", Cause::Join),
    ] {
        let mut gate = Gate::new(true);
        gate.note(cause, now, &policy);
        let send = send_one(&mut gate, &policy, now);
        let Send::Sent { causes } = send else {
            panic!("{label} was held");
        };
        assert_eq!(cause_names(causes), [label]);
        log_gate(&"video", causes, true);
    }

    let mut period = Gate::open(&policy, now, true);
    let due = period.deadline().expect("period armed");
    period.on_timer(&policy, due);
    let Send::Sent { causes } = send_one(&mut period, &policy, due) else {
        panic!("period was held");
    };
    assert_eq!(cause_names(causes), ["period"]);
    log_gate(&"video", causes, true);

    let before_viewer = trace.lock().expect("log").len();
    log_viewer_pli(&"peer-pli");
    let owned = trace.lock().expect("log");
    let viewer = String::from_utf8_lossy(&owned[before_viewer..]);
    assert!(viewer.contains("keyframe request from peer"), "{viewer}");
    assert!(!viewer.contains("ingest keyframe gate"), "{viewer}");
    drop(owned);

    let patch = String::from_utf8(trace.lock().expect("log").clone()).expect("utf8");
    for name in ["startup", "step", "period", "loss", "join"] {
        assert!(patch.contains(name), "missing {name} in {patch}");
    }
    assert!(!patch.contains("requester"), "{patch}");
    std::fs::write(&args[0], &patch).expect("patch log");

    let mut common = String::new();
    let mut probe_joins = 0u64;
    let broadcast = moq_net::broadcast::Info::new().produce();
    for (name, moment) in [("0.vp8", "group-exists"), ("1.vp8", "rendition-change")] {
        let track = broadcast
            .unique_track(name, moq_net::track::Info::default().with_refresh(Some(4)))
            .unwrap();
        let mut watch = JoinWatch::default();
        let largest = track.largest().map(|position| position.group);
        let announced = watch.observe(&policy, track.demand().wanted(), largest);
        assert!(!announced, "announcement is not a join");
        common.push_str(&format!(
			"probe track={name} at=announcement decision=hold wanted={:?} largest={largest:?} join={announced}\n",
			track.demand().wanted()
		));
        let mut group = track
            .create_group(moq_net::group::Info { start: 1 })
            .unwrap();
        group
            .write_frame(moq_net::Timestamp::unscaled(1), &b"key"[..])
            .unwrap();
        group.finish().unwrap();
        let largest = track.largest().map(|position| position.group);
        let before = watch.observe(&policy, track.demand().wanted(), largest);
        assert!(!before, "a group with no subscriber is not a join");
        common.push_str(&format!(
			"probe track={name} at={moment} decision=open-after-group wanted={:?} largest={largest:?} join={before}\n",
			track.demand().wanted()
		));
        let _reader = track.subscribe(None);
        let wanted = track.demand().wanted();
        let fired = watch.observe(&policy, wanted, largest);
        if fired {
            probe_joins += 1;
        }
        common.push_str(&format!(
			"probe track={name} subscribed-after-group wanted={wanted:?} largest={largest:?} join={fired}\n"
		));
    }

    let control = broadcast
        .unique_track(
            "control",
            moq_net::track::Info::default().with_refresh(Some(4)),
        )
        .unwrap();
    let mut group = control
        .create_group(moq_net::group::Info { start: 1 })
        .unwrap();
    group
        .write_frame(moq_net::Timestamp::unscaled(1), &b"key"[..])
        .unwrap();
    group
        .write_frame(moq_net::Timestamp::unscaled(1), vec![0u8; 13])
        .unwrap();
    group.finish().unwrap();
    let largest = control.largest().map(|position| position.group);
    let mut watch = JoinWatch::default();
    assert!(!watch.observe(&policy, control.demand().wanted(), largest));
    let _reader = control.subscribe(None);
    let wanted = control.demand().wanted();
    let control_fired = watch.observe(&policy, wanted, largest);
    common.push_str(&format!(
        "control over-ratio wanted={wanted:?} largest={largest:?} join={control_fired}\n"
    ));
    common.push_str(&format!("join-cause PLIs from probe: {probe_joins}\n"));
    common.push_str("probe-selftest ok\n");
    std::fs::write(&args[1], &common).expect("common log");
    if probe_joins != 0 || !control_fired {
        eprintln!("{common}");
        std::process::exit(1);
    }
    print!("{patch}{common}");
}
