//! WebRTC for MoQ: a WHIP/WHEP gateway.
//!
//! The gateway bridges WHIP (RFC 9725) and WHEP between WebRTC peers and
//! Modified by the Mjolnir contributors for World Tree Network Foundation in 2026.
//! The ingest keyframe gate is opt-in on `whip::Request`. Upstream:
//! rs/moq-webrtc/src/lib.rs at 4a6f522483168ace392718d68b58a402533c897d.
//!
//! [`moq_net`] broadcasts. The crate is split along two orthogonal axes
//! so all four combinations can land independently:
//!
//! | | RTP-in (ingest into MoQ) | RTP-out (egress from MoQ) |
//! |---|---|---|
//! | HTTP server | [`Server::publish_router`] (WHIP server) | [`Server::subscribe_router`] (WHEP server) |
//! | HTTP client | [`Client::pull`] (WHEP client) | [`Client::publish`] (WHIP client) |
//!
//! The two HTTP-client paths and the two HTTP-server paths share a single
//! internal session driver and the same per-codec adapters; the per-direction
//! split lives in the (crate-private) ingest and egress sources.
//!
//! ## Embedding
//!
//! Build a [`Server`] and pass your own origin handles when merging
//! [`Server::publish_router`] / [`Server::subscribe_router`] into your own axum
//! app, or dial out with [`Client`]. A command-line interface is provided by the
//! `moq-cli` binary, on top of this library.
//!
//! The bundled routers are unauthenticated: they derive the broadcast name from
//! the request path. To own the HTTP route and authorize requests yourself
//! (resolving the broadcast name from a verified token), skip the routers and
//! call [`whip::accept`] (ingest) / [`whep::accept`] (egress) from your own
//! handler. Return the [`Response::answer`] in your HTTP response, then run
//! [`Response::run`] to drive the media session for its lifetime. The routers and
//! the `axum` re-export sit behind the default `server` feature, so such an
//! embedder can drop them with `default-features = false`.
//!
//! ## Runtime
//!
//! The crate is a tokio edge, built on `moq-tokio`, axum, and tokio sockets. The bundled
//! routers spawn session drivers on the current tokio runtime; `accept` callers run
//! [`Response::run`] themselves.
//!
//! ## Bitstream gotcha
//!
//! The WebRTC ↔ MoQ shape conversion for H.264 and H.265 is handled by
//! `moq-mux` importers: str0m hands us Annex-B (start-code NALs with inline
//! parameter sets) and that's exactly what the importers want. AV1 uses the
//! shared OBU splitter/importer. Opus, VP8, and VP9 pass through.

#![warn(missing_docs)]

pub mod client;
mod rate;
pub mod server;

// Implementation detail modules: these carry the WebRTC/str0m plumbing (str0m
// `Rtc`, `Mid`/`Pt`, tokio channels, raw packet buffers) and are deliberately
// crate-private, so the public surface stays `Client`, `Server`,
// `whip`/`whep::accept`, and `Response`.
mod codec;
mod egress;
mod error;
mod ice;
mod ingest;
mod keyframe;
mod sdp;
mod session;

pub use client::Client;
pub use error::*;
pub use keyframe::Keyframes;
#[cfg(feature = "kf-selftest")]
pub use keyframe::{Cause, Gate, JoinWatch, Send, cause_names, log_gate, log_viewer_pli};
pub use server::{Response, Server, whep, whip};

#[cfg(all(test, feature = "server"))]
mod tests {
	use std::time::Duration;

	/// The next route and whether it is active.
	async fn next_update(announced: &mut moq_net::announce::Consumer) -> Option<(moq_net::announce::Announce, bool)> {
		loop {
			return match announced.next().await? {
				moq_net::announce::Event::Present(route) => Some((route, true)),
				moq_net::announce::Event::Absent(route) | moq_net::announce::Event::Offline(route) => {
					Some((route, false))
				}
				moq_net::announce::Event::Available(_) | moq_net::announce::Event::Unavailable(_) => continue,
			};
		}
	}

	use axum::Router;
	use bytes::Bytes;

	use crate::codec::{Bridge, Frame, Track};
	use crate::{Client, Server, client, server};

	const TIMEOUT: Duration = Duration::from_secs(10);
	const OPUS_PACKET: &[u8] = &[0xfc, 0xff, 0xfe];
	const OLD_PACKET: &[u8] = &[0xfc, 0x01, 0x02];
	const NEW_PACKET: &[u8] = &[0xfc, 0x99, 0x99];

