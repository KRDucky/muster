//! Outbound requests for `/.well-known/muster`, with the controls that stop
//! the indexer being used to reach anything but public Muster instances
//! (server-side request forgery):
//!
//! - Only `https://` origins without credentials, path, query or fragment.
//! - Requests go through the shared `outbound` client, which connects only to
//!   public addresses, uses no proxies, follows no redirects and times out.
//!   IP-literal hosts are refused here already, before any request.
//! - At most 256 KiB of body.
//! - Error messages are written here; nothing the remote server sends is
//!   echoed back to the person who submitted the address.
//!
//! `allow_local` lifts the scheme and address rules for development and tests.

use reqwest::{Client, StatusCode, Url, header::ACCEPT};
use serde::Deserialize;
use uuid::Uuid;

use crate::{metadata, outbound};

pub const MANIFEST_PATH: &str = "/.well-known/muster";
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Recruiting communities accepted per manifest, as instances publish.
const MAX_COMMUNITIES: usize = 50;
const MAX_URL_LENGTH: usize = 255;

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
        // Scheme, credentials and IP-literal hosts. The parser has already
        // rewritten numeric IPv4 forms (`2130706433`, `0x7f.1`) as dotted quads.
        outbound::check(&url, allow_local)?;
        if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
            return Err("Must be the instance address only, without a path");
        }
        let host = url.host_str().ok_or("Must name a host")?;
        if host.ends_with('.') {
            return Err("Must not end with a dot");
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
    if outbound::refused(error) {
        return failed("The address does not resolve to a public IP address");
    }
    if error.is_timeout() {
        failed("The instance did not answer within 10 seconds")
    } else if error.is_connect() {
        failed("Could not connect to the instance")
    } else {
        failed("The request to the instance failed")
    }
}

/// The HTTP client every manifest fetch uses.
pub fn client(allow_local: bool) -> reqwest::Result<Client> {
    outbound::client(
        concat!("muster-indexer/", env!("CARGO_PKG_VERSION")),
        allow_local,
    )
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
}
