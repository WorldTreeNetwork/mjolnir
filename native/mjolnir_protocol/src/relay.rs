//! Home relay policy for the gateway, guest agent and CLI.
use std::time::Duration;

use iroh::{
    endpoint::{BindError, Builder},
    Endpoint, RelayConfig, RelayMap, RelayMode, RelayUrl, Watcher,
};
use tokio::time::timeout;
use tokio_util::task::AbortOnDropHandle;

const WORLD_TREE: &str = "https://iroh-relay.worldtree.network";

/// Keep the returned monitor in scope for the lifetime of the endpoint.
pub async fn bind(builder: Builder) -> Result<(Endpoint, AbortOnDropHandle<()>), BindError> {
    bind_with_primary(
        builder,
        WORLD_TREE.parse().expect("valid WorldTree relay URL"),
    )
    .await
}

async fn bind_with_primary(
    builder: Builder,
    primary: RelayUrl,
) -> Result<(Endpoint, AbortOnDropHandle<()>), BindError> {
    // Mjolnir uses HTTPS rendezvous here. Indexer clients also opt into QAD on UDP 7842.
    let map = RelayMap::from_iter([RelayConfig::new(primary.clone(), None)]);
    let endpoint = builder.relay_mode(RelayMode::Custom(map)).bind().await?;
    let monitor_endpoint = endpoint.clone();
    let monitor = tokio::spawn(async move {
        tokio::select! {
            _ = monitor_endpoint.closed() => {}
            _ = enable_fallback(&monitor_endpoint, primary) => {}
        }
    });
    Ok((endpoint, AbortOnDropHandle::new(monitor)))
}

async fn enable_fallback(endpoint: &Endpoint, primary: RelayUrl) {
    let mut status = endpoint.home_relay_status();
    loop {
        // Allow brief disconnects to recover. online() requires a completed handshake.
        if timeout(Duration::from_secs(3), endpoint.online())
            .await
            .is_err()
        {
            break;
        }
        tracing::info!(%primary, "Connected to preferred iroh relay");
        while status.get().iter().any(|relay| relay.is_connected()) {
            if status.updated().await.is_err() {
                return;
            }
        }
    }

    // Retain the same endpoint, key, open streams and address discovery services.
    // After failover let iroh select among n0 relays for this endpoint's lifetime.
    tracing::warn!(%primary, "Switching iroh endpoint to n0 fallback relays");
    for relay in RelayMode::Default.relay_map().relays::<Vec<_>>() {
        endpoint.insert_relay(relay.url.clone(), relay).await;
    }
    endpoint.remove_relay(&primary).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::{endpoint::presets, EndpointAddr};

    // These exercise the public services explicitly. Run with --ignored.
    async fn relay_round_trip(primary: RelayUrl, expected: RelayMap) {
        const ALPN: &[u8] = b"mjolnir/relay-smoke";
        let builder = || Endpoint::builder(presets::N0).clear_ip_transports();
        let (server, _server_monitor) =
            bind_with_primary(builder().alpns(vec![ALPN.to_vec()]), primary.clone())
                .await
                .unwrap();
        let (client, _client_monitor) = bind_with_primary(builder(), primary).await.unwrap();

        timeout(Duration::from_secs(45), async {
            tokio::join!(server.online(), client.online());
            let server_url = server.addr().relay_urls().next().unwrap().clone();
            let client_url = client.addr().relay_urls().next().unwrap().clone();
            assert!(expected.contains(&server_url), "server used {server_url}");
            assert!(expected.contains(&client_url), "client used {client_url}");
            let receiver = async {
                let conn = server.accept().await.unwrap().await.unwrap();
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let bytes = recv.read_to_end(32).await.unwrap();
                send.write_all(&bytes).await.unwrap();
                send.finish().unwrap();
                conn.closed().await;
            };
            let sender = async {
                let addr = EndpointAddr::new(server.id()).with_relay_url(server_url);
                let conn = client.connect(addr, ALPN).await.unwrap();
                let (mut send, mut recv) = conn.open_bi().await.unwrap();
                send.write_all(b"relay check").await.unwrap();
                send.finish().unwrap();
                assert_eq!(recv.read_to_end(32).await.unwrap(), b"relay check");
                conn.close(0u32.into(), b"done");
            };
            tokio::join!(receiver, sender);
        })
        .await
        .expect("relay round trip timed out");
    }

    #[tokio::test]
    #[ignore = "requires the public WorldTree relay"]
    async fn worldtree_home_relay() {
        let url: RelayUrl = WORLD_TREE.parse().unwrap();
        relay_round_trip(url.clone(), RelayMap::from_iter([url])).await;
    }

    #[tokio::test]
    #[ignore = "requires public n0 relays"]
    async fn unreachable_primary_falls_back_to_n0() {
        // Hold the port but never serve a WebSocket handshake.
        let stalled = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let primary = format!("http://{}", stalled.local_addr().unwrap());
        relay_round_trip(primary.parse().unwrap(), RelayMode::Default.relay_map()).await;
    }
}
