// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{
    future::Future,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    pin::Pin,
};

use iroh::{
    dns::{BoxIter, DnsError, DnsResolver, Resolver, TxtRecordData},
    tls::CaTlsConfig,
    Endpoint, EndpointAddr, EndpointId, RelayConfig, RelayMap, RelayMode, RelayUrl,
};

use crate::{iroh_source, valid_ip, ApprovedRelay, Error};

/// One approved relay. Iroh's relay map selects a home relay and supplies
/// per-relay options. It does not restrict which relay URLs the transport can
/// dial, so every relay attempt gets an endpoint that knows only this route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Relay {
    pub url: RelayUrl,
    ip: IpAddr,
}

impl Relay {
    pub fn approve(config: ApprovedRelay, loopback: bool) -> Result<Self, Error> {
        let ApprovedRelay { url, ip } = config;
        let url: RelayUrl = url.parse().map_err(|_| Error::Directory)?;
        let host = url.host_str().ok_or(Error::Directory)?;
        let literal = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .ok();
        let scheme = match url.scheme() {
            "https" => true,
            // Cleartext exists for local fixtures only.
            "http" => ip.is_loopback() && literal.is_some(),
            _ => false,
        };
        let bare = url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path() == "/"
            && url.port() != Some(0);
        // Iroh dials an IP literal without consulting the resolver.
        let pinned = literal.is_none_or(|literal| literal == ip);
        if scheme && bare && pinned && valid_ip(ip) && (!loopback || ip.is_loopback()) {
            Ok(Self { url, ip })
        } else {
            Err(Error::Directory)
        }
    }

    pub async fn endpoint(&self, peer: EndpointId) -> Result<(Endpoint, EndpointAddr), Error> {
        self.endpoint_with(peer, CaTlsConfig::embedded()).await
    }

    async fn endpoint_with(
        &self,
        peer: EndpointId,
        ca: CaTlsConfig,
    ) -> Result<(Endpoint, EndpointAddr), Error> {
        // No QUIC config means no address discovery against the relay.
        let map = RelayMap::from_iter([RelayConfig::new(self.url.clone(), None)]);
        let endpoint = iroh_source::builder()
            .relay_mode(RelayMode::Custom(map))
            .ca_tls_config(ca)
            .dns_resolver(DnsResolver::custom(Pinned {
                host: self.url.host_str().ok_or(Error::Directory)?.to_owned(),
                ip: self.ip,
            }))
            .bind()
            .await
            .map_err(|_| Error::Iroh)?;
        let addr = EndpointAddr::new(peer).with_relay_url(self.url.clone());
        Ok((endpoint, addr))
    }
}

/// Answers for the approved relay host with its approved address. Every other
/// lookup is empty, and nothing reaches a nameserver.
#[derive(Debug, Clone)]
struct Pinned {
    host: String,
    ip: IpAddr,
}

type Lookup<T> = Pin<Box<dyn Future<Output = Result<BoxIter<T>, DnsError>> + Send>>;

fn answer<T: Send + 'static>(ip: Option<T>) -> Lookup<T> {
    Box::pin(async move { Ok(Box::new(ip.into_iter()) as BoxIter<T>) })
}

impl Resolver for Pinned {
    fn lookup_ipv4(&self, host: String) -> Lookup<Ipv4Addr> {
        answer(match self.ip {
            IpAddr::V4(ip) if host == self.host => Some(ip),
            _ => None,
        })
    }

    fn lookup_ipv6(&self, host: String) -> Lookup<Ipv6Addr> {
        answer(match self.ip {
            IpAddr::V6(ip) if host == self.host => Some(ip),
            _ => None,
        })
    }

    fn lookup_txt(&self, _: String) -> Lookup<TxtRecordData> {
        answer(None)
    }

    fn clear_cache(&self) {}

    fn reset(&self) -> Box<dyn Resolver> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use iroh::endpoint::presets;
    use iroh_relay::server::{testing, CertConfig, RelayConfig, Server, ServerConfig, TlsConfig};
    use tokio::time::timeout;

    use super::*;

    const ALPN: &[u8] = b"mjolnir/relay-test";
    const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    #[tokio::test]
    async fn https_relay_needs_a_trusted_certificate_and_its_pinned_address() {
        let (certs, server_config) = testing::self_signed_tls_certs_and_config();
        let mut relay = RelayConfig::new((LOCALHOST, 0));
        relay.tls = Some(TlsConfig::new(
            (LOCALHOST, 0),
            CertConfig::Manual { server_config },
        ));
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        let server = Server::spawn(config).await.unwrap();
        let url = format!("https://localhost:{}", server.https_addr().unwrap().port());
        let approve = |ip| {
            Relay::approve(
                ApprovedRelay {
                    url: url.clone(),
                    ip,
                },
                true,
            )
            .unwrap()
        };
        let relay = approve(LOCALHOST);
        let trusted = CaTlsConfig::custom_roots(certs);

        let provider = Endpoint::builder(presets::Minimal)
            .clear_ip_transports()
            .relay_mode(RelayMode::custom([relay.url.clone()]))
            .ca_tls_config(trusted.clone())
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        timeout(Duration::from_secs(10), provider.online())
            .await
            .unwrap();
        let peer = provider.id();
        let accept = provider.clone();
        let accept = tokio::spawn(async move {
            while let Some(incoming) = accept.accept().await {
                if let Ok(conn) = incoming.await {
                    conn.closed().await;
                }
            }
        });

        let (client, addr) = relay.endpoint_with(peer, trusted.clone()).await.unwrap();
        assert!(client.bound_sockets().is_empty());
        let conn = timeout(Duration::from_secs(10), client.connect(addr, ALPN))
            .await
            .unwrap()
            .unwrap();
        assert!(conn.paths().iter().all(|path| path.is_relay()));
        conn.close(0u32.into(), b"");
        client.close().await;

        // The production trust roots reject this certificate.
        let (client, addr) = relay.endpoint(peer).await.unwrap();
        let denied = timeout(Duration::from_secs(1), client.connect(addr, ALPN)).await;
        assert!(!matches!(denied, Ok(Ok(_))));
        client.close().await;

        // System DNS also maps localhost to 127.0.0.1. The pin does not.
        let (client, addr) = approve(IpAddr::V6(Ipv6Addr::LOCALHOST))
            .endpoint_with(peer, trusted)
            .await
            .unwrap();
        let denied = timeout(Duration::from_secs(1), client.connect(addr, ALPN)).await;
        assert!(!matches!(denied, Ok(Ok(_))));
        client.close().await;

        accept.abort();
        provider.close().await;
        server.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn resolver_answers_only_for_the_approved_host() {
        let resolver = Pinned {
            host: "relay.test".into(),
            ip: LOCALHOST,
        };
        let v4 = |host: &str| resolver.lookup_ipv4(host.into());
        assert_eq!(v4("relay.test").await.unwrap().count(), 1);
        assert_eq!(v4("other.test").await.unwrap().count(), 0);
        let v6 = resolver.lookup_ipv6("relay.test".into()).await.unwrap();
        assert_eq!(v6.count(), 0);
        let txt = resolver.lookup_txt("relay.test".into()).await.unwrap();
        assert_eq!(txt.count(), 0);
    }
}
