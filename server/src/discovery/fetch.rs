//! Outbound requests for `/.well-known/muster`, with the controls that stop
//! the indexer being used to reach anything but public Muster instances
//! (server-side request forgery):
//!
//! - Only `https://` origins without credentials, path, query or fragment.
//! - Host names are resolved by `PublicResolver`, which drops every address in
//!   a private, loopback, link-local, multicast, documentation or otherwise
//!   reserved range. The HTTP client connects only to the addresses it
//!   returns, so a name cannot switch to an internal address between the check
//!   and the connection. IP-literal hosts are checked the same way.
//! - No proxies, no redirects, a 5 s connect and 10 s total timeout, and at
//!   most 256 KiB of body.
//! - Error messages are written here; nothing the remote server sends is
//!   echoed back to the person who submitted the address.
//!
//! `allow_local` lifts the scheme and address rules for development and tests.

use ipnet::IpNet;
use reqwest::{
    Client, StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::ACCEPT,
    redirect,
};
use serde::Deserialize;
use std::{
    error::Error,
    fmt,
    net::{IpAddr, SocketAddr},
    sync::LazyLock,
    time::Duration,
};
use uuid::Uuid;

use crate::metadata;

pub const MANIFEST_PATH: &str = "/.well-known/muster";
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Recruiting communities accepted per manifest, as instances publish.
const MAX_COMMUNITIES: usize = 50;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_URL_LENGTH: usize = 255;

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

/// A normalized instance address: scheme, host and optional port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    origin: String,
    host: String,
}

impl Origin {
    /// Parses what a person typed into the canonical origin, or explains why
    /// it is not acceptable.
    pub fn parse(input: &str, allow_local: bool) -> Result<Self, &'static str> {
        let input = input.trim();
        if input.len() > MAX_URL_LENGTH {
            return Err("Must be at most 255 characters");
        }
        let url =
            Url::parse(input).map_err(|_| "Must be an address like https://muster.example.org")?;
        match url.scheme() {
            "https" => {}
            "http" if allow_local => {}
            _ => return Err("Must start with https://"),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("Must not contain a user name or password");
        }
        if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
            return Err("Must be the instance address only, without a path");
        }
        let host = url.host_str().ok_or("Must name a host")?;
        // The parser has already rewritten numeric IPv4 forms (`2130706433`,
        // `0x7f.1`) as dotted quads and bracketed IPv6 literals.
        let literal = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host)
            .parse::<IpAddr>()
            .ok();
        if literal.is_none() && host.ends_with('.') {
            return Err("Must not end with a dot");
        }
        if !allow_local && literal.is_some_and(|ip| !is_public(ip)) {
            return Err("Must not point to a private or reserved address");
        }
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            host: host.to_owned(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.origin
    }

    pub fn host(&self) -> &str {
        &self.host
    }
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

/// The HTTP client every manifest fetch uses.
pub fn client(allow_local: bool) -> reqwest::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .https_only(!allow_local)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        .user_agent(concat!("muster-indexer/", env!("CARGO_PKG_VERSION")))
        .dns_resolver(PublicResolver { allow_local })
        .build()
}

/// What an instance publishes, after validation.
#[derive(Debug)]
pub struct Manifest {
    pub version: String,
    pub instance_id: Uuid,
    pub name: String,
    pub description: String,
    pub language: String,
    pub tags: Vec<String>,
    pub registration: String,
    pub member_count: Option<i64>,
    pub communities: Vec<Community>,
}

/// A recruiting community the instance publishes.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Community {
    pub id: Uuid,
    pub name: String,
    pub tag: String,
    #[serde(default)]
    pub description: String,
    pub recruitment: String,
    pub member_count: Option<i64>,
    #[serde(default)]
    pub games: Vec<String>,
}

