//! The client's address, as far as it can be trusted.
//!
//! Without trusted proxies, the client is the TCP peer and `X-Forwarded-For`
//! is ignored, since any client can send it. When the peer is a configured
//! trusted proxy, the header is read right to left: each hop appended its
//! peer, so the first address that is not a trusted proxy is the client.
//! Anything left of it was supplied by the client and is never used.

use axum::{
    extract::{ConnectInfo, FromRef, FromRequestParts},
    http::{HeaderMap, request::Parts},
};
use ipnet::IpNet;
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use super::ApiError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

/// Works with any router state that can supply its trusted proxy list.
impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
    Arc<[IpNet]>: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ConnectInfo(peer) = ConnectInfo::<SocketAddr>::from_request_parts(parts, state)
            .await
            .map_err(ApiError::internal)?;
        Ok(Self(resolve(
            peer.ip(),
            &parts.headers,
            &Arc::<[IpNet]>::from_ref(state),
        )))
    }
}

fn trusted(ip: IpAddr, proxies: &[IpNet]) -> bool {
    proxies.iter().any(|net| net.contains(&ip))
}

fn parse_hop(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    entry
        .parse::<IpAddr>()
        .or_else(|_| entry.parse::<SocketAddr>().map(|socket| socket.ip()))
        .ok()
        .map(|ip| ip.to_canonical())
}

pub fn resolve(peer: IpAddr, headers: &HeaderMap, proxies: &[IpNet]) -> IpAddr {
    let mut client = peer.to_canonical();
    if !trusted(client, proxies) {
        return client;
    }
    let values: Vec<_> = headers.get_all("x-forwarded-for").iter().collect();
    for value in values.into_iter().rev() {
        let Ok(value) = value.to_str() else {
            return client;
        };
        for hop in value.rsplit(',') {
            // A malformed hop ends the walk at the last address we trust.
            let Some(ip) = parse_hop(hop) else {
                return client;
            };
            client = ip;
            if !trusted(ip, proxies) {
                return client;
            }
        }
    }
    client
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn xff(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append("x-forwarded-for", HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn ip(value: &str) -> IpAddr {
        value.parse().unwrap()
    }

    #[test]
    fn untrusted_peer_header_is_ignored() {
        let proxies = ["10.0.0.0/8".parse().unwrap()];
        let spoofed = xff(&["203.0.113.9"]);
        assert_eq!(
            resolve(ip("198.51.100.1"), &spoofed, &proxies),
            ip("198.51.100.1")
        );
        assert_eq!(resolve(ip("10.0.0.2"), &spoofed, &[]), ip("10.0.0.2"));
    }

    #[test]
    fn trusted_chain_is_walked_right_to_left() {
        let proxies = [
            "10.0.0.0/8".parse().unwrap(),
            "127.0.0.1/32".parse().unwrap(),
        ];
        // Client forged the left-most entry; only the right-most untrusted hop counts.
        let headers = xff(&["1.1.1.1, 198.51.100.7, 10.0.0.5"]);
        assert_eq!(
            resolve(ip("127.0.0.1"), &headers, &proxies),
            ip("198.51.100.7")
        );
        // Repeated headers are one list, in order.
        let headers = xff(&["1.1.1.1", "198.51.100.7", "10.0.0.5"]);
        assert_eq!(
            resolve(ip("127.0.0.1"), &headers, &proxies),
            ip("198.51.100.7")
        );
        // Ports and IPv4-mapped IPv6 are normalized.
        let headers = xff(&["198.51.100.7:4444"]);
        assert_eq!(
            resolve(ip("::ffff:127.0.0.1"), &headers, &proxies),
            ip("198.51.100.7")
        );
    }

    #[test]
    fn missing_or_malformed_header_falls_back_to_last_trusted_hop() {
        let proxies = ["10.0.0.0/8".parse().unwrap()];
        assert_eq!(
            resolve(ip("10.0.0.1"), &HeaderMap::new(), &proxies),
            ip("10.0.0.1")
        );
        let headers = xff(&["198.51.100.7, garbage, 10.0.0.9"]);
        assert_eq!(resolve(ip("10.0.0.1"), &headers, &proxies), ip("10.0.0.9"));
    }
}