	/// Serve `app` on a loopback port.
	async fn serve(app: Router) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
			.await
			.expect("bind HTTP listener");
		let address = listener.local_addr().expect("HTTP listener address");
		let http = tokio::spawn(async move { axum::serve(listener, app).await.expect("serve HTTP") });
		(address, http)
	}

	/// Subscribe to the first Opus rendition in `broadcast`'s catalog.
	async fn opus_output(broadcast: &moq_net::broadcast::Consumer) -> Track {
		let catalog_track = broadcast
			.track(hang::Catalog::DEFAULT_NAME)
			.expect("output catalog track");
		let mut catalogs = moq_mux::catalog::hang::Consumer::<()>::new(catalog_track);
		let catalog = kio::clock::timeout(TIMEOUT, catalogs.next())
			.await
			.expect("output catalog timed out")
			.expect("read output catalog")
			.expect("output catalog ended");
		let (track_name, config) = catalog.audio.renditions.iter().next().expect("output Opus rendition");
		let track = broadcast
			.track(track_name)
			.expect("output Opus track")
			.subscribe(None)
			.await
			.expect("subscribe to output Opus track");
		Track::opus(track, config).expect("output Opus container")
	}

	async fn next_payload(track: &mut Track) -> Vec<u8> {
		let frame = kio::clock::timeout(TIMEOUT, track.next())
			.await
			.expect("output Opus packet timed out")
			.expect("read output Opus packet")
			.expect("output Opus track ended");
		frame.payload.to_vec()
	}

	fn push(bridge: &mut dyn Bridge, timestamp_us: u64, payload: &'static [u8]) {
		bridge
			.push(Frame {
				timestamp_us,
				payload: Bytes::from_static(payload),
			})
			.expect("publish source packet");
	}

	/// An Opus instance of `source`: its route, its bridge, and its catalog, kept so the test
	/// can kill the instance.
	type Opus = (moq_net::origin::Route, Box<dyn Bridge>, moq_mux::catalog::Producer);

	/// Publish an Opus instance of `source` under `instance`.
	fn publish_opus(origin: &moq_net::origin::Producer, instance: moq_net::Instance) -> Opus {
		let route = origin
			.route(
				"source",
				moq_net::origin::RouteOptions::default().with_instance(instance, 0),
			)
			.expect("publish source broadcast");
		let catalog =
			moq_mux::catalog::Producer::new(&mut route.broadcast().clone(), moq_mux::catalog::Config::default())
				.expect("create source catalog");
		let bridge = crate::codec::opus::Bridge::new(route.broadcast().clone(), catalog.clone(), 48_000, 2)
			.expect("create Opus bridge");
		(route, Box::new(bridge), catalog)
	}

	/// Publish a replacement instance of `source`, returning once the origin serves it.
	async fn take_over(origin: &moq_net::origin::Producer) -> Opus {
		let instance = moq_net::Instance::random();
		let mut instances = origin.consume().follow("source", instance.clone()).unwrap();
		let (route, mut new, catalog) = publish_opus(origin, instance);
		push(&mut *new, 20_000, NEW_PACKET);
		let started = kio::clock::timeout(TIMEOUT, instances.available())
			.await
			.expect("the replacement never took over")
			.unwrap();
		assert!(started.is_some());
		(route, new, catalog)
	}

	/// Kill an instance the way a dropped publisher session does.
	fn kill((route, bridge, catalog): Opus) {
		let err = moq_net::Error::Transport("connection lost".into());
		bridge.abort(err.clone());
		catalog.abort(err);
		drop(route);
	}

	/// A WHEP viewer stays on the instance its session resolved: a publisher taking over the
	/// path never reaches it, so the session never resets its timestamps or codec state, and it
	/// fails once that instance's route dies.
	#[tokio::test]
	async fn a_whep_viewer_stays_on_its_instance_until_the_route_dies() {
		let origin = moq_tokio::origin::spawn();
		let (old_route, mut old, old_catalog) = publish_opus(&origin, moq_net::Instance::random());
		push(&mut *old, 20_000, OPUS_PACKET);

		let server = Server::bind("127.0.0.1:0".parse().unwrap(), server::Config::default())
			.await
			.unwrap();
		let whep_origin = origin.consume();
		let (sessions_tx, mut sessions) = tokio::sync::mpsc::channel(1);
		let app = Router::new().route(
			"/whep/source",
			axum::routing::post(move |offer: String| {
				let server = server.clone();
				let origin = whep_origin.clone();
				let sessions = sessions_tx.clone();
				async move {
					let response = server::whep::accept(
						&server,
						server::whep::Request::new(&origin, moq_net::Path::from_static("source"), &offer),
					)
					.await
					.unwrap();
					let answer = response.answer.clone();
					sessions.send(tokio::spawn(response.run())).await.unwrap();
					answer
				}
			}),
		);
		let (address, http) = serve(app).await;

		let output_origin = moq_tokio::origin::spawn();
		let output = output_origin
			.route("output", moq_net::origin::RouteOptions::hidden())
			.expect("create output broadcast");
		let output_consumer = output.broadcast().consume();
		let client = Client::new(client::Config::default()).unwrap();
		let url = format!("http://{address}/whep/source").parse().expect("WHEP URL");
		let mut fill = output.broadcast().clone();
		let catalog = moq_mux::catalog::Producer::new(&mut fill, Default::default()).unwrap();
		let viewer = tokio::spawn(async move { client.pull(url, &fill, &catalog).await });
		let session = kio::clock::timeout(TIMEOUT, sessions.recv())
			.await
			.expect("WHEP negotiation timed out")
			.unwrap();
		let mut played = opus_output(&output_consumer).await;
		assert_eq!(next_payload(&mut played).await, OPUS_PACKET);

		let _new = take_over(&origin).await;
		push(&mut *old, 40_000, OLD_PACKET);
		assert_eq!(
			next_payload(&mut played).await,
			OLD_PACKET,
			"the viewer left its instance"
		);

		kill((old_route, old, old_catalog));
		let ended = kio::clock::timeout(TIMEOUT, session)
			.await
			.expect("the session outlived its route")
			.unwrap();
		assert!(ended.is_err(), "the session ended cleanly");
		viewer.abort();
		http.abort();
	}

	/// A WHIP push stays on the instance it resolved the same way, and
	/// [`Client::publish`] fails once that instance's route dies.
	#[tokio::test]
	async fn a_whip_push_stays_on_its_instance_until_the_route_dies() {
		let origin = moq_tokio::origin::spawn();
		let (old_route, mut old, old_catalog) = publish_opus(&origin, moq_net::Instance::random());
		push(&mut *old, 20_000, OPUS_PACKET);

		let server = Server::bind("127.0.0.1:0".parse().unwrap(), server::Config::default())
			.await
			.unwrap();
		let ingest_origin = moq_tokio::origin::spawn();
		let whip_origin = ingest_origin.clone();
		let app = Router::new().route(
			"/whip/ingested",
			axum::routing::post(move |offer: String| {
				let server = server.clone();
				let origin = whip_origin.clone();
				async move {
					let response = server::whip::accept(
						&server,
						server::whip::Request::new(&origin, moq_net::Path::from_static("ingested"), &offer),
					)
					.await
					.unwrap();
					let answer = response.answer.clone();
					tokio::spawn(response.run());
					answer
				}
			}),
		);
		let (address, http) = serve(app).await;

		let client = Client::new(client::Config::default()).unwrap();
		let url = format!("http://{address}/whip/ingested").parse().expect("WHIP URL");
		let source = origin.consume();
		let broadcast = source.request("source", None).await.unwrap();
		let source = moq_mux::Source::new(source, broadcast);
		let pushed = tokio::spawn(async move { client.publish(url, source).await });
		let ingested = ingest_origin.consume();
		let ingested = ingested
			.follow("ingested", None)
			.unwrap()
			.available()
			.await
			.unwrap()
			.unwrap();
		let mut played = opus_output(&ingested).await;
		assert_eq!(next_payload(&mut played).await, OPUS_PACKET);

		let _new = take_over(&origin).await;
		push(&mut *old, 40_000, OLD_PACKET);
		assert_eq!(
			next_payload(&mut played).await,
			OLD_PACKET,
			"the push left its instance"
		);

		kill((old_route, old, old_catalog));
		let pushed = kio::clock::timeout(TIMEOUT, pushed)
			.await
			.expect("the push outlived its route")
			.unwrap();
		assert!(pushed.is_err(), "the push ended cleanly");
		http.abort();
	}

	/// Serve WHIP at `/whip/ingested` under `rate`, sending each session's task out.
	async fn serve_capped_whip(
		rate: moq_net::bandwidth::Limit,
	) -> (
		std::net::SocketAddr,
		tokio::task::JoinHandle<()>,
		tokio::sync::mpsc::Receiver<tokio::task::JoinHandle<crate::Result<()>>>,
	) {
		let server = Server::bind("127.0.0.1:0".parse().unwrap(), server::Config::default())
			.await
			.unwrap();
		let origin = moq_tokio::origin::spawn();
		let (sessions_tx, sessions) = tokio::sync::mpsc::channel(1);
		let app = Router::new().route(
			"/whip/ingested",
			axum::routing::post(move |offer: String| {
				let (server, origin, rate, sessions) =
					(server.clone(), origin.clone(), rate.clone(), sessions_tx.clone());
				async move {
					let mut request =
						server::whip::Request::new(&origin, moq_net::Path::from_static("ingested"), &offer);
					request.ingest.rate = Some(rate);
					let response = server::whip::accept(&server, request).await.unwrap();
					let answer = response.answer.clone();
					sessions.send(tokio::spawn(response.run())).await.unwrap();
					answer
				}
			}),
		);
		let (address, http) = serve(app).await;
		(address, http, sessions)
	}

	/// Push the `source` broadcast in `origin` to the WHIP server at `address`.
	async fn push_whip(
		origin: &moq_net::origin::Producer,
		address: std::net::SocketAddr,
	) -> tokio::task::JoinHandle<crate::Result<()>> {
		let client = Client::new(client::Config::default()).unwrap();
		let url = format!("http://{address}/whip/ingested").parse().expect("WHIP URL");
		let source = origin.consume();
		let broadcast = source.request("source", None).await.unwrap();
		let source = moq_mux::Source::new(source, broadcast);
		tokio::spawn(async move { client.publish(url, source).await })
	}

	/// A capped WHIP session sends its publisher REMB at nine tenths of the cap, follows a
	/// live update at once, lifts the ceiling with the cap, and leaves a publisher under the
	/// cap running.
	#[tokio::test]
	#[tracing_test::traced_test]
	async fn a_capped_whip_publisher_is_steered_by_remb() {
		/// Wait for the logs to contain `line`: the REMB is only visible in the client's.
		async fn logged(line: &str) {
			kio::clock::timeout(TIMEOUT, async {
				while !logs_contain(line) {
					kio::clock::sleep(Duration::from_millis(20)).await;
				}
			})
			.await
			.unwrap_or_else(|_| panic!("never logged {line}"));
		}

		let origin = moq_tokio::origin::spawn();
		let broadcast = origin
			.route("source", moq_net::origin::RouteOptions::default())
			.unwrap();
		let catalog =
			moq_mux::catalog::Producer::new(&mut broadcast.broadcast().clone(), moq_mux::catalog::Config::default())
				.unwrap();
		let mut vp8 = crate::codec::vp8::Bridge::new(broadcast.broadcast().clone(), catalog).unwrap();
		// A VP8 keyframe header for 320x240.
		push(
			&mut vp8,
			0,
			&[0x10, 0x00, 0x00, 0x9d, 0x01, 0x2a, 0x40, 0x01, 0xf0, 0x00],
		);

		let rate = moq_net::bandwidth::Limit::new(moq_net::bandwidth::Cap::new(moq_net::bandwidth::Rate::from_mbps(2)));
		let (address, http, mut sessions) = serve_capped_whip(rate.clone()).await;
		let pushed = push_whip(&origin, address).await;
		let session = kio::clock::timeout(TIMEOUT, sessions.recv()).await.unwrap().unwrap();

		logged("bps=1800000").await;
		rate.set(moq_net::bandwidth::Cap::new(moq_net::bandwidth::Rate::from_mbps(1)));
		logged("bps=900000").await;
		// Lifting the cap lifts the publisher's ceiling rather than leaving the last one.
		rate.set(None);
		logged(&format!("bps={}", str0m::bwe::Bitrate::MAX.as_u64())).await;
		assert!(!session.is_finished(), "a publisher under the cap was closed");
		assert!(!pushed.is_finished(), "a publisher under the cap stopped");
		session.abort();
		pushed.abort();
		http.abort();
	}

	/// A publisher that ignores the steering, sending media past the cap plus its burst, is
	/// closed with the typed error.
	#[tokio::test]
	async fn a_whip_publisher_past_its_cap_plus_burst_is_closed() {
		let origin = moq_tokio::origin::spawn();
		let (_route, mut opus, _catalog) = publish_opus(&origin, moq_net::Instance::random());
		// 8 kbps with a tenth of a second of burst allows 100 bytes up front.
		let cap =
			moq_net::bandwidth::Cap::new(moq_net::bandwidth::Rate::from_kbps(8)).with_burst(Duration::from_millis(100));
		let (address, http, mut sessions) = serve_capped_whip(moq_net::bandwidth::Limit::new(cap)).await;
		push(&mut *opus, 20_000, &[0xfc; 1000]);
		let pushed = push_whip(&origin, address).await;

		let session = kio::clock::timeout(TIMEOUT, sessions.recv()).await.unwrap().unwrap();
		let ended = kio::clock::timeout(TIMEOUT, session)
			.await
			.expect("the publisher past its cap stayed open")
			.unwrap();
		assert!(
			matches!(ended, Err(crate::Error::RateLimited { cap }) if cap == moq_net::bandwidth::Rate::from_kbps(8)),
			"{ended:?}"
		);
		pushed.abort();
		http.abort();
	}

	#[tokio::test]
	#[tracing_test::traced_test]
	async fn whip_and_whep_round_trip_opus() {
		let source_origin = moq_tokio::origin::spawn();
		let source_consumer = source_origin.consume();
		let mut announcements = source_consumer.announced();
		let source = source_origin
			.route("source", moq_net::origin::RouteOptions::default())
			.expect("create source broadcast");
		let catalog =
			moq_mux::catalog::Producer::new(&mut source.broadcast().clone(), moq_mux::catalog::Config::default())
				.expect("create source catalog");
		let mut opus = crate::codec::opus::Bridge::new(source.broadcast().clone(), catalog, 48_000, 2)
			.expect("create Opus bridge");
		Bridge::push(
			&mut opus,
			Frame {
				timestamp_us: 20_000,
				payload: Bytes::from_static(OPUS_PACKET),
			},
		)
		.expect("publish source packet");
		let (announcement, announcement_active) = kio::clock::timeout(TIMEOUT, next_update(&mut announcements))
			.await
			.expect("source announcement timed out")
			.expect("source origin closed");
		assert_eq!(announcement.prefix.as_str(), "source");
		assert!(announcement_active, "source was unannounced");
		drop(announcements);

		let server_origin = moq_tokio::origin::spawn();
		let server = Server::bind("127.0.0.1:0".parse().unwrap(), server::Config::default())
			.await
			.unwrap();
		let (sources_tx, mut sources_rx) = tokio::sync::mpsc::channel(2);
		let whip_server = server.clone();
		let whip_origin = server_origin.clone();
		let whip_sources = sources_tx.clone();
		let whep_server = server.clone();
		let whep_origin = server_origin.consume();
		let app = Router::new()
			.route(
				"/whip/ingested",
				axum::routing::post(move |offer: String| {
					let server = whip_server.clone();
					let origin = whip_origin.clone();
					let sources = whip_sources.clone();
					async move {
						let response = server::whip::accept(
							&server,
							server::whip::Request::new(&origin, moq_net::Path::from_static("ingested"), &offer),
						)
						.await
						.unwrap();
						let answer = response.answer.clone();
						let id = response.resource_id.clone();
						let task = tokio::spawn(response.run());
						sources.send((id, task)).await.unwrap();
						answer
					}
				}),
			)
			.route(
				"/whep/ingested",
				axum::routing::post(move |offer: String| {
					let server = whep_server.clone();
					let origin = whep_origin.clone();
					let sources = sources_tx.clone();
					async move {
						let response = server::whep::accept(
							&server,
							server::whep::Request::new(&origin, moq_net::Path::from_static("ingested"), &offer),
						)
						.await
						.unwrap();
						let answer = response.answer.clone();
						let id = response.resource_id.clone();
						let task = tokio::spawn(response.run());
						sources.send((id, task)).await.unwrap();
						answer
					}
				}),
			);
		let (address, http) = serve(app).await;

		let client = Client::new(client::Config::default()).unwrap();
		// Credentials in the dialed URLs must never reach the client's connect logs.
		let whip = format!("http://user:pass@{address}/whip/ingested?jwt=canary-7f3e")
			.parse()
			.expect("WHIP URL");
		// Each client call resolves once its session ends, so the test drives them aside.
		let whip_client = tokio::spawn({
			let client = client.clone();
			async move {
				let broadcast = source_consumer.request("source", None).await?;
				client
					.publish(whip, moq_mux::Source::new(source_consumer, broadcast))
					.await
			}
		});
		let (whip_id, whip_task) = kio::clock::timeout(TIMEOUT, sources_rx.recv())
			.await
			.expect("WHIP negotiation timed out")
			.unwrap();

		let output_origin = moq_tokio::origin::spawn();
		let output = output_origin
			.route("output", moq_net::origin::RouteOptions::hidden())
			.expect("create output broadcast");
		let output_consumer = output.broadcast().consume();
		let whep = format!("http://user:pass@{address}/whep/ingested?jwt=canary-7f3e")
			.parse()
			.expect("WHEP URL");
		let mut fill = output.broadcast().clone();
		let catalog = moq_mux::catalog::Producer::new(&mut fill, Default::default()).unwrap();
		let whep_client = tokio::spawn(async move { client.pull(whep, &fill, &catalog).await });
		let (whep_id, whep_task) = kio::clock::timeout(TIMEOUT, sources_rx.recv())
			.await
			.expect("WHEP negotiation timed out")
			.unwrap();

		let mut opus = opus_output(&output_consumer).await;
		assert_eq!(next_payload(&mut opus).await, OPUS_PACKET);

		assert!(logs_contain("whip client connected"));
		assert!(logs_contain("whep client connected"));
		for secret in ["jwt", "canary-7f3e", "user:pass"] {
			assert!(!logs_contain(secret), "client logs leaked {secret}");
		}
		assert!(server.terminate(&whep_id));
		assert!(server.terminate(&whip_id));
		kio::clock::timeout(TIMEOUT, whep_task).await.unwrap().unwrap().unwrap();
		// The DELETE ended the ingest cleanly, so it serves the finished broadcast for the
		// linger; dropping the session, as an interrupt does, ends that at once.
		let ingested = server_origin.consume().request("ingested", None).await.unwrap();
		assert!(!ingested.is_closed(), "the finished ingest lingers");
		whip_task.abort();
		let stopped = kio::clock::timeout(TIMEOUT, whip_task).await.unwrap();
		assert!(stopped.unwrap_err().is_cancelled());
		assert!(ingested.is_closed(), "the interrupt closes the finished ingest");
		assert!(!server.terminate(&whip_id));
		assert!(!server.terminate(&whep_id));
		whip_client.abort();
		whep_client.abort();
		http.abort();
		http.await.unwrap_err();
	}

	/// WHIP HTTP offer, str0m RTP, and `whip::accept` with [`crate::keyframe::Keyframes::trial`]
	/// into an in-process origin (the relay's publish path). `SPS_FIELD` is pushed on the
	/// source after the opening group. The ingest catalog must mint a new avc3 track, and a
	/// fixed-range read of that group must not be a join.
	///
	/// A fixed-range read is not a live join. `subscribe(None).await` on the origin only
	/// queues the serving copy. [`moq_net`]'s `TrackState::join` runs when that copy is
	/// polled (`Reader::poll_ready` → `Cursor::new`), which `Producer::subscribe` does
	/// inline and this origin path does not. The positive control is a later live
	/// subscribe whose group is then read. Not a browser. `Bridge::published` is not the
	/// read. If `SPS_FIELD` does not mint, the same line retries `SPS_EXTENDED_SAR`.
	#[tokio::test]
	#[tracing_test::traced_test]
	async fn a_whip_sps_identity_mints_and_the_later_probe_joins_once() {
		const SPS_IPB: &[u8] = &[
			0x67, 0x64, 0x00, 0x0a, 0xac, 0xe4, 0x10, 0x9b, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10, 0x00, 0x00,
			0x03, 0x03, 0x28, 0xf1, 0x22, 0x51, 0x20,
		];
		const SPS_FIELD: &[u8] = &[
			0x67, 0xf4, 0x00, 0x15, 0x91, 0x9d, 0x02, 0x82, 0x1f, 0x89, 0xc0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04,
			0x00, 0x00, 0x03, 0x00, 0xca, 0x7c, 0x50, 0xaa, 0x80,
		];
		/// Same profile `0x64` and level `0x0a` as `SPS_IPB`. Display aspect is 7:5 / 28:15.
		const SPS_EXTENDED_SAR: &[u8] = &[
			0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x44, 0x7b, 0xff, 0x00, 0x07, 0x00, 0x05, 0x10, 0x00, 0x00, 0x03,
			0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0x28, 0xf1, 0x22, 0x59, 0x60,
		];
		const PPS: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];
		const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x21];

		let annex = |nals: &[&[u8]]| {
			let mut buf = Vec::new();
			for nal in nals {
				buf.extend_from_slice(&[0, 0, 0, 1]);
				buf.extend_from_slice(nal);
			}
			Bytes::from(buf)
		};
		let push_at = |bridge: &mut crate::codec::h264::Bridge, timestamp_us: u64, payload: Bytes| {
			Bridge::push(bridge, Frame { timestamp_us, payload }).expect("publish source frame");
		};

		let source_origin = moq_tokio::origin::spawn();
		let route = source_origin
			.route("source", moq_net::origin::RouteOptions::default())
			.expect("source broadcast");
		let catalog = moq_mux::catalog::Producer::new(
			&mut route.broadcast().clone(),
			moq_mux::catalog::Config::default(),
		)
		.expect("source catalog");
		let mut bridge =
			crate::codec::h264::Bridge::new(route.broadcast().clone(), catalog).expect("source H.264 bridge");
		push_at(&mut bridge, 0, annex(&[SPS_IPB, PPS, IDR]));

		let server = Server::bind("127.0.0.1:0".parse().unwrap(), server::Config::default())
			.await
			.unwrap();
		let ingest_origin = moq_tokio::origin::spawn();
		let whip_origin = ingest_origin.clone();
		let whip_server = server.clone();
		let app = Router::new().route(
			"/whip/ingested",
			axum::routing::post(move |offer: String| {
				let server = whip_server.clone();
				let origin = whip_origin.clone();
				async move {
					let mut request =
						server::whip::Request::new(&origin, moq_net::Path::from_static("ingested"), &offer);
					request.keyframes = crate::keyframe::Keyframes::trial();
					let response = server::whip::accept(&server, request).await.unwrap();
					let answer = response.answer.clone();
					tokio::spawn(response.run());
					answer
				}
			}),
		);
		let (address, http) = serve(app).await;

		let client = Client::new(client::Config::default()).unwrap();
		let url = format!("http://{address}/whip/ingested").parse().expect("WHIP URL");
		let source_consumer = source_origin.consume();
		let pushed = tokio::spawn(async move {
			let broadcast = source_consumer.request("source", None).await?;
			client
				.publish(url, moq_mux::Source::new(source_consumer, broadcast))
				.await
		});

		let ingested = ingest_origin.consume();
		let ingested = kio::clock::timeout(
			TIMEOUT,
			ingested.follow("ingested", None).unwrap().available(),
		)
		.await
		.expect("ingest announce timed out")
		.unwrap()
		.unwrap();
		let mut catalogs = moq_mux::catalog::hang::Consumer::<()>::new(
			ingested
				.track(hang::Catalog::DEFAULT_NAME)
				.expect("ingest catalog track"),
		);

		let video = |catalog: &hang::catalog::Catalog<()>| {
			catalog
				.video
				.renditions
				.keys()
				.cloned()
				.collect::<Vec<_>>()
		};
		let opening = kio::clock::timeout(TIMEOUT, async {
			loop {
				let catalog = catalogs.next().await.expect("catalog").expect("catalog ended");
				let names = video(&catalog);
				eprintln!("whip-sps catalog-open {names:?}");
				if let Some(name) = names.into_iter().next() {
					return name;
				}
			}
		})
		.await
		.expect("ingest catalog never listed a video rendition");
		assert!(
			join_gate_lines() == 0,
			"opening group induced a join: {}",
			gate_text()
		);

		let mut stimulus = "SPS_FIELD";
		let mut sps = SPS_FIELD;
		push_at(&mut bridge, 90_000, annex(&[sps, PPS, IDR]));
		let mut minted = None;
		let _ = kio::clock::timeout(Duration::from_secs(3), async {
			loop {
				let catalog = catalogs.next().await.expect("catalog").expect("catalog ended");
				let names = video(&catalog);
				eprintln!("whip-sps catalog-field {names:?}");
				if let Some(name) = names.into_iter().find(|name| name != &opening) {
					minted = Some(name);
					return;
				}
			}
		})
		.await;
		if minted.is_none() {
			eprintln!(
				"whip-sps boundary SPS_FIELD profile 0xf4 did not mint past {opening}; retry SPS_EXTENDED_SAR profile 0x64 level 0x0a"
			);
			stimulus = "SPS_EXTENDED_SAR";
			sps = SPS_EXTENDED_SAR;
			push_at(&mut bridge, 180_000, annex(&[sps, PPS, IDR]));
			let found = kio::clock::timeout(TIMEOUT, async {
				loop {
					let catalog = catalogs.next().await.expect("catalog").expect("catalog ended");
					let names = video(&catalog);
					eprintln!("whip-sps catalog-sar {names:?}");
					if let Some(name) = names.into_iter().find(|name| name != &opening) {
						return name;
					}
				}
			})
			.await;
			minted = Some(found.unwrap_or_else(|_| {
				panic!(
					"neither SPS_FIELD nor SPS_EXTENDED_SAR minted a track past {opening}\n{}",
					gate_text()
				)
			}));
		}
		let minted = minted.unwrap();
		eprintln!("whip-sps stimulus {stimulus} minted {minted}");

		// A closed time range is not a live join. It still reads the group that is already written.
		let quiet = moq_net::track::Subscription::default().with_ranges([moq_net::track::Range {
			start: moq_net::track::Anchor::Time(0),
			end: Some(moq_net::track::Anchor::Time(u64::MAX)),
		}]);
		let mut quiet = kio::clock::timeout(
			TIMEOUT,
			ingested.track(&minted).expect("minted track").subscribe(quiet),
		)
		.await
		.expect("quiet probe timed out")
		.expect("quiet probe");
		let position = kio::clock::timeout(TIMEOUT, quiet.largest())
			.await
			.expect("minted group timed out")
			.expect("minted track ended before a group");
		eprintln!(
			"whip-sps group {:?} refresh {:?}",
			position,
			quiet.info().refresh
		);
		assert_eq!(
			join_gate_lines(),
			0,
			"the probe of the new group induced a join: {}",
			gate_text()
		);

		let mut delta = vec![0x61, 0xe0];
		delta.extend(std::iter::repeat(0u8).take(4_096));
		let delta_at = if stimulus == "SPS_FIELD" { 180_000 } else { 270_000 };
		push_at(&mut bridge, delta_at, annex(&[&delta, &[0x09, 0x10]]));
		let fat = kio::clock::timeout(TIMEOUT, async {
			loop {
				match quiet.largest().await {
					Some(next) if next.frame >= 1 || next.group > position.group => break next,
					Some(_) => kio::clock::sleep(Duration::from_millis(20)).await,
					None => panic!("minted track ended before the delta"),
				}
			}
		})
		.await
		.expect("over-ratio delta never landed");
		eprintln!("whip-sps group-after-delta {fat:?}");
		let mut ordered = quiet.ordered();
		let mut group = kio::clock::timeout(Duration::from_secs(1), ordered.next_group())
			.await
			.expect("group read timed out")
			.expect("group read")
			.expect("track ended")
			.group()
			.expect("gap");
		let mut lengths = Vec::new();
		for _ in 0..2 {
			let frame = kio::clock::timeout(Duration::from_millis(200), group.read_frame()).await;
			let Ok(frame) = frame else {
				break;
			};
			match frame.expect("frame") {
				Some(frame) => lengths.push(frame.payload.len()),
				None => break,
			}
		}
		eprintln!("whip-sps frame-bytes {lengths:?}");
		assert!(
			lengths.len() >= 2 && lengths[1] as u64 > (lengths[0] as u64).saturating_mul(4),
			"the second frame is not past the trial ratio: {lengths:?}"
		);
		assert_eq!(
			join_gate_lines(),
			0,
			"the fixed-range read induced a join: {}",
			gate_text()
		);

		// The opening rendition through the same origin API. A mint drops it, so a
		// NotFound here is the control: that name is no longer the captured demand.
		match ingested.track(&opening) {
			Ok(old) => match kio::clock::timeout(TIMEOUT, old.subscribe(None)).await {
				Ok(Ok(old)) => {
					let mut old = old.ordered();
					let old_group = kio::clock::timeout(Duration::from_secs(1), old.next_group()).await;
					eprintln!(
						"whip-sps old-rendition read {}",
						match &old_group {
							Err(_) => "timeout",
							Ok(Err(_)) => "error",
							Ok(Ok(None)) => "ended",
							Ok(Ok(Some(_))) => "group",
						}
					);
				}
				Ok(Err(err)) => eprintln!("whip-sps old-rendition subscribe {err}"),
				Err(_) => eprintln!("whip-sps old-rendition subscribe timeout"),
			},
			Err(err) => eprintln!("whip-sps old-rendition absent {opening} {err}"),
		}
		assert_eq!(join_gate_lines(), 0, "the opening rendition induced a join: {}", gate_text());

		// Queued only. The serving copy's cursor, and therefore TrackState::join, waits
		// for a read.
		let queued = kio::clock::timeout(
			TIMEOUT,
			ingested.track(&minted).expect("minted track").subscribe(None),
		)
		.await
		.expect("queued subscribe timed out")
		.expect("queued subscribe");
		kio::clock::sleep(Duration::from_millis(40)).await;
		assert_eq!(
			join_gate_lines(),
			0,
			"awaiting subscribe joined before a read: {}",
			gate_text()
		);
		let mut queued = queued.ordered();
		let read = kio::clock::timeout(Duration::from_secs(1), queued.next_group())
			.await
			.expect("live read timed out");
		eprintln!(
			"whip-sps live-read {}",
			match &read {
				Err(_) => "error",
				Ok(None) => "ended",
				Ok(Some(_)) => "group",
			}
		);
		let joined = kio::clock::timeout(Duration::from_millis(500), async {
			loop {
				if join_gate_lines() >= 1 {
					break;
				}
				kio::clock::sleep(Duration::from_millis(20)).await;
			}
		})
		.await;
		eprintln!("whip-sps samples\n{}", sample_text());
		eprintln!("whip-sps gate\n{}", gate_text());
		assert!(joined.is_ok(), "the live read did not join\n{}", gate_text());
		assert_eq!(join_gate_lines(), 1, "the live read did not join once\n{}", gate_text());
		let _ = (pushed, http, sps);
	}

	fn sample_text() -> String {
		gate_text()
			.lines()
			.filter(|line| line.contains("ingest join attach") || line.contains("ingest join sample"))
			.collect::<Vec<_>>()
			.join("\n")
	}

	fn gate_text() -> String {
		String::from_utf8(tracing_test::internal::global_buf().lock().expect("logs").clone()).unwrap_or_default()
	}

	fn join_gate_lines() -> usize {
		gate_text()
			.lines()
			.filter(|line| {
				let Some(causes) = line.split("causes=").nth(1) else {
					return false;
				};
				line.contains("ingest keyframe gate") && causes.contains("join")
			})
			.count()
	}
}
