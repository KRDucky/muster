//! Requests this server makes to addresses that someone else chose: instance
//! manifests (the indexer), webhook deliveries and Discord templates. The
//! controls stop them being used to reach anything but the public internet
//! (server-side request forgery):
//!
//! - Host names are resolved by `PublicResolver`, which drops every address in
//!   a private, loopback, link-local, multicast, documentation or otherwise
//!   reserved range. The client connects only to the addresses it returns, so
//!   a name cannot switch to an internal address between the check and the
//!   connection.
//! - The resolver is not asked about IP-literal hosts, so `check` refuses
//!   those that are not public before a request is made.
//! - `https://` only, no proxies, no redirects, a 5 s connect and 10 s total
//!   timeout. Callers cap the body they read.
//!
//! `allow_local` lifts the scheme and address rules for development and tests.

use ipnet::IpNet;
use reqwest::{
    Client, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect,
};
use std::{
    error::Error,
    fmt,
    net::{IpAddr, SocketAddr},
    sync::LazyLock,
    time::Duration,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);

/// Ranges that are not globally reachable unicast space (IANA special-purpose
/// registries), plus transition ranges that embed other addresses.
static NON_PUBLIC: LazyLock<Vec<IpNet>> = LazyLock::new(|| {
    [
        "0.0.0.0/8",
        "10.0.0.0/8",
        "100.64.0.0/10",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "172.16.0.0/12",
        "192.0.0.0/24",
        "192.0.2.0/24",
        "192.88.99.0/24",
        "192.168.0.0/16",
        "198.18.0.0/15",
        "198.51.100.0/24",
        "203.0.113.0/24",
        "224.0.0.0/4",
        "240.0.0.0/4",
        "::/96",
        "64:ff9b::/96",
        "64:ff9b:1::/48",
        "100::/64",
        "2001::/23",
        "2001:db8::/32",
        "2002::/16",
        "3fff::/20",
        "5f00::/16",
        "fc00::/7",
        "fe80::/10",
        "fec0::/10",
        "ff00::/8",
    ]
    .iter()
    .map(|net| net.parse().expect("valid range"))
    .collect()
});

/// Whether `ip` is a globally reachable unicast address. IPv4-mapped IPv6
/// addresses are judged as the IPv4 address they carry.
pub fn is_public(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !NON_PUBLIC.iter().any(|net| net.contains(&ip))
}

#[derive(Debug)]
struct NotPublic;

impl fmt::Display for NotPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("host has no public address")
    }
}

impl Error for NotPublic {}

/// Resolves names and keeps only public addresses (all addresses when
/// `allow_local`). Fails when none remain.
struct PublicResolver {
    allow_local: bool,
}

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_local = self.allow_local;
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|address| allow_local || is_public(address.ip()))
                .collect();
            if addresses.is_empty() {
                return Err(Box::new(NotPublic) as Box<dyn Error + Send + Sync>);
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// An HTTP client with the controls above, sending `user_agent`.
pub fn client(user_agent: &str, allow_local: bool) -> reqwest::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .https_only(!allow_local)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        .user_agent(user_agent)
        .dns_resolver(PublicResolver { allow_local })
        .build()
}

/// Whether `url` may be requested: `https://` without credentials, and not an
/// IP literal outside public space. Names are checked when they resolve.
pub fn check(url: &Url, allow_local: bool) -> Result<(), &'static str> {
    match url.scheme() {
        "https" => {}
        "http" if allow_local => {}
        _ => return Err("Must start with https://"),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Must not contain a user name or password");
    }
    let host = url.host_str().ok_or("Must name a host")?;
    let literal = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
        .parse::<IpAddr>()
        .ok();
    if !allow_local && literal.is_some_and(|ip| !is_public(ip)) {
        return Err("Must not point to a private or reserved address");
    }
    Ok(())
}

/// Whether `error` came from refusing an address that is not public.
pub fn refused(error: &reqwest::Error) -> bool {
    let mut source = error.source();
    while let Some(cause) = source {
        if cause.is::<NotPublic>() {
            return true;
        }
        source = cause.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(value: &str) -> IpAddr {
        value.parse().unwrap()
    }

    #[test]
    fn address_classification() {
        for public in [
            "1.1.1.1",
            "93.184.216.34",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(ip(public)), "{public} is public");
        }
        for private in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.168.1.1",
            "198.18.0.1",
            "203.0.113.5",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2001:db8::1",
            "2002:a00:1::1",
            "fd00::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip(private)), "{private} is not public");
        }
    }

    #[test]
    fn urls_checked_before_requests() {
        let url = |value: &str| Url::parse(value).unwrap();
        assert!(check(&url("https://hooks.example.org/x?y=1"), false).is_ok());
        assert!(check(&url("https://1.1.1.1/"), false).is_ok());
        for refused in [
            "http://hooks.example.org/",
            "ftp://hooks.example.org/",
            "https://user:pass@hooks.example.org/",
            "https://127.0.0.1/",
            "https://169.254.169.254/latest/meta-data",
            "https://[::1]:8443/",
            "https://[::ffff:10.0.0.1]/",
            "https://2130706433/",
        ] {
            assert!(check(&url(refused), false).is_err(), "{refused}");
        }
        assert!(check(&url("http://127.0.0.1:9/"), true).is_ok());
    }

    #[tokio::test]
    async fn resolver_refuses_names_without_public_addresses() {
        let resolver = PublicResolver { allow_local: false };
        let error = match resolver.resolve("localhost".parse().unwrap()).await {
            Ok(_) => panic!("localhost must not resolve"),
            Err(error) => error,
        };
        assert!(error.is::<NotPublic>());
        let local = PublicResolver { allow_local: true };
        assert!(local.resolve("localhost".parse().unwrap()).await.is_ok());
    }

    #[tokio::test]
    async fn clients_refuse_private_names() {
        let error = client("test", false)
            .unwrap()
            .get("https://localhost:9/")
            .send()
            .await
            .unwrap_err();
        assert!(refused(&error));
    }
}
