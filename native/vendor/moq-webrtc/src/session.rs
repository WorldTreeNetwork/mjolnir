// Modified by the Mjolnir contributors for World Tree Network Foundation in 2026.
//! str0m session driver shared by every HTTP role / media direction.
//!
//! [`crate::ice::Agent`] drives the sans-IO [`str0m::Rtc`] over UDP;
//! [`Session::run`] feeds it egress writes and handles the media events it surfaces.
//!
//! The session itself doesn't care whether the [`Rtc`] was populated by
//! accepting an SDP offer (server side) or by minting one and posting it
//! to a remote URL (client side), or whether the media flow is RTP-in
//! ([`MediaSink`]) or RTP-out ([`crate::egress::EgressSource`]).

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use kio::clock::Instant;

use str0m::{Candidate, Event, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use crate::egress::{EgressClock, EgressSource, Format, WriteRequest};
use crate::rate::{self, Meter};
use crate::{Error, Result, codec};

/// str0m's outbound video buffer depth (packets), which also backs NACK resends.
/// Raised above the str0m default (1000) so a late-joining peer can recover a
/// large keyframe and the rest of the current group via NACK; see
/// [`rtc_config_with_codecs`].
const EGRESS_SEND_BUFFER_VIDEO: usize = 3000;

/// How often a capped ingest repeats its REMB, as libwebrtc does, so a lost one costs
/// at most this long, and an encoder that drifted up is pulled back.
const REMB_INTERVAL: Duration = Duration::from_secs(1);

/// How often an ingest repeats its keyframe request while a video line waits on its first
/// keyframe, so a lost PLI costs at most this long rather than a whole GOP.
const KEYFRAME_REQUEST_INTERVAL: Duration = Duration::from_secs(1);

/// Receives `MediaData` events from str0m and dispatches to the right codec
/// [`Bridge`](codec::Bridge). Used as the per-session sink in [`Session::run`]
/// for any flow where RTP arrives from the peer (`server publish` / WHIP
/// server, `client subscribe` / WHEP client).
pub trait MediaSink: Send {
	/// Called once str0m has confirmed which codec is on which `mid`.
	fn on_track(
		&mut self,
		mid: str0m::media::Mid,
		kind: str0m::media::MediaKind,
		codec: str0m::format::Codec,
		audio_params: Option<(u32, u32)>,
	) -> Result<()>;

	/// Called before the [`on_frame`](Self::on_frame) of a frame that opens a group, when the
	/// session timeline stepped to it: the track's timeline breaks there.
	fn on_discontinuity(&mut self, mid: str0m::media::Mid) -> Result<()>;

	/// Called on each [`MediaData`](str0m::media::MediaData) event. The session
	/// loop has already converted the timestamp to microseconds.
	fn on_frame(&mut self, mid: str0m::media::Mid, frame: codec::Frame) -> Result<()>;

	/// Called once when the session ends other than by the peer's clean end, so the sink can
	/// abort its tracks, the catalog included, with the real cause instead of a bare
	/// `Error::Dropped`.
	fn abort(&mut self, err: moq_net::Error);

	/// Wanted group and largest written group for each video line, when the sink knows them.
	fn join_samples(&mut self) -> Vec<(str0m::media::Mid, Option<u64>, Option<u64>)> {
		Vec::new()
	}

	/// A clone of one video line's demand, when the sink publishes one.
	fn demand(&mut self, _mid: str0m::media::Mid) -> Option<moq_net::track::Demand> {
		None
	}

	/// Called once when the peer ends the session cleanly after its final media: finish
	/// every track and return the broadcast. The finished tracks stay servable while the sink
	/// is held.
	fn finish(&mut self) -> Result<moq_net::broadcast::Producer>;
}

/// What the session does with the negotiated media stream.
#[non_exhaustive]
pub enum MediaRole {
	/// RTP-in: dispatch peer frames into a [`MediaSink`].
	Ingest(Box<dyn MediaSink>),
	/// RTP-out: pull frames from a [`crate::egress::EgressSource`] and forward to the peer.
	Egress(Box<EgressSource>),
}

#[derive(Clone, Copy)]
enum MediaFlow {
	Ingest,
	Egress,
}

impl MediaFlow {
	fn accepts(self, direction: str0m::media::Direction) -> bool {
		match self {
			Self::Ingest => direction.is_receiving(),
			Self::Egress => direction.is_sending(),
		}
	}
}

/// Drives a [`Rtc`] instance until it ends.
///
/// The caller pre-populates the `Rtc` with whatever SDP exchange they need.
/// Sends go out the (possibly shared) `socket`; inbound datagrams arrive on
/// `inbound` rather than being read off the socket directly, so several
/// sessions can share one socket behind the `crate::server::mux`.
pub struct Session {
	agent: crate::ice::Agent,
	role: MediaRole,
	opened_media: HashSet<str0m::media::Mid>,
	/// Egress write requests. `Some` only for [`MediaRole::Egress`]
	/// sessions; pumps send frames here, the main loop forwards them into
	/// str0m's [`Writer`](str0m::media::Writer).
	writes_rx: Option<mpsc::Receiver<WriteRequest>>,
	/// Why the egress source's catalog stopped. `Some` only for [`MediaRole::Egress`] sessions,
	/// until it does.
	catalog_end: Option<tokio::task::JoinHandle<Result<()>>>,
	/// Rebases each ingested track's raw RTP timestamps onto one session
	/// timeline so audio and video stay in sync. Unused by egress sessions.
	ingest_clock: IngestClock,
	/// Maps the shared MoQ presentation timeline to str0m's sender-report
	/// wallclock. Unused by ingest sessions.
	egress_clock: EgressClock,
	/// The ingest's cap, metered and steered through REMB. `None` until
	/// [`Session::with_rate`], so always for egress sessions.
	rate: Option<IngestRate>,
	/// Which ingested frames may reach the sink. Unused by egress sessions.
	ingest_order: IngestOrder,
	/// Ingest keyframe policy. `None` keeps the pinned PLI paths.
	keyframes: Option<crate::keyframe::Keyframes>,
	gates: HashMap<str0m::media::Mid, crate::keyframe::Gate>,
	joins: HashMap<str0m::media::Mid, crate::keyframe::JoinWatch>,
	/// Join demand, watched outside the select so a change wakes this loop.
	demand_tx: mpsc::UnboundedSender<()>,
	demand_rx: mpsc::UnboundedReceiver<()>,
	/// One watcher per video line. A rendition replacement aborts the previous task.
	demand_tasks: HashMap<str0m::media::Mid, tokio::task::JoinHandle<()>>,
	/// Track name the watcher was attached to. A new name rebases [`Self::joins`].
	demand_names: HashMap<str0m::media::Mid, String>,
}

impl Session {
	/// Convenience for the ingest case (WHIP server, WHEP client). The socket's
	/// `inbound` comes from the server mux, or [`crate::ice::reader`] for a 1:1 client socket.
	pub fn ingest(rtc: Rtc, socket: crate::ice::Socket, sink: Box<dyn MediaSink>) -> Result<Self> {
		let (demand_tx, demand_rx) = mpsc::unbounded_channel();
		Ok(Self {
			agent: crate::ice::Agent::new(rtc, socket)?,
			role: MediaRole::Ingest(sink),
			opened_media: HashSet::new(),
			writes_rx: None,
			catalog_end: None,
			ingest_clock: IngestClock::default(),
			egress_clock: EgressClock::default(),
			rate: None,
			ingest_order: IngestOrder::default(),
			keyframes: None,
			gates: HashMap::new(),
			joins: HashMap::new(),
			demand_tx,
			demand_rx,
			demand_tasks: HashMap::new(),
			demand_names: HashMap::new(),
		})
	}

	/// Convenience for the egress case (WHEP server, WHIP client). The socket's
	/// `inbound` comes from the server mux, or [`crate::ice::reader`] for a 1:1 client socket.
	pub fn egress(rtc: Rtc, socket: crate::ice::Socket, mut source: EgressSource) -> Result<Self> {
		let writes_rx = source.take_writes();
		let catalog_end = source.take_catalog_end();
		let (demand_tx, demand_rx) = mpsc::unbounded_channel();
		Ok(Self {
			agent: crate::ice::Agent::new(rtc, socket)?,
			role: MediaRole::Egress(Box::new(source)),
			opened_media: HashSet::new(),
			writes_rx: Some(writes_rx),
			catalog_end: Some(catalog_end),
			ingest_clock: IngestClock::default(),
			egress_clock: EgressClock::default(),
			rate: None,
			ingest_order: IngestOrder::default(),
			keyframes: None,
			gates: HashMap::new(),
			joins: HashMap::new(),
			demand_tx,
			demand_rx,
			demand_tasks: HashMap::new(),
			demand_names: HashMap::new(),
		})
	}

	/// Enable the ingest keyframe gate. The pinned paths stay when this is not called.
	pub(crate) fn with_keyframes(mut self, policy: crate::keyframe::Keyframes) -> Self {
		self.keyframes = Some(policy);
		self
	}

	/// Meter an ingest against `limit`'s cap, following its updates, and steer the
	/// publisher under it with REMB on every video line that negotiated it.
	pub(crate) fn with_rate(mut self, mut limit: moq_net::bandwidth::Limit) -> Self {
		// One read sets both the meter and the cap `changed` compares against.
		let cap = limit.get();
		self.rate = Some(IngestRate {
			meter: Meter::new(cap, Instant::now()),
			limit,
			remb: Vec::new(),
			next_remb: Instant::now(),
			steered: cap.is_some(),
		});
		self
	}

	/// Open a locally offered media line after its answer has been applied.
	pub(crate) fn open_media(&mut self, mid: str0m::media::Mid) -> Result<()> {
		self.handle_media(mid)
	}

	/// End an ingest cleanly after its final media: finish the sink's tracks and keep the
	/// finished broadcast up for `linger`. `None` for an egress session, which publishes nothing.
	pub fn finish(self, linger: std::time::Duration) -> Result<Option<moq_mux::Linger<Box<dyn MediaSink>>>> {
		match self.role {
			MediaRole::Ingest(mut sink) => {
				let broadcast = sink.finish()?;
				Ok(Some(moq_mux::Linger::new([broadcast], sink, linger)))
			}
			MediaRole::Egress(_) => Ok(None),
		}
	}

	/// Drive the media session until it fails or the peer disconnects, which is `Ok`.
	pub async fn run(&mut self) -> Result<()> {
		let result = self.run_loop().await;
		// Any end but the peer's DELETE, a disconnect or an offer that never connected
		// included, ends the sink's tracks with its cause, so subscribers see the publisher
		// go rather than its tracks dropped unfinished.
		if let MediaRole::Ingest(sink) = &mut self.role {
			let cause = match &result {
				Ok(()) => "session closed".to_string(),
				Err(err) => err.to_string(),
			};
			sink.abort(moq_net::Error::Transport(cause));
		}
		result
	}

	/// Returns `Ok` only when the peer disconnects.
	async fn run_loop(&mut self) -> Result<()> {
		loop {
			let remb_at = self.rate.as_ref().and_then(IngestRate::remb_at);
			let gate_at = self.gate_deadline();
			tokio::select! {
				// Egress writes get drained promptly; `Agent::next` is cancel safe.
				biased;

				// A failed catalog, as every subscription fails once the source's route dies,
				// means nothing more will flow, so fail rather than idle. A clean end keeps
				// serving what the pumps still hold. Polled before the writes, which could
				// otherwise stay ready and starve it; it completes once.
				ended = async {
					match self.catalog_end.as_mut() {
						Some(end) => end.await,
						None => std::future::pending().await,
					}
				} => {
					self.catalog_end = None;
					if let Ok(Err(err)) = ended {
						return Err(err);
					}
				}

				Some(req) = async {
					match self.writes_rx.as_mut() {
						Some(rx) => rx.recv().await,
						None => std::future::pending::<Option<WriteRequest>>().await,
					}
				} => {
					let wallclock = self.egress_clock.wallclock(req.time, Instant::now());
					crate::egress::dispatch(&mut self.agent.rtc_mut(), req, wallclock);
				}

				cap = async {
					match self.rate.as_mut() {
						Some(rate) => rate.limit.changed().await,
						None => std::future::pending().await,
					}
				} => {
					let rate = self.rate.as_mut().expect("only a rated session watches its cap");
					tracing::debug!(?cap, "ingest cap updated");
					rate.meter.set(cap, Instant::now());
					rate.steered |= cap.is_some();
					// REMB follows an update at once.
					rate.next_remb = Instant::now();
				}

				Some(()) = self.demand_rx.recv() => {
					// Before a due timer in this same wake. Biased select would otherwise
					// flush the period first and push an already-queued join out by a floor.
					self.drain_joins();
				}

				_ = async {
					match crate::keyframe::earliest_deadline([remb_at, gate_at]) {
						Some(at) => kio::clock::sleep_until(at).await,
						None => std::future::pending().await,
					}
				} => {
					self.drain_joins();
					let now = Instant::now();
					if self.rate.as_ref().and_then(IngestRate::remb_at).is_some_and(|at| now >= at) {
						self.send_remb();
					}
					self.fire_gates();
				}

				event = self.agent.next() => match event {
					Ok(event) => self.handle_event(event)?,
					Err(crate::ice::Error::Closed) => return Ok(()),
					Err(crate::ice::Error::Timeout) => return Err(Error::IceTimeout),
					Err(crate::ice::Error::Rtc(err)) => return Err(Error::Rtc(err)),
				},
			}
		}
	}

	fn handle_event(&mut self, event: Event) -> Result<()> {
		match event {
			Event::IceConnectionStateChange(state) => {
				tracing::debug!(?state, "ice state");
			}
			Event::MediaAdded(added) => self.handle_media(added.mid)?,
			Event::MediaData(data) => {
				if self.keyframes.is_some() {
					self.ingest_gated(data)?;
					return Ok(());
				}
				// `ingest_clock` and `role` are disjoint fields, so the borrow checker lets
				// us rebase the (random, per-track) RTP base and feed the sink in one
				// block; egress sessions never get here so the clock stays untouched.
				if let MediaRole::Ingest(sink) = &mut self.role {
					let arrival = Instant::from_std(data.network_time);
					if let Some(rate) = &mut self.rate
						&& let Err(cap) = rate.meter.charge(data.data.len(), arrival, Instant::now())
					{
						tracing::warn!(cap = cap.rate.as_bps(), "ingest exceeded its cap plus burst; closing");
						return Err(Error::RateLimited { cap: cap.rate });
					}
					// Ordered on the line's own RTP time: the session timeline keeps each line
					// strictly increasing, which would hide a late frame.
					let media_us = media_time_to_micros(&data.time);
					match self
						.ingest_order
						.admit(data.mid, data.is_keyframe(), media_us, Instant::now())
					{
						Admit::Forward => {}
						Admit::Drop => return Ok(()),
						Admit::Request => {
							request_keyframe(&mut self.agent, data.mid, data.rid)?;
							return Ok(());
						}
					}
					let opens_group = data.is_keyframe() || self.ingest_order.is_audio(data.mid);
					let mapped = self.ingest_clock.normalize(data.mid, arrival, media_us, opens_group);
					// A video step waits for a keyframe, which a publisher that sends one only
					// when asked never volunteers.
					if mapped.deferred && self.ingest_order.keyframe_due(data.mid, Instant::now()) {
						request_keyframe(&mut self.agent, data.mid, data.rid)?;
					}
					if mapped.stepped {
						sink.on_discontinuity(data.mid)?;
					}
					let timestamp_us = mapped.timestamp_us;
					sink.on_frame(
						data.mid,
						codec::Frame {
							timestamp_us,
							payload: bytes::Bytes::from_owner(data.data),
						},
					)?;
				}
			}
			Event::SenderFeedback(feedback) => {
				if matches!(&self.role, MediaRole::Ingest(_)) {
					self.ingest_clock.observe(feedback.mid, feedback.sender_info);
				}
			}
			Event::EgressBitrateEstimate(str0m::bwe::BweKind::Remb { estimate, mid }) => {
				// The receiver's ceiling for what we send. Egress forwards the catalog's renditions
				// rather than encoding, so there is no encoder to steer: only log it.
				tracing::debug!(?mid, bps = estimate.as_u64(), "peer sent REMB");
			}
			Event::KeyframeRequest(req) => {
				// PLI / FIR from the egress peer. For v1 we just log and
				// rely on the next natural keyframe from the MoQ source.
				crate::keyframe::log_viewer_pli(&req);
			}
			_ => {}
		}
		Ok(())
	}

	fn handle_media(&mut self, mid: str0m::media::Mid) -> Result<()> {
		if self.opened_media.contains(&mid) {
			return Ok(());
		}

		// str0m's CodecConfig is the negotiated set; `remote_pts` lists this
		// `mid`'s share of it in the peer's order.
		let Some(media) = self.agent.rtc().media(mid) else {
			tracing::warn!(?mid, "negotiated media is missing; ignoring");
			return Ok(());
		};
		let kind = media.kind();
		let flow = match &self.role {
			MediaRole::Ingest(_) => MediaFlow::Ingest,
			MediaRole::Egress(_) => MediaFlow::Egress,
		};
		if !flow.accepts(media.direction()) {
			return Ok(());
		}
		let negotiated: Vec<_> = media
			.remote_pts()
			.iter()
			.filter_map(|pt| {
				self.agent
					.rtc()
					.codec_config()
					.params()
					.iter()
					.find(|p| p.pt() == *pt)
					.copied()
			})
			.collect();
		let Some(first) = negotiated.first() else {
			tracing::warn!(?mid, "no codec params for media; ignoring");
			return Ok(());
		};
		let spec = first.spec();
		self.opened_media.insert(mid);

		match &mut self.role {
			MediaRole::Ingest(sink) => {
				let codec = spec.codec;
				let audio_params = if codec.is_audio() {
					Some((spec.clock_rate.get(), spec.channels.unwrap_or(1) as u32))
				} else {
					None
				};
				sink.on_track(mid, kind, codec, audio_params)?;
				let video = kind == str0m::media::MediaKind::Video;
				let pli = negotiated.iter().any(|params| params.fb_pli());
				self.ingest_order.open(mid, video, pli, Instant::now());
				if video && let Some(policy) = self.keyframes {
					self.gates
						.insert(mid, crate::keyframe::Gate::open(&policy, Instant::now(), pli));
					// Baseline is the wanted value at attach, before the watcher is spawned
					// or this task yields. A later notification is a change against that sample.
					self.attach_demand(mid, policy);
				}
				// REMB only where the publisher negotiated it; str0m offers it on video alone.
				if let Some(rate) = &mut self.rate
					&& negotiated.iter().any(|params| params.fb_remb())
				{
					rate.remb.push(mid);
					rate.next_remb = Instant::now();
				}
			}
			// Any negotiated codec may be sent, so the catalog picks among all of them.
			MediaRole::Egress(source) => {
				let formats = negotiated
					.iter()
					.map(|params| Format {
						codec: params.spec().codec,
						pt: params.pt(),
						clock_rate: params.spec().clock_rate,
					})
					.collect();
				source.on_track(mid, formats)?;
			}
		}
		Ok(())
	}

	fn gate_deadline(&self) -> Option<Instant> {
		crate::keyframe::earliest_deadline(self.gates.values().map(|gate| gate.deadline()))
	}

	fn fire_gates(&mut self) {
		let Some(policy) = self.keyframes else {
			return;
		};
		let now = Instant::now();
		let mids: Vec<_> = self.gates.keys().copied().collect();
		for mid in mids {
			let due = self
				.gates
				.get(&mid)
				.and_then(|gate| gate.deadline())
				.is_some_and(|at| now >= at);
			if !due {
				continue;
			}
			if let Some(gate) = self.gates.get_mut(&mid) {
				gate.on_timer(&policy, now);
			}
			self.flush_gate(policy, mid, None);
		}
	}

	/// Sample this line's demand before any watcher notification can be queued.
	/// A later call is a rendition replacement: the new first sample is that
	/// track's baseline, and a new watcher follows the new demand.
	fn rendition_moved(&mut self, mid: str0m::media::Mid) -> bool {
		let current = match &mut self.role {
			MediaRole::Ingest(sink) => sink.demand(mid).map(|demand| demand.name().to_string()),
			MediaRole::Egress(_) => None,
		};
		let Some(current) = current else {
			return false;
		};
		self.demand_names.get(&mid).map(String::as_str) != Some(current.as_str())
	}

	fn attach_demand(&mut self, mid: str0m::media::Mid, policy: crate::keyframe::Keyframes) {
		if let Some(task) = self.demand_tasks.remove(&mid) {
			task.abort();
		}
		let (wanted, largest) = match &mut self.role {
			MediaRole::Ingest(sink) => sink
				.join_samples()
				.into_iter()
				.find(|(sample, _, _)| *sample == mid)
				.map(|(_, wanted, largest)| (wanted, largest))
				.unwrap_or((None, None)),
			MediaRole::Egress(_) => return,
		};
		let mut watch = crate::keyframe::JoinWatch::default();
		let _ = watch.observe(&policy, wanted, largest);
		self.joins.insert(mid, watch);
		let Some(demand) = (match &mut self.role {
			MediaRole::Ingest(sink) => sink.demand(mid),
			MediaRole::Egress(_) => None,
		}) else {
			self.demand_names.remove(&mid);
			return;
		};
		self.demand_names.insert(mid, demand.name().to_string());
		#[cfg(test)]
		tracing::info!(
			?mid,
			demand = self.demand_names.get(&mid).map(String::as_str).unwrap_or(""),
			?wanted,
			?largest,
			"ingest join attach"
		);
		let tx = self.demand_tx.clone();
		self.demand_tasks.insert(mid, tokio::spawn(watch_demand(demand, tx)));
	}

	fn drain_joins(&mut self) {
		loop {
			let Some(policy) = self.keyframes else {
				break;
			};
			self.observe_joins(policy);
			if self.demand_rx.try_recv().is_err() {
				break;
			}
		}
	}

	fn observe_joins(&mut self, policy: crate::keyframe::Keyframes) {
		let samples = match &mut self.role {
			MediaRole::Ingest(sink) => sink.join_samples(),
			MediaRole::Egress(_) => return,
		};
		for (mid, wanted, largest) in samples {
			if self.rendition_moved(mid) {
				self.attach_demand(mid, policy);
				continue;
			}
			let request = self.joins.entry(mid).or_default().observe(&policy, wanted, largest);
			#[cfg(test)]
			tracing::info!(?mid, ?wanted, ?largest, fired = request, "ingest join sample");
			if request {
				if let Some(gate) = self.gates.get_mut(&mid) {
					gate.note(crate::keyframe::Cause::Join, Instant::now(), &policy);
				}
				self.flush_gate(policy, mid, None);
			}
		}
	}

	fn flush_gate(
		&mut self,
		policy: crate::keyframe::Keyframes,
		mid: str0m::media::Mid,
		rid: Option<str0m::media::Rid>,
	) {
		let now = Instant::now();
		let Some(gate) = self.gates.get(&mid) else {
			return;
		};
		if !gate.ready(&policy, now) {
			return;
		}
		let accepted = pli_accepted(&mut self.agent, mid, rid);
		let Some(gate) = self.gates.get_mut(&mid) else {
			return;
		};
		if let Some(send) = gate.poll_send(&policy, now, accepted) {
			let (causes, sent) = match send {
				crate::keyframe::Send::Sent { causes } => (causes, true),
				crate::keyframe::Send::Held { causes } => (causes, false),
			};
			crate::keyframe::log_gate(&mid, causes, sent);
		}
	}

	fn ingest_gated(&mut self, data: str0m::media::MediaData) -> Result<()> {
		if !matches!(self.role, MediaRole::Ingest(_)) {
			return Ok(());
		}
		let policy = self.keyframes.expect("gated ingest has a policy");
		let arrival = Instant::from_std(data.network_time);
		if let Some(rate) = &mut self.rate
			&& let Err(cap) = rate.meter.charge(data.data.len(), arrival, Instant::now())
		{
			tracing::warn!(cap = cap.rate.as_bps(), "ingest exceeded its cap plus burst; closing");
			return Err(Error::RateLimited { cap: cap.rate });
		}
		let now = Instant::now();
		let media_us = media_time_to_micros(&data.time);
		let keyframe = data.is_keyframe();
		if let Some(gate) = self.gates.get_mut(&data.mid) {
			gate.on_receiver(&policy, now);
		}
		if keyframe && let Some(gate) = self.gates.get_mut(&data.mid) {
			gate.on_keyframe(&policy, now);
		}
		if policy.on_loss
			&& !data.contiguous
			&& !keyframe
			&& let Some(gate) = self.gates.get_mut(&data.mid)
		{
			gate.note(crate::keyframe::Cause::Loss, now, &policy);
		}
		let decision = self.ingest_order.admit(data.mid, keyframe, media_us, now);
		match decision {
			Admit::Forward => {}
			Admit::Drop => {
				self.flush_gate(policy, data.mid, data.rid);
				return Ok(());
			}
			Admit::Request => {
				if let Some(gate) = self.gates.get_mut(&data.mid) {
					gate.note(crate::keyframe::Cause::Startup, now, &policy);
				}
				self.flush_gate(policy, data.mid, data.rid);
				return Ok(());
			}
		}
		let opens_group = keyframe || self.ingest_order.is_audio(data.mid);
		let mapped = self.ingest_clock.normalize(data.mid, arrival, media_us, opens_group);
		if mapped.deferred
			&& let Some(gate) = self.gates.get_mut(&data.mid)
		{
			gate.note(crate::keyframe::Cause::Step, now, &policy);
		}
		let stepped = mapped.stepped;
		let timestamp_us = mapped.timestamp_us;
		let mid = data.mid;
		let payload = bytes::Bytes::from_owner(data.data);
		self.flush_gate(policy, mid, data.rid);
		if let MediaRole::Ingest(sink) = &mut self.role {
			if stepped {
				sink.on_discontinuity(mid)?;
			}
			sink.on_frame(mid, codec::Frame { timestamp_us, payload })?;
		}
		if self.keyframes.is_some() && self.rendition_moved(mid) {
			let policy = self.keyframes.expect("checked");
			self.attach_demand(mid, policy);
		}
		Ok(())
	}

	/// Ask the publisher for at most the steered rate on every video line that negotiated
	/// REMB, and schedule the next repeat.
	fn send_remb(&mut self) {
		let Some(rate) = &mut self.rate else {
			return;
		};
		rate.next_remb = Instant::now().saturating_add(REMB_INTERVAL);
		// A REMB ceiling holds until the next one replaces it, so a lifted cap keeps sending
		// the largest REMB can carry rather than going quiet and leaving the old ceiling.
		let bitrate = match rate.meter.cap() {
			Some(cap) => str0m::bwe::Bitrate::bps(rate::steer(cap).as_bps()),
			None => str0m::bwe::Bitrate::MAX,
		};
		let mut rtc = self.agent.rtc_mut();
		for &mid in &rate.remb {
			// One REMB per receive stream, simulcast layers included; a stream that has yet to
			// see its first packet gets the next one.
			let rids = match rtc.media(mid).map(|media| media.rids_rx()) {
				Some(str0m::media::Rids::Specific(rids)) => rids.iter().copied().map(Some).collect(),
				_ => vec![None],
			};
			let mut api = rtc.direct_api();
			for rid in rids {
				if let Some(stream) = api.stream_rx_by_mid(mid, rid) {
					stream.request_remb(bitrate);
				}
			}
		}
	}
}

/// An ingest's cap: the meter that closes it past the cap plus burst, and the REMB that
/// steers the publisher under it.
struct IngestRate {
	meter: Meter,
	/// Live cap updates.
	limit: moq_net::bandwidth::Limit,
	/// Video lines that negotiated REMB.
	remb: Vec<str0m::media::Mid>,
	next_remb: Instant,
	/// Whether a cap was ever set, so REMB has a ceiling to keep current.
	steered: bool,
}

impl IngestRate {
	/// When the next REMB is due, once a cap was set and there is a line to send it on.
	fn remb_at(&self) -> Option<Instant> {
		(self.steered && !self.remb.is_empty()).then_some(self.next_remb)
	}
}

/// Ask the publisher of `mid` for a keyframe with PLI.
fn pli_accepted(agent: &mut crate::ice::Agent, mid: str0m::media::Mid, rid: Option<str0m::media::Rid>) -> bool {
	let mut rtc = agent.rtc_mut();
	let Some(mut writer) = rtc.writer(mid) else {
		return false;
	};
	match writer.request_keyframe(rid, str0m::media::KeyframeRequestKind::Pli) {
		Ok(()) => true,
		Err(str0m::RtcError::NoReceiverSource(_)) | Err(str0m::RtcError::NotReceivingDirection) => false,
		Err(err) => {
			tracing::debug!(?err, "keyframe request refused");
			false
		}
	}
}

fn request_keyframe(
	agent: &mut crate::ice::Agent,
	mid: str0m::media::Mid,
	rid: Option<str0m::media::Rid>,
) -> Result<()> {
	if let Some(mut writer) = agent.rtc_mut().writer(mid) {
		writer
			.request_keyframe(rid, str0m::media::KeyframeRequestKind::Pli)
			.map_err(Error::rtc)?;
	}
	Ok(())
}

/// Which ingested frames may reach the sink, line by line.
///
/// RTP can join a publisher mid-group, and deliver a packet late, as a retransmission does. A
/// frame that depends on a keyframe never seen cannot open a group, so a video line drops its
/// frames until its first keyframe, asking the publisher for one meanwhile where it negotiated
/// PLI. A late frame would rewind a group already published, so a line drops it too: audio,
/// whose every frame opens a group, anything not after its last frame, and video anything
/// before its last keyframe.
#[derive(Default)]
struct IngestOrder {
	lines: HashMap<str0m::media::Mid, IngestLine>,
}

/// Where one ingested line stands.
enum IngestLine {
	/// Video yet to see a keyframe, with when it may next ask for one: `None` without PLI.
	Keyless { request_at: Option<Instant> },
	/// Video forwarding, refusing anything before its last keyframe at `keyframe`, and with when
	/// it may next ask for one (`None` without PLI) to take a deferred timeline step.
	Video { keyframe: u64, request_at: Option<Instant> },
	/// Audio forwarding, refusing anything not after its last frame at `last`.
	Audio { last: Option<u64> },
}

/// What to do with an ingested frame.
#[derive(Debug, PartialEq, Eq)]
enum Admit {
	/// Hand it to the sink.
	Forward,
	/// Drop it.
	Drop,
	/// Drop it and ask the publisher for a keyframe.
	Request,
}

impl IngestOrder {
	/// Start ordering `mid`'s frames; a video line asks for its first keyframe with PLI if `pli`.
	fn open(&mut self, mid: str0m::media::Mid, video: bool, pli: bool, now: Instant) {
		let line = match video {
			true => IngestLine::Keyless {
				request_at: pli.then_some(now),
			},
			false => IngestLine::Audio { last: None },
		};
		self.lines.insert(mid, line);
	}

	/// Whether `mid` is an audio line, whose every frame opens a group.
	fn is_audio(&self, mid: str0m::media::Mid) -> bool {
		matches!(self.lines.get(&mid), Some(IngestLine::Audio { .. }))
	}

	/// Whether to ask `mid`, a video line that deferred a timeline step, for a keyframe now: at
	/// most once an interval, and never without PLI.
	fn keyframe_due(&mut self, mid: str0m::media::Mid, now: Instant) -> bool {
		match self.lines.get_mut(&mid) {
			Some(IngestLine::Video {
				request_at: Some(at), ..
			}) if now >= *at => {
				*at = now.saturating_add(KEYFRAME_REQUEST_INTERVAL);
				true
			}
			_ => false,
		}
	}

	/// Whether a frame on `mid` at its line's RTP time `timestamp_us` reaches the sink, and whether
	/// to ask for a keyframe.
	fn admit(&mut self, mid: str0m::media::Mid, keyframe: bool, timestamp_us: u64, now: Instant) -> Admit {
		let Some(line) = self.lines.get_mut(&mid) else {
			return Admit::Forward;
		};
		match line {
			IngestLine::Keyless { request_at } if !keyframe => match request_at {
				Some(at) if now >= *at => {
					*at = now.saturating_add(KEYFRAME_REQUEST_INTERVAL);
					Admit::Request
				}
				_ => Admit::Drop,
			},
			IngestLine::Keyless { request_at } => {
				*line = IngestLine::Video {
					keyframe: timestamp_us,
					request_at: *request_at,
				};
				Admit::Forward
			}
			IngestLine::Video { keyframe: floor, .. } if timestamp_us < *floor => Admit::Drop,
			IngestLine::Video { keyframe: floor, .. } => {
				if keyframe {
					*floor = timestamp_us;
				}
				Admit::Forward
			}
			IngestLine::Audio { last: Some(last) } if timestamp_us <= *last => Admit::Drop,
			IngestLine::Audio { last } => {
				*last = Some(timestamp_us);
				Admit::Forward
			}
		}
	}
}

/// Per-session clock that rebases each ingested track's raw RTP timestamps onto
/// one timeline so audio and video stay in sync.
///
/// str0m hands us the RTP header timestamp verbatim
/// ([`MediaData::time`](str0m::media::MediaData::time)). Per RFC 3550 that base
/// is random and independent for each track, and str0m applies no RTCP
/// sender-report correlation, so publishing the values as-is would desync audio
/// from video (their bases differ by hours) and start the broadcast at an
/// arbitrary offset. Until every track has an RTCP sender report, we anchor each
/// track on its first frame's arrival. Once reports are available, their common
/// NTP clock replaces arrival time as the cross-track reference. The NTP epoch
/// is chosen so the transition can only move timestamps forward, never rewind a
/// track that has already been published.
#[derive(Default)]
pub(crate) struct IngestClock {
	/// Arrival time of the first frame seen in the session; the timeline origin.
	arrival_epoch: Option<Instant>,
	/// Remote NTP time corresponding to timestamp zero on the published timeline.
	ntp_epoch_us: Option<i128>,
	tracks: HashMap<str0m::media::Mid, IngestTrackClock>,
}

impl IngestClock {
	/// Record the newest RTP-to-NTP correlation for a track.
	///
	/// A report outside the wall range is ignored, keeping the track on arrival
	/// time: RFC 3550 lets a sender without a wall clock report NTP time zero.
	fn observe(&mut self, mid: str0m::media::Mid, sender: str0m::rtp::rtcp::SenderInfo) {
		let Ok(anchor) = SenderAnchor::new(sender) else {
			tracing::debug!(?mid, "ignoring a sender report outside the wall range");
			return;
		};
		self.tracks.entry(mid).or_default().sender = Some(anchor);
		self.establish_ntp_epoch();
	}

	/// Map a raw RTP-derived microsecond timestamp onto the session timeline.
	/// `arrival` is the packet's network time
	/// ([`MediaData::network_time`](str0m::media::MediaData::network_time)).
	///
	/// A track's timeline steps when the sender reports replace arrival time, by as much as the
	/// arrival skew between tracks was. A step is only taken by a frame that `opens_group`, which a
	/// reader can be told is a break ([`Mapped::stepped`]): the readers' clocks follow a track
	/// that continues, and would read the step as drift. A frame that continues a group keeps the
	/// track's timeline until the next one that opens a group.
	fn normalize(&mut self, mid: str0m::media::Mid, arrival: Instant, media_us: u64, opens_group: bool) -> Mapped {
		let epoch = *self.arrival_epoch.get_or_insert(arrival);
		let track = self.tracks.entry(mid).or_default();
		let offset = *track.arrival_offset_us.get_or_insert_with(|| {
			// Signed wall delta from the epoch: a track whose first frame we dequeue
			// after the epoch frame may have actually arrived *before* it, and that
			// lead must pull its timeline earlier (not clamp to the epoch via an
			// unsigned subtraction) so it stays in sync.
			let wall_us = if arrival >= epoch {
				arrival.duration_since(epoch).as_micros() as i64
			} else {
				-(epoch.duration_since(arrival).as_micros() as i64)
			};
			wall_us as i128 - media_us as i128
		});
		let fallback = to_u64(media_us as i128 + offset);
		let previous = track.last_output_us;
		// Where the track's last frame puts this one if its timeline just continues, never
		// behind it: a reordered picture decodes before the last, as its media time says.
		let continued = previous.zip(track.last_media_us).map(|(output, media)| {
			let next = output as i128 + media_us as i128 - media as i128;
			to_u64(next.max(output as i128 + 1))
		});
		track.last_media_us = Some(media_us);
		track.last_output_us = Some(fallback);

		self.establish_ntp_epoch();
		let mapped = self
			.ntp_epoch_us
			.zip(self.tracks.get(&mid).and_then(|track| track.sender))
			.map(|(epoch, sender)| to_u64(sender.capture_time_us(media_us) - epoch));
		let output = match mapped {
			// The epoch chosen during the transition makes `mapped >= fallback`.
			// Later sender reports can make tiny clock corrections, so retain strict
			// monotonicity if one would otherwise move this track backwards.
			Some(mapped) => mapped.max(previous.map_or(fallback, |last| last.saturating_add(1))),
			None => fallback,
		};
		let step = continued.is_some_and(|continued| output > continued.saturating_add(STEP_US));
		let (output, stepped, deferred) = match continued {
			Some(continued) if step && !opens_group => (continued, false, true),
			_ => (output, step, false),
		};
		self.tracks.get_mut(&mid).expect("track was inserted").last_output_us = Some(output);
		Mapped {
			timestamp_us: output,
			stepped,
			deferred,
		}
	}

	/// Switch to the sender's common clock once every negotiated track has both
	/// a media sample and an RTCP sender report.
	fn establish_ntp_epoch(&mut self) {
		// A single RTP clock needs rebasing but no cross-track synchronization.
		// Waiting for two observed tracks also avoids a dormant negotiated m-line
		// preventing active audio and video from ever switching to sender reports.
		if self.ntp_epoch_us.is_some() || self.tracks.len() < 2 {
			return;
		}

		let mut epoch = i128::MAX;
		for track in self.tracks.values() {
			let (Some(sender), Some(media_us), Some(output_us)) =
				(track.sender, track.last_media_us, track.last_output_us)
			else {
				return;
			};
			// Choosing the minimum candidate makes every track's NTP-derived
			// timestamp at least its last published timestamp. The common timeline
			// may jump forward, but no individual track can rewind.
			epoch = epoch.min(sender.capture_time_us(media_us) - output_us as i128);
		}
		self.ntp_epoch_us = Some(epoch);
	}
}

/// How far a frame may land ahead of where its track's timeline continues before it is a step: a
/// sender report's own correction, which readers absorb, stays under it.
const STEP_US: u64 = 20_000;

/// A frame's place on the session timeline.
struct Mapped {
	timestamp_us: u64,
	/// The frame opens a group the track's timeline stepped to, which no earlier frame led to.
	stepped: bool,
	/// The track's timeline should step but this frame continues a group, so it waits for the
	/// next keyframe.
	deferred: bool,
}

#[derive(Default)]
struct IngestTrackClock {
	arrival_offset_us: Option<i128>,
	sender: Option<SenderAnchor>,
	last_media_us: Option<u64>,
	last_output_us: Option<u64>,
}

#[derive(Clone, Copy)]
struct SenderAnchor {
	ntp_us: i128,
	rtp_us: i128,
}

impl SenderAnchor {
	fn new(sender: str0m::rtp::rtcp::SenderInfo) -> std::result::Result<Self, kio::clock::OutOfRange> {
		let wall = kio::clock::Wall::try_from(sender.ntp_time)?;
		Ok(Self {
			ntp_us: wall.saturating_duration_since(kio::clock::Wall::UNIX_EPOCH).as_micros() as i128,
			rtp_us: media_time_to_micros(&sender.rtp_time) as i128,
		})
	}

	fn capture_time_us(self, media_us: u64) -> i128 {
		self.ntp_us + media_us as i128 - self.rtp_us
	}
}

fn to_u64(value: i128) -> u64 {
	value.clamp(0, u64::MAX as i128) as u64
}

/// Log a finished session at the right level, keeping normal WebRTC churn out of the
/// warning stream. `role` labels the path (e.g. `"whip server"`).
pub(crate) fn end(role: &str, result: Result<()>) -> Result<()> {
	match &result {
		Ok(()) => tracing::debug!(role, "session ended"),
		// An abandoned offer (peer answered but never connected) is normal churn, not
		// a failure: keep it out of the warning stream.
		Err(Error::IceTimeout) => tracing::debug!(role, "session ended: ICE never connected"),
		Err(err) => tracing::warn!(%err, role, "session ended"),
	}
	result
}

/// One Tokio task owns the waiter. The channel closing ends the task even when
/// demand never changes again, so a dropped custom-sink session does not leave it.
async fn watch_demand(mut demand: moq_net::track::Demand, tx: mpsc::UnboundedSender<()>) {
	let mut waiter = None;
	loop {
		tokio::select! {
			biased;
			_ = tx.closed() => break,
			step = std::future::poll_fn(|cx| {
				waiter.get_or_insert_with(|| kio::Waiter::new(cx.waker().clone()));
				match demand.poll_wanted_changed(waiter.as_ref().expect("waiter")) {
					std::task::Poll::Ready(Ok(_)) => std::task::Poll::Ready(true),
					std::task::Poll::Ready(Err(_)) => std::task::Poll::Ready(false),
					std::task::Poll::Pending => std::task::Poll::Pending,
				}
			}) => {
				if !step || tx.send(()).is_err() {
					break;
				}
			}
		}
	}
}

/// Convert a str0m [`MediaTime`](str0m::media::MediaTime) to microseconds.
fn media_time_to_micros(time: &str0m::media::MediaTime) -> u64 {
	// MediaTime stores `numer / denom` seconds; cast through i128 so the
	// product doesn't overflow at 90 kHz video timestamps.
	let numer = time.numer() as i128;
	let denom = time.denom() as i128;
	if denom == 0 {
		return 0;
	}
	let micros = (numer.saturating_mul(1_000_000)) / denom;
	micros.max(0) as u64
}

/// Type-erased map of `Mid` -> codec bridge, populated as `MediaAdded`
/// events arrive on the ingest side.
pub(crate) struct Bridges {
	inner: HashMap<str0m::media::Mid, Box<dyn codec::Bridge>>,
	/// The finished bridges' tracks, served until the bridges are dropped.
	finished: Vec<codec::Finished>,
}

impl Bridges {
	pub fn new() -> Self {
		Self {
			inner: HashMap::new(),
			finished: Vec::new(),
		}
	}

	pub fn insert(&mut self, mid: str0m::media::Mid, bridge: Box<dyn codec::Bridge>) {
		self.inner.insert(mid, bridge);
	}

	pub fn push(&mut self, mid: str0m::media::Mid, frame: codec::Frame) -> Result<()> {
		if let Some(bridge) = self.inner.get_mut(&mid) {
			bridge.push(frame)?;
		}
		Ok(())
	}

	/// Wanted group and largest written group for each video bridge.
	pub fn join_samples(&mut self) -> Vec<(str0m::media::Mid, Option<u64>, Option<u64>)> {
		self.inner
			.iter()
			.filter_map(|(&mid, bridge)| bridge.join_sample().map(|(wanted, largest)| (mid, wanted, largest)))
			.collect()
	}

	pub fn demand(&mut self, mid: str0m::media::Mid) -> Option<moq_net::track::Demand> {
		self.inner.get(&mid).and_then(|bridge| bridge.demand())
	}

	pub fn discontinuity(&mut self, mid: str0m::media::Mid) -> Result<()> {
		if let Some(bridge) = self.inner.get_mut(&mid) {
			bridge.discontinuity()?;
		}
		Ok(())
	}

	/// Finish every bridge's track after the final frame.
	pub fn finish(&mut self) -> Result<()> {
		for bridge in std::mem::take(&mut self.inner).into_values() {
			self.finished.push(bridge.finish()?);
		}
		Ok(())
	}

	/// Abort every bridge's track with `err` so subscribers see the real cause
	/// rather than a bare `Error::Dropped`.
	///
	/// Aborting consumes each bridge, so the map is emptied: the session is over.
	pub fn abort(&mut self, err: moq_net::Error) {
		for bridge in std::mem::take(&mut self.inner).into_values() {
			bridge.abort(err.clone());
		}
	}
}

/// Build a [`Rtc`] with `CodecConfig` restricted to the supplied codecs.
///
/// Used by the two egress paths so we don't advertise codecs we have no
/// source for in the catalog (WHIP client) or accept incoming codecs we
/// can't fulfil (WHEP server). For both, the negotiated SDP intersects with
/// what we can actually deliver, so `MediaAdded` only fires for codecs that
/// [`crate::egress::EgressSource`] can match to a rendition.
pub fn rtc_config_with_codecs(codecs: &[str0m::format::Codec]) -> Result<str0m::RtcConfig> {
	use str0m::format::Codec;
	// str0m fulfils NACK resends from the video send buffer (default 1000
	// packets). MoQ has no PLI path back to the publisher, so a late joiner's
	// recovery is whatever the peer can NACK out of this buffer while the current
	// group is still in flight. Widen it so a large keyframe plus the rest of the
	// group stays recoverable instead of aging out after ~1000 packets.
	let mut config = rtc_config()?
		.clear_codecs()
		.set_send_buffer_video(EGRESS_SEND_BUFFER_VIDEO);
	for c in codecs {
		config = match c {
			Codec::Opus => config.enable_opus(true, false),
			Codec::H264 => config.enable_h264(true),
			Codec::H265 => config.enable_h265(true),
			Codec::Vp8 => config.enable_vp8(true),
			Codec::Vp9 => config.enable_vp9(true),
			Codec::Av1 => config.enable_av1(true),
			// Any other codec str0m grows is one we have no egress source for.
			_ => config,
		};
	}
	Ok(config)
}

/// A str0m config on rind's crypto, refusing a CPU that rind cannot run on.
pub(crate) fn rtc_config() -> std::result::Result<str0m::RtcConfig, moq_crypto::cpu::UnsupportedCpu> {
	moq_crypto::cpu::check()?;
	// rind-str0m repeats the check above, so its error is unreachable here.
	let crypto = rind_str0m::default_provider().expect("the CPU check passed");
	Ok(str0m::RtcConfig::new()
		.set_crypto_provider(Arc::new(crypto))
		// str0m's default today, pinned so a release that turns on DTLS 1.3 or
		// version auto-selection changes the wire only when MoQ opts in.
		.set_dtls_version(str0m::config::DtlsVersion::Dtls12))
}

/// Build a codec-restricted [`Rtc`] for the client egress path (which lets
/// str0m mint its own ICE credentials). The server egress path uses
/// [`rtc_config_with_codecs`] directly so it can inject the mux's known
/// credentials before building.
pub fn rtc_with_codecs(codecs: &[str0m::format::Codec]) -> Result<Rtc> {
	Ok(rtc_config_with_codecs(codecs)?.build(kio::clock::now().into_std()))
}

/// Bind an ephemeral UDP socket for a single client session, read by its own
/// [`crate::ice::reader`], advertising the bound address (loopback when it is
/// unspecified).
///
/// The client paths are 1:1 (one socket per dialed session, no demux); the
/// server paths share one socket via `crate::server::mux` instead.
pub async fn bind_udp() -> Result<crate::ice::Socket> {
	let udp = Arc::new(UdpSocket::bind(("0.0.0.0", 0)).await?);
	let locals = advertised_candidates(&[], udp.local_addr()?)?;
	Ok(crate::ice::Socket::new(udp.clone(), locals, crate::ice::reader(udp))?)
}

/// The ICE host candidates to advertise for a socket bound at `local`, validated.
pub(crate) fn advertised_candidates(advertise: &[SocketAddr], local: SocketAddr) -> Result<Vec<SocketAddr>> {
	let port = local.port();
	let candidates = if advertise.is_empty() {
		let ip = match local.ip() {
			IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
			IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
			ip => ip,
		};

		let candidate = SocketAddr::new(ip, port);
		if candidate != local {
			tracing::info!(bound = %local, advertised = %candidate, "webrtc udp bind is unspecified, advertising loopback ICE candidate");
		}
		vec![candidate]
	} else {
		// Sent as given: a NAT or load balancer may forward another public port to
		// the bound one. Port 0 asks for the bound port.
		advertise
			.iter()
			.map(|addr| match addr.port() {
				0 => SocketAddr::new(addr.ip(), port),
				_ => *addr,
			})
			.collect()
	};

	for addr in &candidates {
		Candidate::host(*addr, "udp").map_err(Error::rtc)?;
	}
	Ok(candidates)
}

#[cfg(test)]
mod tests {
	use std::time::{Duration, SystemTime, UNIX_EPOCH};

	use str0m::media::Mid;
	use str0m::rtp::Ssrc;
	use str0m::rtp::rtcp::SenderInfo;

	use super::*;

	/// A video line drops its frames until its first keyframe, asking for one at once and then
	/// at most once an interval, and forwards everything after it; a line without PLI waits
	/// without asking.
	#[test]
	fn video_waits_for_its_first_keyframe() {
		let mut order = IngestOrder::default();
		let (video, silent) = (Mid::from("1"), Mid::from("2"));
		let t0 = Instant::now();
		order.open(video, true, true, t0);
		order.open(silent, true, false, t0);

		assert_eq!(order.admit(video, false, 0, t0), Admit::Request);
		let early = t0.saturating_add(KEYFRAME_REQUEST_INTERVAL - Duration::from_millis(1));
		assert_eq!(order.admit(video, false, 33_000, early), Admit::Drop);
		let due = t0.saturating_add(KEYFRAME_REQUEST_INTERVAL);
		assert_eq!(order.admit(video, false, 66_000, due), Admit::Request);
		assert_eq!(order.admit(video, true, 100_000, due), Admit::Forward);
		assert_eq!(order.admit(video, false, 133_000, due), Admit::Forward);

		let late = t0.saturating_add(KEYFRAME_REQUEST_INTERVAL * 5);
		assert_eq!(order.admit(silent, false, 0, late), Admit::Drop);
		assert_eq!(order.admit(silent, true, 33_000, late), Admit::Forward);
	}

	/// A late frame is dropped where it would rewind a published group: audio anything not
	/// after its last frame, video anything before its last keyframe. A video delta may still
	/// dip below another delta, as a reordered picture does.
	#[test]
	fn late_frames_are_dropped() {
		let mut order = IngestOrder::default();
		let (audio, video) = (Mid::from("0"), Mid::from("1"));
		let t0 = Instant::now();
		order.open(audio, false, false, t0);
		order.open(video, true, false, t0);

		assert_eq!(order.admit(audio, false, 40_000, t0), Admit::Forward);
		assert_eq!(order.admit(audio, false, 20_000, t0), Admit::Drop);
		assert_eq!(order.admit(audio, false, 40_000, t0), Admit::Drop);
		assert_eq!(order.admit(audio, false, 60_000, t0), Admit::Forward);

		assert_eq!(order.admit(video, true, 100_000, t0), Admit::Forward);
		assert_eq!(order.admit(video, false, 166_000, t0), Admit::Forward);
		assert_eq!(order.admit(video, false, 133_000, t0), Admit::Forward);
		assert_eq!(order.admit(video, false, 66_000, t0), Admit::Drop);
		assert_eq!(order.admit(video, true, 66_000, t0), Admit::Drop);
		assert_eq!(order.admit(video, true, 200_000, t0), Admit::Forward);
		assert_eq!(order.admit(video, false, 166_000, t0), Admit::Drop);
	}

	#[test]
	fn sender_reports_outside_the_wall_range_are_ignored() {
		let mut clock = IngestClock::default();
		let audio = Mid::from("0");
		let video = Mid::from("1");
		let t0 = Instant::now();
		assert_eq!(normalize(&mut clock, audio, t0, 0), 0);
		assert_eq!(
			normalize(&mut clock, video, t0.saturating_add(Duration::from_millis(50)), 0),
			50_000
		);

		// NTP time zero (1900), which a sender without a wall clock may report, and past 2554.
		let ntp_zero = UNIX_EPOCH - Duration::from_secs(2_208_988_800);
		clock.observe(audio, sender_info(1, ntp_zero, 0));
		clock.observe(
			video,
			sender_info(2, UNIX_EPOCH + Duration::from_secs(18_446_744_074), 0),
		);
		assert!(clock.tracks.values().all(|track| track.sender.is_none()));

		// Both tracks stay on arrival time.
		assert_eq!(
			normalize(&mut clock, audio, t0.saturating_add(Duration::from_secs(1)), 1_000_000),
			1_000_000
		);
		assert_eq!(
			normalize(
				&mut clock,
				video,
				t0.saturating_add(Duration::from_millis(1_050)),
				1_000_000
			),
			1_050_000
		);
		assert!(SenderAnchor::new(sender_info(1, UNIX_EPOCH, 0)).is_ok());
	}

	#[test]
	fn media_flow_respects_negotiated_direction() {
		use str0m::media::Direction::{Inactive, RecvOnly, SendOnly, SendRecv};

		assert!(MediaFlow::Ingest.accepts(RecvOnly));
		assert!(MediaFlow::Ingest.accepts(SendRecv));
		assert!(!MediaFlow::Ingest.accepts(SendOnly));
		assert!(!MediaFlow::Ingest.accepts(Inactive));

		assert!(MediaFlow::Egress.accepts(SendOnly));
		assert!(MediaFlow::Egress.accepts(SendRecv));
		assert!(!MediaFlow::Egress.accepts(RecvOnly));
		assert!(!MediaFlow::Egress.accepts(Inactive));
	}

	#[test]
	fn advertised_candidates_use_loopback_for_unspecified_ipv4() {
		let local: SocketAddr = "0.0.0.0:4444".parse().unwrap();
		let candidates = advertised_candidates(&[], local).unwrap();
		assert_eq!(candidates, vec!["127.0.0.1:4444".parse().unwrap()]);
	}

	#[test]
	fn advertised_candidates_use_loopback_for_unspecified_ipv6() {
		let local: SocketAddr = "[::]:4444".parse().unwrap();
		let candidates = advertised_candidates(&[], local).unwrap();
		assert_eq!(candidates, vec!["[::1]:4444".parse().unwrap()]);
	}

	#[test]
	fn advertised_candidates_keep_bound_address_when_specific() {
		let local: SocketAddr = "127.0.0.1:4444".parse().unwrap();
		assert_eq!(advertised_candidates(&[], local).unwrap(), vec![local]);
	}

	#[test]
	fn advertised_candidates_reject_configured_unspecified_addresses() {
		let local: SocketAddr = "127.0.0.1:4444".parse().unwrap();
		let advertised = vec!["0.0.0.0:1000".parse().unwrap()];
		assert!(advertised_candidates(&advertised, local).is_err());
	}

	#[test]
	fn ingest_clock_tracks_rtp_delta_within_track() {
		let mut clock = IngestClock::default();
		let mid = Mid::from("0");
		let t0 = Instant::now();
		// Raw RTP base is a large random value; the first frame must map to 0.
		assert_eq!(normalize(&mut clock, mid, t0, 5_000_000_000), 0);
		// A later frame advances by the RTP delta, not by arrival jitter.
		let arrival = t0.saturating_add(Duration::from_millis(17)); // jittered arrival, ignored after anchor
		assert_eq!(normalize(&mut clock, mid, arrival, 5_000_020_000), 20_000);
	}

	#[test]
	fn ingest_clock_keeps_tracks_in_sync_via_arrival() {
		let mut clock = IngestClock::default();
		let audio = Mid::from("0");
		let video = Mid::from("1");
		let t0 = Instant::now();
		// Audio anchors the session at 0 with its own random RTP base.
		assert_eq!(normalize(&mut clock, audio, t0, 1_000_000_000), 0);
		// Video's first frame arrives 5 ms later with an unrelated RTP base; it
		// must land at +5 ms on the shared timeline, not at video's raw base.
		let video_arrival = t0.saturating_add(Duration::from_millis(5));
		assert_eq!(normalize(&mut clock, video, video_arrival, 8_000_000_000), 5_000);
		// And then track its own RTP delta.
		assert_eq!(
			normalize(
				&mut clock,
				video,
				video_arrival.saturating_add(Duration::from_millis(33)),
				8_000_033_000
			),
			38_000
		);
	}

	#[test]
	fn ingest_clock_handles_track_arriving_before_epoch() {
		let mut clock = IngestClock::default();
		let audio = Mid::from("0");
		let video = Mid::from("1");
		let t0 = Instant::now();
		// Audio's MediaData is dequeued first and sets the epoch at t0.
		assert_eq!(normalize(&mut clock, audio, t0, 1_000_000), 0);
		// Video's first frame actually arrived 5 ms *before* the epoch. Its lead
		// pulls the start below zero (clamped to 0), and a frame 33 ms into video
		// lands 28 ms onto the shared timeline (33 ms - the 5 ms head start).
		let video_arrival = t0.saturating_sub(Duration::from_millis(5));
		assert_eq!(normalize(&mut clock, video, video_arrival, 8_000_000), 0);
		assert_eq!(
			normalize(
				&mut clock,
				video,
				video_arrival.saturating_add(Duration::from_millis(33)),
				8_033_000
			),
			28_000
		);
	}

	#[test]
	fn ingest_clock_replaces_arrival_jitter_with_sender_report_sync() {
		let mut clock = IngestClock::default();
		let audio = Mid::from("0");
		let video = Mid::from("1");
		let t0 = Instant::now();
		let audio_base = 1_000_000_000;
		let video_base = 8_000_000_000;

		assert_eq!(normalize(&mut clock, audio, t0, audio_base), 0);
		assert_eq!(
			normalize(
				&mut clock,
				video,
				t0.saturating_add(Duration::from_millis(50)),
				video_base
			),
			50_000
		);
		assert_eq!(
			normalize(
				&mut clock,
				audio,
				t0.saturating_add(Duration::from_secs(1)),
				audio_base + 1_000_000
			),
			1_000_000
		);
		assert_eq!(
			normalize(
				&mut clock,
				video,
				t0.saturating_add(Duration::from_millis(1_050)),
				video_base + 1_000_000,
			),
			1_050_000
		);

		// Both reports identify the same capture instant despite unrelated RTP
		// bases. The 50 ms first-packet arrival skew must disappear permanently.
		let report_time = UNIX_EPOCH + Duration::from_secs(1_700_000_001);
		clock.observe(audio, sender_info(1, report_time, audio_base + 1_000_000));
		clock.observe(video, sender_info(2, report_time, video_base + 1_000_000));

		let audio_time = normalize(
			&mut clock,
			audio,
			t0.saturating_add(Duration::from_millis(1_020)),
			audio_base + 1_020_000,
		);
		let video_time = normalize(
			&mut clock,
			video,
			t0.saturating_add(Duration::from_millis(1_070)),
			video_base + 1_020_000,
		);
		assert_eq!(audio_time, video_time);
		assert_eq!(audio_time, 1_070_000);
	}

	/// `mid`'s frame as the timeline maps it, every frame opening a group.
	fn normalize(clock: &mut IngestClock, mid: Mid, arrival: Instant, media_us: u64) -> u64 {
		clock.normalize(mid, arrival, media_us, true).timestamp_us
	}

	/// The sender reports step the track that arrived earlier than the other forward, once, by the
	/// arrival skew they replace: audio, whose every frame opens a group, takes the step and says
	/// so, and video keeps its timeline through its deltas and takes it at its next keyframe.
	#[test]
	fn the_sender_reports_step_a_track_where_a_group_opens() {
		let mut clock = IngestClock::default();
		let audio = Mid::from("0");
		let video = Mid::from("1");
		let t0 = Instant::now();
		let (audio_base, video_base) = (1_000_000_000, 8_000_000_000);
		// A frame of media time `ms` that arrived `late` ms after it was captured.
		let frame = |clock: &mut IngestClock, mid, ms: u64, late: u64, base: u64, opens_group| {
			let arrival = t0.saturating_add(Duration::from_millis(ms + late));
			clock.normalize(mid, arrival, base + ms * 1_000, opens_group)
		};

		// Video arrives 300 ms behind audio, though both were captured at the same instant.
		for ms in (0..1_000).step_by(20) {
			assert!(!frame(&mut clock, audio, ms, 0, audio_base, true).stepped);
			assert!(!frame(&mut clock, video, ms, 300, video_base, ms == 0).stepped);
		}

		// Both reports name one capture instant for media time 1 s.
		let report_time = UNIX_EPOCH + Duration::from_secs(1_700_000_001);
		clock.observe(audio, sender_info(1, report_time, audio_base + 1_000_000));
		clock.observe(video, sender_info(2, report_time, video_base + 1_000_000));

		// Audio was placed 300 ms ahead of where it belongs next to video, and no track may
		// rewind, so audio moves forward and video stays.
		let audio_next = frame(&mut clock, audio, 1_000, 0, audio_base, true);
		assert!(audio_next.stepped, "audio takes the step");
		assert_eq!(audio_next.timestamp_us, 1_300_000);
		let delta = frame(&mut clock, video, 1_000, 300, video_base, false);
		assert!(!delta.stepped, "a video delta continues its group");
		assert_eq!(delta.timestamp_us, 1_300_000);
		// Neither steps again.
		for ms in (1_020..2_000).step_by(20) {
			assert!(!frame(&mut clock, audio, ms, 0, audio_base, true).stepped);
			assert!(!frame(&mut clock, video, ms, 300, video_base, false).stepped);
		}
	}

	/// A video line with its timeline stepping forward keeps it through the deltas of its group and
	/// takes it, saying so, at the keyframe that opens the next.
	#[test]
	fn video_takes_a_step_at_its_next_keyframe() {
		let mut clock = IngestClock::default();
		let audio = Mid::from("0");
		let video = Mid::from("1");
		let t0 = Instant::now();
		let (audio_base, video_base) = (1_000_000_000, 8_000_000_000);
		let frame = |clock: &mut IngestClock, mid, ms: u64, late: u64, base: u64, opens_group| {
			let arrival = t0.saturating_add(Duration::from_millis(ms + late));
			clock.normalize(mid, arrival, base + ms * 1_000, opens_group)
		};

		// Audio arrives 300 ms behind video, so video steps forward once the reports arrive.
		for ms in (0..1_000).step_by(40) {
			assert!(!frame(&mut clock, video, ms, 0, video_base, ms == 0).stepped);
			assert!(!frame(&mut clock, audio, ms, 300, audio_base, true).stepped);
		}
		let report_time = UNIX_EPOCH + Duration::from_secs(1_700_000_001);
		clock.observe(audio, sender_info(1, report_time, audio_base + 1_000_000));
		clock.observe(video, sender_info(2, report_time, video_base + 1_000_000));

		for ms in (1_000..1_200).step_by(40) {
			let delta = frame(&mut clock, video, ms, 0, video_base, false);
			assert!(!delta.stepped, "{ms}");
			assert!(delta.deferred, "{ms}: a deferred step asks for a keyframe");
			assert_eq!(delta.timestamp_us, ms * 1_000, "a delta continues its group");
		}
		let key = frame(&mut clock, video, 1_200, 0, video_base, true);
		assert!(key.stepped, "the keyframe takes the step");
		assert!(!key.deferred);
		assert_eq!(key.timestamp_us, 1_500_000);
		let after = frame(&mut clock, video, 1_240, 0, video_base, false);
		assert!(!after.stepped && !after.deferred);
	}

	/// A video line that deferred a step asks for a keyframe at once and then at most once an
	/// interval, as long as it negotiated PLI.
	#[test]
	fn a_deferred_step_asks_for_a_keyframe() {
		let mut order = IngestOrder::default();
		let (video, silent, audio) = (Mid::from("1"), Mid::from("2"), Mid::from("0"));
		let t0 = Instant::now();
		order.open(video, true, true, t0);
		order.open(silent, true, false, t0);
		order.open(audio, false, true, t0);
		for mid in [video, silent] {
			assert_eq!(order.admit(mid, true, 0, t0), Admit::Forward);
		}

		assert!(order.keyframe_due(video, t0));
		let early = t0.saturating_add(KEYFRAME_REQUEST_INTERVAL - Duration::from_millis(1));
		assert!(!order.keyframe_due(video, early));
		assert!(order.keyframe_due(video, t0.saturating_add(KEYFRAME_REQUEST_INTERVAL)));

		let late = t0.saturating_add(KEYFRAME_REQUEST_INTERVAL * 5);
		assert!(!order.keyframe_due(silent, late), "no PLI, no request");
		assert!(!order.keyframe_due(audio, late), "audio opens a group on every frame");
	}

	/// A reordered picture, which decodes before the one sent ahead of it, lands where its own media
	/// time puts it before the reports, and is no step after them.
	#[test]
	fn a_reordered_picture_is_no_step() {
		let mut clock = IngestClock::default();
		let video = Mid::from("1");
		let t0 = Instant::now();
		let at = |ms: u64| t0.saturating_add(Duration::from_millis(ms));
		let base = 8_000_000_000;
		let times = |clock: &mut IngestClock, frames: [u64; 3]| {
			frames.map(|ms| {
				let mapped = clock.normalize(video, at(ms), base + ms * 1_000, ms == 100);
				assert!(!mapped.stepped);
				mapped.timestamp_us
			})
		};
		assert_eq!(times(&mut clock, [100, 166, 133]), [0, 66_000, 33_000]);
		let report_time = UNIX_EPOCH + Duration::from_secs(1_700_000_001);
		clock.observe(video, sender_info(2, report_time, base + 133_000));
		// With one track the reports change nothing, and a delta keeps its place.
		assert_eq!(times(&mut clock, [200, 266, 233]), [100_000, 166_000, 133_000]);
	}

	/// Demand watcher regressions. The sink is a real moq-net track. The loop is
	/// `Session::run_loop`. The agent is replaced after negotiate so the writer is missing.
	mod demand_watch {
		use std::sync::{Arc, Mutex};
		use std::time::Duration;

		use super::*;

		struct Sink {
			track: Arc<Mutex<moq_net::track::Producer>>,
			mid: str0m::media::Mid,
		}

		impl MediaSink for Sink {
			fn on_track(
				&mut self,
				_: str0m::media::Mid,
				_: str0m::media::MediaKind,
				_: str0m::format::Codec,
				_: Option<(u32, u32)>,
			) -> Result<()> {
				Ok(())
			}
			fn on_frame(&mut self, _: str0m::media::Mid, _: codec::Frame) -> Result<()> {
				Ok(())
			}
			fn on_discontinuity(&mut self, _: str0m::media::Mid) -> Result<()> {
				Ok(())
			}
			fn abort(&mut self, _: moq_net::Error) {}
			fn finish(&mut self) -> Result<moq_net::broadcast::Producer> {
				unreachable!("the watcher tests do not finish the session")
			}
			fn demand(&mut self, _: str0m::media::Mid) -> Option<moq_net::track::Demand> {
				Some(self.track.lock().expect("track").demand())
			}
			fn join_samples(&mut self) -> Vec<(str0m::media::Mid, Option<u64>, Option<u64>)> {
				let track = self.track.lock().expect("track");
				vec![(
					self.mid,
					track.demand().wanted(),
					track.largest().map(|position| position.group),
				)]
			}
		}

		fn over_ratio(track: &moq_net::track::Producer) {
			over_ratio_at(track, 1);
		}

		fn over_ratio_at(track: &moq_net::track::Producer, start: u64) {
			let mut group = track.create_group(moq_net::group::Info { start }).unwrap();
			group
				.write_frame(moq_net::Timestamp::unscaled(start), &b"key"[..])
				.unwrap();
			group
				.write_frame(moq_net::Timestamp::unscaled(start), vec![0u8; 13])
				.unwrap();
			group.finish().unwrap();
		}

		async fn open_line() -> (Session, Arc<Mutex<moq_net::track::Producer>>, str0m::media::Mid) {
			let now = Instant::now().into_std();
			let mut offerer = rtc_config().unwrap().build(now);
			let mut api = offerer.sdp_api();
			let mid = api.add_media(
				str0m::media::MediaKind::Video,
				str0m::media::Direction::SendOnly,
				None,
				None,
				None,
			);
			let (offer, _) = api.apply().unwrap();
			let mut rtc = rtc_config().unwrap().build(now);
			rtc.sdp_api().accept_offer(offer).unwrap();
			let broadcast = moq_net::broadcast::Info::new().produce();
			let track = broadcast
				.unique_track("v", moq_net::track::Info::default().with_refresh(Some(4)))
				.unwrap();
			let track = Arc::new(Mutex::new(track));
			let mut session = Session::ingest(
				rtc,
				bind_udp().await.unwrap(),
				Box::new(Sink {
					track: track.clone(),
					mid,
				}),
			)
			.unwrap()
			.with_keyframes(crate::keyframe::Keyframes::trial());
			session.handle_media(mid).unwrap();
			session.agent =
				crate::ice::Agent::new(rtc_config().unwrap().build(now), bind_udp().await.unwrap()).unwrap();
			(session, track, mid)
		}

		async fn drive(session: &mut Session) {
			assert!(
				tokio::time::timeout(Duration::from_millis(50), session.run_loop())
					.await
					.is_err()
			);
		}

		#[tokio::test]
		async fn queued_notifications_still_see_the_attach_baseline() {
			let (mut session, track, mid) = open_line().await;
			tokio::task::yield_now().await;
			assert!(
				session.demand_rx.len() >= 1,
				"the first poll queues the sample taken at attach"
			);
			over_ratio(&track.lock().unwrap());
			let _subscriber = track.lock().unwrap().subscribe(None);
			tokio::task::yield_now().await;
			assert!(session.demand_rx.len() >= 2);
			drive(&mut session).await;
			assert_eq!(
				session.gates[&mid].held, 1,
				"the late high sample is a change from the empty baseline"
			);
			assert!(crate::keyframe::cause_names(session.gates[&mid].causes()).contains(&"join"));
		}

		#[tokio::test]
		async fn a_join_before_the_watcher_polls_uses_the_attach_baseline() {
			let (mut session, track, mid) = open_line().await;
			over_ratio(&track.lock().unwrap());
			let _subscriber = track.lock().unwrap().subscribe(None);
			drive(&mut session).await;
			assert_eq!(session.gates[&mid].held, 1);
			assert!(crate::keyframe::cause_names(session.gates[&mid].causes()).contains(&"join"));
		}

		#[tokio::test]
		async fn unchanged_and_under_ratio_demand_do_not_ask() {
			let (mut session, track, mid) = open_line().await;
			drive(&mut session).await;
			assert_eq!(session.gates[&mid].held, 0);
			let mut group = track
				.lock()
				.unwrap()
				.create_group(moq_net::group::Info { start: 1 })
				.unwrap();
			group.write_frame(moq_net::Timestamp::unscaled(1), &b"key"[..]).unwrap();
			group.finish().unwrap();
			let _subscriber = track.lock().unwrap().subscribe(None);
			drive(&mut session).await;
			assert_eq!(
				session.gates[&mid].held, 0,
				"under the ratio, wanted does not pass the largest group"
			);
		}

		#[tokio::test]
		async fn a_join_while_parked_does_not_touch_the_writer() {
			let (mut session, track, mid) = open_line().await;
			drive(&mut session).await;
			let policy = crate::keyframe::Keyframes::trial();
			session
				.gates
				.get_mut(&mid)
				.unwrap()
				.note(crate::keyframe::Cause::Period, Instant::now(), &policy);
			session.fire_gates();
			assert_eq!(session.gates[&mid].held, 1);
			assert!(session.gates[&mid].deadline().is_none());
			over_ratio(&track.lock().unwrap());
			let _subscriber = track.lock().unwrap().subscribe(None);
			drive(&mut session).await;
			assert_eq!(
				session.gates[&mid].held, 1,
				"join records the cause and leaves the parked writer alone"
			);
			assert!(crate::keyframe::cause_names(session.gates[&mid].causes()).contains(&"join"));
			for _ in 0..100 {
				session.fire_gates();
			}
			assert_eq!(session.gates[&mid].held, 1);
		}

		#[tokio::test(start_paused = true)]
		async fn a_queued_join_is_decided_before_the_simultaneous_period() {
			let (mut session, track, mid) = open_line().await;
			let policy = crate::keyframe::Keyframes::trial();
			let opened = Instant::now();
			// One accepted send so the period and the floor can meet, then replace the gate
			// the open already armed. The writer stays missing for the next attempt.
			let mut gate = crate::keyframe::Gate::open(&policy, opened, true);
			gate.note(crate::keyframe::Cause::Startup, opened, &policy);
			assert!(gate.poll_send(&policy, opened, true).is_some());
			session.gates.insert(mid, gate);
			tokio::time::advance(policy.period).await;
			over_ratio(&track.lock().unwrap());
			let _subscriber = track.lock().unwrap().subscribe(None);
			tokio::task::yield_now().await;
			assert!(
				tokio::time::timeout(Duration::from_millis(1), session.run_loop())
					.await
					.is_err()
			);
			assert_eq!(
				session.gates[&mid].held, 1,
				"one attempt at the period, not a second after another floor"
			);
			let names = crate::keyframe::cause_names(session.gates[&mid].causes());
			assert!(names.contains(&"join"), "{names:?}");
		}

		#[tokio::test]
		async fn replacing_the_track_rebases_before_the_next_join() {
			let (mut session, track, mid) = open_line().await;
			drive(&mut session).await;
			let broadcast = moq_net::broadcast::Info::new().produce();
			let replacement = broadcast
				.unique_track("v2", moq_net::track::Info::default().with_refresh(Some(4)))
				.unwrap();
			over_ratio(&replacement);
			let _subscriber = replacement.subscribe(None);
			assert!(replacement.demand().wanted() > replacement.largest().map(|position| position.group));
			*track.lock().unwrap() = replacement.clone();
			let policy = session.keyframes.expect("trial");
			session.attach_demand(mid, policy);
			drive(&mut session).await;
			assert_eq!(
				session.gates[&mid].held, 0,
				"the rendition's first sample is its baseline"
			);
			// The pending refresh was the baseline. A new over-ratio group and a new
			// subscriber ask for a group strictly after that sample.
			over_ratio_at(&replacement, 3);
			let _again = replacement.subscribe(None);
			let wanted = replacement.demand().wanted();
			let largest = replacement.largest().map(|position| position.group);
			drive(&mut session).await;
			assert_eq!(session.gates[&mid].held, 1, "wanted {wanted:?} largest {largest:?}");
			assert!(crate::keyframe::cause_names(session.gates[&mid].causes()).contains(&"join"));
		}

		/// A real publisher socket sends a VP8 interframe first. The session admits it
		/// through `handle_event` (no `Gate::note`) and the answerer's writer emits an
		/// RTCP PLI, which the publisher reads off the UDP socket before any keyframe.
		#[tokio::test]
		async fn a_keyless_first_delta_emits_an_rtcp_pli_on_the_socket() {
			use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
			use std::sync::Mutex as StdMutex;

			use str0m::media::{Direction, MediaKind};
			use str0m::{IceConnectionState, Input, Output};

			const DELTA: u8 = 1;
			const PLI: u8 = 2;
			const KEY: u8 = 3;

			let phase = Arc::new(AtomicU8::new(0));
			let pli_count = Arc::new(AtomicU64::new(0));
			let first_keyframe = Arc::new(AtomicBool::new(false));
			let held_after_delta = Arc::new(AtomicU64::new(u64::MAX));
			let pub_sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
			let pub_addr = pub_sock.local_addr().unwrap();
			let now = std::time::Instant::now();
			let mut offerer = rtc_config().unwrap().build(now);
			offerer
				.add_local_candidate(Candidate::host(pub_addr, "udp").unwrap())
				.unwrap();
			let mut api = offerer.sdp_api();
			let mid = api.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
			let (offer, pending) = api.apply().unwrap();

			let ing_sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
			let ing_addr = ing_sock.local_addr().unwrap();
			let mut answerer = rtc_config().unwrap().build(now);
			answerer
				.add_local_candidate(Candidate::host(ing_addr, "udp").unwrap())
				.unwrap();
			let answer = answerer.sdp_api().accept_offer(offer).unwrap();
			offerer.sdp_api().accept_answer(pending, answer).unwrap();

			let socket = crate::ice::Socket::new(
				ing_sock.clone(),
				vec![ing_addr],
				crate::ice::reader(ing_sock.clone()),
			)
			.unwrap();
			let broadcast = moq_net::broadcast::Info::new().produce();
			let track = broadcast
				.unique_track("v", moq_net::track::Info::default().with_refresh(Some(4)))
				.unwrap();
			let track = Arc::new(StdMutex::new(track));
			let mut session = Session::ingest(
				answerer,
				socket,
				Box::new(Sink {
					track: track.clone(),
					mid,
				}),
			)
			.unwrap()
			.with_keyframes(crate::keyframe::Keyframes::trial());
			session.handle_media(mid).unwrap();
			assert!(
				session.gates[&mid].deadline().is_some(),
				"trial arms a period only when the line negotiated PLI"
			);

			let phase_pub = phase.clone();
			let pli_pub = pli_count.clone();
			let publisher = tokio::spawn(async move {
				let mut buf = vec![0u8; 2048];
				let mut delta_written = false;
				let mut key_written = false;
				loop {
					if phase_pub.load(Ordering::SeqCst) == KEY && key_written {
						tokio::time::sleep(Duration::from_millis(200)).await;
						return;
					}
					let timeout = match offerer.poll_output() {
						Ok(Output::Timeout(at)) => at,
						Ok(Output::Transmit(tx)) => {
							let _ = pub_sock.send_to(&tx.contents, tx.destination).await;
							continue;
						}
						Ok(Output::Event(event)) => {
							if let Event::IceConnectionStateChange(IceConnectionState::Connected) = &event {
								delta_written = write_vp8(&mut offerer, mid, 0, false) || delta_written;
								if delta_written {
									phase_pub.store(DELTA, Ordering::SeqCst);
								}
							}
							continue;
						}
						Err(err) => panic!("publisher poll: {err}"),
					};
					tokio::select! {
						read = pub_sock.recv_from(&mut buf) => {
							let (n, from) = read.unwrap();
							if packet_has_pli(&buf[..n]) {
								let seen = pli_pub.fetch_add(1, Ordering::SeqCst);
								if seen == 0 {
									phase_pub.store(PLI, Ordering::SeqCst);
								}
							}
							let recv = str0m::net::Receive::new(
								str0m::net::Protocol::Udp,
								from,
								pub_addr,
								&buf[..n],
							)
							.unwrap();
							offerer
								.handle_input(Input::Receive(std::time::Instant::now(), recv))
								.unwrap();
						}
						_ = tokio::time::sleep_until(tokio::time::Instant::from_std(timeout)) => {
							offerer.handle_input(Input::Timeout(std::time::Instant::now())).unwrap();
							if !delta_written {
								delta_written = write_vp8(&mut offerer, mid, 0, false);
								if delta_written {
									phase_pub.store(DELTA, Ordering::SeqCst);
								}
							} else if pli_pub.load(Ordering::SeqCst) > 0 && !key_written {
								key_written = write_vp8(&mut offerer, mid, 3_000, true);
								if key_written {
									phase_pub.store(KEY, Ordering::SeqCst);
								}
							}
						}
					}
				}
			});

			let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
			let mut saw_delta = false;
			loop {
				if tokio::time::Instant::now() > deadline {
					break;
				}
				tokio::select! {
					event = session.agent.next() => {
						let event = event.expect("ingest agent");
						let sample = match &event {
							Event::MediaData(data) => Some((data.is_keyframe(), data.mid)),
							_ => None,
						};
						session.handle_event(event).unwrap();
						if let Some((keyframe, sample_mid)) = sample {
							assert_eq!(sample_mid, mid);
							if !saw_delta {
								assert!(!keyframe, "the first MediaData must be the keyless delta");
								saw_delta = true;
								first_keyframe.store(false, Ordering::SeqCst);
								held_after_delta.store(session.gates[&mid].held, Ordering::SeqCst);
							}
						}
					}
					_ = tokio::time::sleep(Duration::from_millis(20)) => {
						if phase.load(Ordering::SeqCst) == KEY && saw_delta {
							break;
						}
					}
				}
			}
			publisher.await.unwrap();
			let pli = pli_count.load(Ordering::SeqCst);
			let held = held_after_delta.load(Ordering::SeqCst);
			assert!(saw_delta, "no MediaData reached Session::handle_event");
			assert_eq!(held, 0, "the writer must accept the startup PLI, not hold it");
			assert!(pli >= 1, "the publisher socket saw no RTCP PLI");
			assert_eq!(
				session.gates[&mid].held, 0,
				"the later keyframe must not be a second held request"
			);
			assert!(
				!crate::keyframe::cause_names(session.gates[&mid].causes()).contains(&"startup"),
				"the keyframe clears the startup cause"
			);
			eprintln!(
				"startup-pli-wire pli_packets={pli} held_after_delta={held} first_keyframe={}",
				first_keyframe.load(Ordering::SeqCst)
			);
		}

		/// First usable video sample is a non-keyframe. The session path notes startup
		/// and attempts PLI. The following keyframe cancels that hold. This does not
		/// call `Gate::note`.
		#[tokio::test]
		async fn a_delta_before_the_first_keyframe_requests_startup_then_the_keyframe_cancels_it() {
			let (mut session, _track, mid) = open_line().await;

			let delta = media_sample(mid, false, 0);
			assert!(!delta.is_keyframe(), "the first sample is a delta");
			session.handle_event(Event::MediaData(delta)).unwrap();
			let names = crate::keyframe::cause_names(session.gates[&mid].causes());
			assert!(names.contains(&"startup"), "{names:?}");
			assert_eq!(
				session.gates[&mid].held, 1,
				"PLI was attempted; the test agent has no receiver, so the send is held"
			);
			assert!(
				session.gates[&mid].deadline().is_none(),
				"the held startup request disarms the period until a keyframe"
			);

			let key = media_sample(mid, true, 3_000);
			assert!(key.is_keyframe());
			session.handle_event(Event::MediaData(key)).unwrap();
			let after = crate::keyframe::cause_names(session.gates[&mid].causes());
			assert!(after.is_empty(), "the keyframe cancels the held startup request: {after:?}");
			assert!(
				session.gates[&mid].deadline().is_some(),
				"trial re-arms the period from the keyframe"
			);
			assert_eq!(session.gates[&mid].held, 1, "cancel does not send another PLI");

			let later = media_sample(mid, false, 6_000);
			session.handle_event(Event::MediaData(later)).unwrap();
			let stayed = crate::keyframe::cause_names(session.gates[&mid].causes());
			assert!(
				!stayed.contains(&"startup"),
				"a delta after the line has a keyframe is not startup: {stayed:?}"
			);
		}

		/// Production path: Annex-B `SPS_IPB` then `SPS_FIELD` through `codec::h264::Bridge`,
		/// then `join_sample` and this session's demand watcher. Not a browser, not SDP,
		/// and not the test-only `published` accessor.
		#[tokio::test]
		async fn a_field_sps_moves_the_join_watch_onto_the_new_track() {
			const SPS_IPB: &[u8] = &[
				0x67, 0x64, 0x00, 0x0a, 0xac, 0xe4, 0x10, 0x9b, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10, 0x00, 0x00,
				0x03, 0x03, 0x28, 0xf1, 0x22, 0x51, 0x20,
			];
			const SPS_FIELD: &[u8] = &[
				0x67, 0xf4, 0x00, 0x15, 0x91, 0x9d, 0x02, 0x82, 0x1f, 0x89, 0xc0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04,
				0x00, 0x00, 0x03, 0x00, 0xca, 0x7c, 0x50, 0xaa, 0x80,
			];
			const PPS: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];
			const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x21];

			let annex = |nals: &[&[u8]]| {
				let mut buf = Vec::new();
				for nal in nals {
					buf.extend_from_slice(&[0, 0, 0, 1]);
					buf.extend_from_slice(nal);
				}
				buf
			};

			let info = moq_net::broadcast::Info::new();
			let mut produced = info.produce();
			let catalog =
				moq_mux::catalog::Producer::new(&mut produced, moq_mux::catalog::Config::default()).unwrap();
			let bridge = codec::h264::Bridge::opening(produced, catalog.clone(), Some(1)).unwrap();
			let bridge = Arc::new(Mutex::new(bridge));

			struct H264Sink {
				bridge: Arc<Mutex<codec::h264::Bridge>>,
				mid: str0m::media::Mid,
			}
			impl MediaSink for H264Sink {
				fn on_track(
					&mut self,
					_: str0m::media::Mid,
					_: str0m::media::MediaKind,
					_: str0m::format::Codec,
					_: Option<(u32, u32)>,
				) -> Result<()> {
					Ok(())
				}
				fn on_frame(&mut self, _: str0m::media::Mid, frame: codec::Frame) -> Result<()> {
					codec::Bridge::push(&mut *self.bridge.lock().expect("bridge"), frame)
				}
				fn on_discontinuity(&mut self, _: str0m::media::Mid) -> Result<()> {
					Ok(())
				}
				fn abort(&mut self, _: moq_net::Error) {}
				fn finish(&mut self) -> Result<moq_net::broadcast::Producer> {
					unreachable!("the rendition watch does not finish")
				}
				fn demand(&mut self, _: str0m::media::Mid) -> Option<moq_net::track::Demand> {
					codec::Bridge::demand(&*self.bridge.lock().expect("bridge"))
				}
				fn join_samples(&mut self) -> Vec<(str0m::media::Mid, Option<u64>, Option<u64>)> {
					let sample = codec::Bridge::join_sample(&*self.bridge.lock().expect("bridge"));
					sample
						.map(|(wanted, largest)| (self.mid, wanted, largest))
						.into_iter()
						.collect()
				}
			}

			let now = Instant::now().into_std();
			let mut offerer = rtc_config().unwrap().build(now);
			let mut api = offerer.sdp_api();
			let mid = api.add_media(
				str0m::media::MediaKind::Video,
				str0m::media::Direction::SendOnly,
				None,
				None,
				None,
			);
			let (offer, _) = api.apply().unwrap();
			let mut rtc = rtc_config().unwrap().build(now);
			rtc.sdp_api().accept_offer(offer).unwrap();
			let mut session = Session::ingest(
				rtc,
				bind_udp().await.unwrap(),
				Box::new(H264Sink {
					bridge: bridge.clone(),
					mid,
				}),
			)
				.unwrap()
				.with_keyframes(crate::keyframe::Keyframes::trial());
			session.handle_media(mid).unwrap();
			session.agent = crate::ice::Agent::new(rtc_config().unwrap().build(now), bind_udp().await.unwrap()).unwrap();

			let push = |session: &mut Session, keyframe: bool, ticks: u64, payload: Vec<u8>| {
				let mut event = media_sample(mid, keyframe, ticks);
				event.data = Arc::from(payload);
				session.handle_event(Event::MediaData(event)).unwrap();
			};
			push(&mut session, true, 0, annex(&[SPS_IPB, PPS, IDR]));
			let opening = catalog.snapshot().video.renditions.keys().next().unwrap().clone();
			let (wanted, largest) = codec::Bridge::join_sample(&*bridge.lock().expect("bridge")).unwrap();
			assert!(largest.is_some(), "opening group {wanted:?} {largest:?}");
			let opening_track = bridge.lock().expect("bridge").published().1.clone();

			push(&mut session, true, 9_000, annex(&[SPS_FIELD, PPS, IDR]));
			let minted = catalog
				.snapshot()
				.video
				.renditions
				.keys()
				.next()
				.unwrap()
				.clone();
			assert_ne!(minted, opening);
			let (wanted, largest) = codec::Bridge::join_sample(&*bridge.lock().expect("bridge")).unwrap();
			assert!(largest.is_some(), "minted group is the sample join_sample reports");
			let _ = (wanted, largest);
			drive(&mut session).await;
			assert_eq!(session.gates[&mid].held, 0, "the new rendition's first sample is the baseline");

			let _old = opening_track.subscribe(None);
			tokio::task::yield_now().await;
			drive(&mut session).await;
			assert_eq!(
				session.gates[&mid].held, 0,
				"demand on the opening track does not request a join"
			);

			let mut delta = vec![0x61, 0xe0];
			delta.extend(std::iter::repeat(0u8).take(512));
			push(&mut session, false, 18_000, annex(&[&delta, &[0x09, 0x10]]));
			// Producer::subscribe joins the live edge. A broadcast consumer's pending
			// subscribe does not, so this uses the importer's current producer.
			let minted_track = bridge.lock().expect("bridge").published().1.clone();
			let _probe = minted_track.subscribe(None);
			tokio::task::yield_now().await;
			drive(&mut session).await;
			let (wanted, largest) = codec::Bridge::join_sample(&*bridge.lock().expect("bridge")).unwrap();
			assert_eq!(
				session.gates[&mid].held, 1,
				"one over-ratio join on {minted} wanted {wanted:?} largest {largest:?}"
			);
			assert!(crate::keyframe::cause_names(session.gates[&mid].causes()).contains(&"join"));
			drive(&mut session).await;
			assert_eq!(session.gates[&mid].held, 1, "the same join does not fire again");
		}

		fn media_sample(mid: str0m::media::Mid, keyframe: bool, ticks: u64) -> str0m::media::MediaData {
			use str0m::format::{Codec, CodecExtra, CodecSpec, PayloadParams, Vp8CodecExtra};
			use str0m::media::{ExtensionValues, MediaTime, Pt};
			use str0m::rtp::SeqNo;

			let seq = SeqNo::from(1u64);
			str0m::media::MediaData {
				mid,
				pt: Pt::from(96u8),
				rid: None,
				params: PayloadParams::new(
					Pt::from(96u8),
					None,
					CodecSpec {
						codec: Codec::Vp8,
						clock_rate: str0m::media::Frequency::NINETY_KHZ,
						channels: None,
						format: Default::default(),
					},
				),
				time: MediaTime::from_90khz(ticks),
				network_time: std::time::Instant::now(),
				seq_range: seq..=seq,
				contiguous: true,
				data: Arc::from(&b"delta-or-key"[..]),
				ext_vals: ExtensionValues::default(),
				codec_extra: CodecExtra::Vp8(Vp8CodecExtra {
					discardable: false,
					sync: keyframe,
					layer_index: 0,
					picture_id: None,
					tl0_picture_id: None,
					is_keyframe: keyframe,
				}),
				last_sender_info: None,
				audio_start_of_talk_spurt: false,
			}
		}

		#[tokio::test]
		async fn dropping_the_session_ends_the_watcher_while_the_producer_lives() {
			let (session, track, _) = open_line().await;
			tokio::task::yield_now().await;
			let weak = session.demand_tx.downgrade();
			drop(session);
			tokio::task::yield_now().await;
			assert!(
				weak.upgrade().is_none(),
				"the watcher stops when the session drops the channel"
			);
			let track = track.lock().unwrap();
			assert!(track.demand().wanted().is_none() || track.largest().is_none());
			let _still_alive = track.clone();
		}

		fn write_vp8(rtc: &mut Rtc, mid: str0m::media::Mid, ticks: u64, keyframe: bool) -> bool {
			use str0m::format::Codec;
			use str0m::media::MediaTime;
			let Some(params) = rtc
				.codec_config()
				.params()
				.iter()
				.copied()
				.find(|params| params.spec().codec == Codec::Vp8)
			else {
				return false;
			};
			let Some(writer) = rtc.writer(mid) else {
				return false;
			};
			let Some(pt) = writer.match_params(params) else {
				return false;
			};
			let tag = if keyframe { 0x00 } else { 0x01 };
			writer
				.write(
					pt,
					std::time::Instant::now(),
					MediaTime::from_90khz(ticks),
					&[tag, 0x11, 0x22][..],
				)
				.is_ok()
		}

		/// RTCP PLI is payload type 206, FMT 1. A compound packet may carry it after a report.
		fn packet_has_pli(buf: &[u8]) -> bool {
			let mut index = 0;
			while index + 4 <= buf.len() {
				let version = buf[index] >> 6;
				let fmt = buf[index] & 0x1f;
				let pt = buf[index + 1];
				let words = u16::from_be_bytes([buf[index + 2], buf[index + 3]]) as usize + 1;
				let len = words.saturating_mul(4);
				if version != 2 || len < 4 || index + len > buf.len() {
					return false;
				}
				if pt == 206 && fmt == 1 {
					return true;
				}
				// RTP uses the same version bit and a payload type below the RTCP range.
				if pt < 192 {
					return false;
				}
				index += len;
			}
			false
		}
	}

	fn sender_info(ssrc: u32, ntp_time: SystemTime, rtp_us: u64) -> SenderInfo {
		SenderInfo {
			ssrc: Ssrc::from(ssrc),
			ntp_time,
			rtp_time: str0m::media::MediaTime::from_micros(rtp_us),
			sender_packet_count: 0,
			sender_octet_count: 0,
		}
	}
}
