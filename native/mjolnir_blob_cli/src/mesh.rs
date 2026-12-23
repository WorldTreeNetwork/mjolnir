// SPDX-License-Identifier: MIT OR Apache-2.0

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::Args;
use mjolnir_blob_mesh::{
    Access, ApprovedRelay, CancellationToken, Interval, Limits, Location, Network, ProviderConfig,
    Session,
};
use mjolnir_blob_sink::{verify_file, Options, SinkError, SparseSink};
use mjolnir_blob_transfer::GROUP;

use crate::{check_cancel, diagnostic, io_at, Error, Pinned};

#[derive(Args)]
pub(crate) struct FetchMesh {
    #[command(flatten)]
    pinned: Pinned,
    /// Assert that the pinned object is approved for public hash-only retrieval.
    #[arg(long, required = true)]
    public: bool,
    /// Approved provider entry in preference order. Repeat up to 32 times.
    #[arg(
        long,
        required = true,
        value_name = "ENTRY",
        long_help = "Approved provider entry in preference order. Repeat up to 32 times.\n\
                     Forms: direct,PEER,IP:PORT | relay,PEER,ORIGIN | https,ORIGIN | http-fixture,ORIGIN.\n\
                     PEER is an Iroh endpoint ID. ORIGIN is a bare URL."
    )]
    provider: Vec<String>,
    /// Separately authorize this relay origin and pin its destination IP. Repeat up to 32 times.
    #[arg(long, value_name = "ORIGIN,IP")]
    approved_relay: Vec<String>,
    /// Allow external destinations and HTTPS providers.
    #[arg(long)]
    allow_external_network: bool,
    /// Explicit local IP:PORT for direct Iroh. Use port zero for an ephemeral port.
    #[arg(long, requires = "allow_external_network")]
    bind: Option<SocketAddr>,
    /// Maximum pinned object length in bytes.
    #[arg(long, default_value_t = 1 << 30)]
    object_limit: u64,
    /// Cumulative application wire bytes across providers and failed attempts.
    #[arg(long, default_value_t = 2 << 30)]
    wire_budget: u64,
    /// Bytes per request, a multiple of 16384 up to 16 MiB.
    #[arg(long, default_value_t = GROUP)]
    window_bytes: u64,
    /// Maximum provider attempts per window, with each provider tried at most once.
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=32))]
    attempts_per_window: u32,
    /// Deadline in seconds for a single provider attempt.
    #[arg(long, default_value_t = 15, value_parser = clap::value_parser!(u64).range(1..=60))]
    timeout_seconds: u64,
    /// Destination path. Existing files are never replaced.
    #[arg(long, short)]
    output: PathBuf,
}

fn parse_provider(value: &str) -> Result<Location, &'static str> {
    let parts: Vec<_> = value.splitn(4, ',').collect();
    match parts.as_slice() {
        ["direct", peer, address] => Ok(Location::Iroh {
            peer: peer.parse().map_err(|_| "invalid Iroh endpoint ID")?,
            advertised: address.parse().map_err(|_| "expected a literal IP:PORT")?,
        }),
        ["relay", peer, origin] => Ok(Location::IrohRelay {
            peer: peer.parse().map_err(|_| "invalid Iroh endpoint ID")?,
            relay: (*origin).into(),
        }),
        ["https", origin] => Ok(Location::Https {
            origin: (*origin).into(),
            release: None,
        }),
        ["http-fixture", origin] => Ok(Location::LoopbackHttp {
            origin: (*origin).into(),
            release: None,
        }),
        _ => Err(
            "expected direct,PEER,IP:PORT, relay,PEER,ORIGIN, https,ORIGIN or http-fixture,ORIGIN",
        ),
    }
}

fn parse_relay(value: &str) -> Result<ApprovedRelay, &'static str> {
    let (url, ip) = value.split_once(',').ok_or("expected ORIGIN,IP")?;
    Ok(ApprovedRelay {
        url: url.into(),
        ip: ip.parse().map_err(|_| "expected a literal relay IP")?,
    })
}

pub(crate) fn fetch(args: FetchMesh, cancelled: &AtomicBool) -> Result<(), Error> {
    let pin = args.pinned.pin()?;
    let locations = args
        .provider
        .iter()
        .map(|entry| parse_provider(entry).map_err(Error::Input))
        .collect::<Result<Vec<_>, _>>()?;
    let relays = args
        .approved_relay
        .iter()
        .map(|entry| parse_relay(entry).map_err(Error::Input))
        .collect::<Result<Vec<_>, _>>()?;
    let network = if args.allow_external_network {
        if args.bind.is_none()
            && locations.iter().any(|location| {
                matches!(location, Location::Iroh { advertised, .. } if !advertised.ip().is_loopback())
            })
        {
            return Err(Error::Input("external direct peers require an explicit --bind"));
        }
        Network::Direct {
            bind: args
                .bind
                .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 0))),
        }
    } else {
        Network::Loopback
    };
    let directory = locations
        .into_iter()
        .enumerate()
        .map(|(index, location)| ProviderConfig {
            id: index as u64,
            domain: index.to_string(),
            location,
        })
        .collect();
    let limits = Limits {
        object_bytes: args.object_limit,
        wire_bytes: args.wire_budget,
        window_bytes: args.window_bytes,
        attempts_per_window: args.attempts_per_window,
        attempt_timeout: Duration::from_secs(args.timeout_seconds),
    };
    let mut session =
        Session::with_relays(Access::Public, pin, network, limits, relays, directory)?;
    check_cancel(cancelled)?;
    let options = Options {
        max_window: args.window_bytes,
        max_windows: 1,
        ..Options::default()
    };
    let (sink, recovery) = match SparseSink::open(&args.output, pin, options) {
        Err(SinkError::DestinationExists) if verify_file(&args.output, pin)? => {
            check_cancel(cancelled)?;
            diagnostic(format_args!("verified existing whole file"));
            return Ok(());
        }
        result => result?,
    };
    diagnostic(format_args!(
        "resume found {} bytes matching journal records and discarded {} groups",
        recovery.verified, recovery.discarded
    ));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(io_at("start mesh runtime"))?;
    let result = runtime.block_on(async {
        let cancel = CancellationToken::new();
        let download = session.download(
            &sink,
            Interval {
                start: 0,
                end: pin.len,
            },
            &cancel,
        );
        // Keep awaiting the download after signalling so in-flight accounting settles.
        let watch_signal = async {
            while !cancelled.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            cancel.cancel();
        };
        tokio::pin!(download);
        tokio::select! {
            biased;
            () = watch_signal => download.await,
            result = &mut download => result,
        }
    });
    diagnostic(format_args!(
        "{} application wire bytes charged",
        session.charged()
    ));
    check_cancel(cancelled)?;
    match result {
        Err(mjolnir_blob_mesh::Error::Cancelled) => return Err(Error::Cancelled),
        result => result?,
    }
    let published = sink.publish_checked(
        (),
        |_, _| check_cancel(cancelled),
        |()| check_cancel(cancelled),
    )?;
    diagnostic(format_args!("published verified whole file"));
    if !published.journal_removed {
        diagnostic(format_args!("resume journal cleanup is pending"));
    }
    Ok(())
}