impl Community {
    fn valid(&self) -> bool {
        let mut seen = std::collections::HashSet::new();
        metadata::name_ok(&self.name)
            && metadata::tag_ok(&self.tag)
            && metadata::description_ok(&self.description)
            && metadata::RECRUITING.contains(&self.recruitment.as_str())
            && self.member_count.is_none_or(|count| count >= 0)
            && self.games.len() <= 10
            && self
                .games
                .iter()
                .all(|game| metadata::single_line_ok(game, 80) && seen.insert(game.as_str()))
    }
}

/// The manifest as received. Unknown fields are ignored: instances may add
/// fields within v1.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    software: String,
    version: String,
    instance_id: Uuid,
    name: String,
    description: String,
    language: String,
    tags: Vec<String>,
    registration: String,
    member_count: Option<i64>,
    /// Absent from instances older than Backend 03.
    #[serde(default)]
    communities: Vec<Community>,
}

impl RawManifest {
    /// Applies the rules an instance enforces before publishing. Returns the
    /// manifest field name that broke them.
    fn validate(self) -> Result<Manifest, &'static str> {
        if self.software != "muster" {
            return Err("software");
        }
        if !(1..=32).contains(&self.version.len())
            || !self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
        {
            return Err("version");
        }
        if !metadata::name_ok(&self.name) {
            return Err("name");
        }
        if !metadata::description_ok(&self.description) {
            return Err("description");
        }
        if !metadata::language_ok(&self.language) {
            return Err("language");
        }
        if !metadata::tags_ok(&self.tags) {
            return Err("tags");
        }
        if !metadata::REGISTRATION_POLICIES.contains(&self.registration.as_str()) {
            return Err("registration");
        }
        if self.member_count.is_some_and(|count| count < 0) {
            return Err("memberCount");
        }
        let mut ids = std::collections::HashSet::new();
        if self.communities.len() > MAX_COMMUNITIES
            || !self
                .communities
                .iter()
                .all(|community| community.valid() && ids.insert(community.id))
        {
            return Err("communities");
        }
        Ok(Manifest {
            version: self.version,
            instance_id: self.instance_id,
            name: self.name,
            description: self.description,
            language: self.language,
            tags: self.tags,
            registration: self.registration,
            member_count: self.member_count,
            communities: self.communities,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum FetchError {
    /// `404` or `410`: the instance does not (or no longer) publish a
    /// manifest, which is how an administrator opts out of listing.
    NotPublished,
    /// Anything else. The message is safe to show to the submitter.
    Failed(String),
}

fn failed(message: impl Into<String>) -> FetchError {
    FetchError::Failed(message.into())
}

fn describe(error: &reqwest::Error) -> FetchError {
    let mut source = error.source();
    while let Some(cause) = source {
        if cause.is::<NotPublic>() {
            return failed("The address does not resolve to a public IP address");
        }
        source = cause.source();
    }
    if error.is_timeout() {
        failed("The instance did not answer within 10 seconds")
    } else if error.is_connect() {
        failed("Could not connect to the instance")
    } else {
        failed("The request to the instance failed")
    }
}

/// Fetches and validates `origin`'s manifest.
pub async fn fetch(client: &Client, origin: &Origin) -> Result<Manifest, FetchError> {
    let url = format!("{}{MANIFEST_PATH}", origin.as_str());
    let mut response = client
        .get(url)
        .header(ACCEPT, "application/json")
        .send()
        .await
        .map_err(|error| describe(&error))?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND | StatusCode::GONE => return Err(FetchError::NotPublished),
        status if status.is_redirection() => {
            return Err(failed(
                "The manifest address redirects; redirects are not followed",
            ));
        }
        status => {
            return Err(failed(format!(
                "The manifest request returned HTTP {}",
                status.as_u16()
            )));
        }
    }
    let too_large = || failed("The manifest is larger than 256 KiB");
    if response
        .content_length()
        .is_some_and(|length| length > MAX_MANIFEST_BYTES as u64)
    {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| describe(&error))? {
        if body.len() + chunk.len() > MAX_MANIFEST_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    let raw: RawManifest = serde_json::from_slice(&body)
        .map_err(|_| failed("The response is not a Muster manifest"))?;
    raw.validate()
        .map_err(|field| failed(format!("The manifest field {field} is not valid")))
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
    fn origin_normalization() {
        let origin = Origin::parse(" https://Muster.Example.org/ ", false).unwrap();
        assert_eq!(origin.as_str(), "https://muster.example.org");
        assert_eq!(origin.host(), "muster.example.org");
        let origin = Origin::parse("https://muster.example.org:8443", false).unwrap();
        assert_eq!(origin.as_str(), "https://muster.example.org:8443");
        assert_eq!(
            Origin::parse("https://muster.example.org:443", false)
                .unwrap()
                .as_str(),
            "https://muster.example.org"
        );
        // Internationalized names are stored in their ASCII (punycode) form,
        // so both spellings are one entry.
        let unicode = Origin::parse("https://müstr.example", false).unwrap();
        assert!(unicode.as_str().starts_with("https://xn--"));
        assert_eq!(Origin::parse(unicode.as_str(), false).unwrap(), unicode);
    }

    #[test]
    fn unacceptable_origins() {
        for input in [
            "muster.example.org",
            "http://muster.example.org",
            "ftp://muster.example.org",
            "file:///etc/passwd",
            "https://user:pass@muster.example.org",
            "https://muster.example.org/path",
            "https://muster.example.org/?q=1",
            "https://muster.example.org/#x",
            "https://muster.example.org.",
            "https://127.0.0.1",
            "https://2130706433",
            "https://0x7f.1",
            "https://[::1]",
            "https://[::ffff:169.254.169.254]",
            "https://10.0.0.1:8443",
        ] {
            assert!(Origin::parse(input, false).is_err(), "{input} is refused");
        }
        assert!(Origin::parse(&format!("https://{}.org", "a".repeat(260)), false).is_err());
        // Development mode accepts plain HTTP and local addresses.
        assert_eq!(
            Origin::parse("http://127.0.0.1:8780", true)
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8780"
        );
        assert!(Origin::parse("https://93.184.216.34", false).is_ok());
    }

    fn raw() -> RawManifest {
        RawManifest {
            software: "muster".into(),
            version: "0.1.0".into(),
            instance_id: Uuid::now_v7(),
            name: "Heresy".into(),
            description: String::new(),
            language: "en".into(),
            tags: vec!["fps".into()],
            registration: "open".into(),
            member_count: Some(3),
            communities: vec![Community {
                id: Uuid::now_v7(),
                name: "Arma Unit".into(),
                tag: "AU".into(),
                description: String::new(),
                recruitment: "application".into(),
                member_count: Some(12),
                games: vec!["Arma 3".into()],
            }],
        }
    }

    #[test]
    fn manifest_rules() {
        assert!(raw().validate().is_ok());
        type BreakIt = fn(&mut RawManifest);
        let cases: [(&str, BreakIt); 12] = [
            ("software", |m| m.software = "mastodon".into()),
            ("version", |m| m.version = "1.0 <script>".into()),
            ("name", |m| m.name = String::new()),
            ("description", |m| m.description = "x".repeat(501)),
            ("language", |m| m.language = "english".into()),
            ("tags", |m| m.tags = vec!["Bad Tag".into()]),
            ("registration", |m| m.registration = "everyone".into()),
            ("memberCount", |m| m.member_count = Some(-1)),
            ("communities", |m| {
                m.communities[0].recruitment = "closed".into()
            }),
            ("communities", |m| m.communities[0].tag = "lower".into()),
            ("communities", |m| {
                m.communities[0].games = vec!["Arma 3".into(); 2]
            }),
            ("communities", |m| {
                let id = m.communities[0].id;
                m.communities.push(Community {
                    id,
                    name: "Copy".into(),
                    tag: "C".into(),
                    description: String::new(),
                    recruitment: "open".into(),
                    member_count: None,
                    games: vec![],
                });
            }),
        ];
        for (field, break_it) in cases {
            let mut manifest = raw();
            break_it(&mut manifest);
            assert_eq!(manifest.validate().unwrap_err(), field);
        }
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
}
