use anyhow::{Context, Result, bail};
use ipnet::IpNet;
use std::{env, net::SocketAddr};

pub struct Config {
    pub bind: SocketAddr,
    pub database_url: String,
    pub storage_backend: String,
    pub storage_root: String,
    /// Reverse proxies whose `X-Forwarded-For` header is believed.
    pub trusted_proxies: Vec<IpNet>,
    /// The origin clients reach this server at (`MUSTER_PUBLIC_URL`), named
    /// in sign-in requests so they cannot be relayed to another server.
    pub public_url: Option<reqwest::Url>,
    /// Where Discord templates are fetched from (`MUSTER_DISCORD_TEMPLATES`):
    /// Discord by default, `None` when set to `off`.
    pub discord_templates: Option<reqwest::Url>,
    /// Discovery indexers this server announces itself to while public
    /// listing is on (`MUSTER_DISCOVERY_INDEXERS`); empty means none.
    pub discovery_indexers: Vec<reqwest::Url>,
    /// Lets requests to addresses others chose reach `http://` and private
    /// addresses (`MUSTER_OUTBOUND_ALLOW_LOCAL`). Development only.
    pub outbound_allow_local: bool,
    /// The media engine (`MUSTER_MEDIA_*`); `None` when off.
    pub media: Option<crate::media::Settings>,
    /// STUN and TURN for private calls (`MUSTER_STUN_URLS`, `MUSTER_TURN_*`).
    pub calls: crate::calls::Settings,
    /// Owncast and other self-hosted players allowed in stream channels
    /// (`MUSTER_EMBED_ORIGINS`), besides the built-in ones.
    pub embed_origins: crate::streams::EmbedOrigins,
    /// HLS broadcasting through MediaMTX (`MUSTER_HLS_RTSP_URL`,
    /// `MUSTER_HLS_PUBLIC_URL`); needs media.
    pub hls: Option<crate::hls::Settings>,
    /// The built web client to serve (`MUSTER_WEB_ROOT`).
    pub web_root: Option<std::path::PathBuf>,
    /// The highest voice bitrate any community or channel may allow, in
    /// kbps (`MUSTER_MAX_AUDIO_KBPS`, default 256: every preset).
    pub max_audio_kbps: u32,
    /// Where users get this build's source code (`MUSTER_SOURCE_URL`).
    pub source_url: reqwest::Url,
}

/// The unmodified project's source, offered unless `MUSTER_SOURCE_URL` is set.
pub const DEFAULT_SOURCE_URL: &str = "https://github.com/KRDucky/muster";

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            bind: env::var("MUSTER_BIND")
                .unwrap_or_else(|_| "127.0.0.1:8781".into())
                .parse()
                .context("Invalid MUSTER_BIND")?,
            database_url: env::var("DATABASE_URL").context("DATABASE_URL is required")?,
            storage_backend: env::var("MUSTER_STORAGE_BACKEND").unwrap_or_else(|_| "fs".into()),
            storage_root: env::var("MUSTER_STORAGE_ROOT").unwrap_or_else(|_| "./data/media".into()),
            trusted_proxies: parse_trusted_proxies(
                &env::var("MUSTER_TRUSTED_PROXIES").unwrap_or_default(),
            )?,
            public_url: match env::var("MUSTER_PUBLIC_URL") {
                Ok(value) if !value.trim().is_empty() => Some(parse_public_url(&value)?),
                _ => None,
            },
            discord_templates: crate::communities::discord::endpoint_from_env(
                env::var("MUSTER_DISCORD_TEMPLATES").ok().as_deref(),
            )
            .context("Invalid MUSTER_DISCORD_TEMPLATES")?,
            discovery_indexers: crate::announce::parse_indexers(
                env::var("MUSTER_DISCOVERY_INDEXERS").ok().as_deref(),
            )?,
            outbound_allow_local: parse_flag(
                "MUSTER_OUTBOUND_ALLOW_LOCAL",
                env::var("MUSTER_OUTBOUND_ALLOW_LOCAL").ok().as_deref(),
            )?,
            media: crate::media::Settings::from_env(|name| env::var(name).ok())?,
            calls: crate::calls::Settings::from_env(|name| env::var(name).ok())?,
            embed_origins: crate::streams::EmbedOrigins::parse(
                env::var("MUSTER_EMBED_ORIGINS").ok().as_deref(),
            )?,
            hls: crate::hls::Settings::from_env(|name| env::var(name).ok())?,
            max_audio_kbps: parse_max_audio_kbps(
                env::var("MUSTER_MAX_AUDIO_KBPS").ok().as_deref(),
            )?,
            source_url: parse_source_url(env::var("MUSTER_SOURCE_URL").ok().as_deref())?,
            web_root: env::var("MUSTER_WEB_ROOT")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .map(Into::into),
        })
        .and_then(|config: Self| {
            if config.hls.is_some() && config.media.is_none() {
                anyhow::bail!("MUSTER_HLS_RTSP_URL needs MUSTER_MEDIA_LISTEN_IP");
            }
            Ok(config)
        })
    }
}

/// Parses a true/false setting; unset or empty is false.
pub fn parse_flag(name: &str, value: Option<&str>) -> Result<bool> {
    match value.map(str::trim) {
        None | Some("" | "false" | "0") => Ok(false),
        Some("true" | "1") => Ok(true),
        Some(other) => bail!("{name} must be true or false, not {other}"),
    }
}

/// Parses `MUSTER_MAX_AUDIO_KBPS`: unset or empty is the default (256).
pub fn parse_max_audio_kbps(value: Option<&str>) -> Result<u32> {
    use crate::voice::quality::{CEILING_RANGE, DEFAULT_CEILING_KBPS};
    match value.map(str::trim) {
        None | Some("") => Ok(DEFAULT_CEILING_KBPS),
        Some(text) => match text.parse::<u32>() {
            Ok(kbps) if CEILING_RANGE.contains(&kbps) => Ok(kbps),
            _ => bail!(
                "MUSTER_MAX_AUDIO_KBPS must be a whole number from {} to {}, not {text}",
                CEILING_RANGE.start(),
                CEILING_RANGE.end()
            ),
        },
    }
}

/// Parses `MUSTER_SOURCE_URL`: an `http(s)://` address, the project's own
/// repository when unset or empty. AGPL-3.0 section 13 makes whoever runs a
/// modified Muster offer its users that version's source, so this can be
/// pointed elsewhere but never turned off.
pub fn parse_source_url(value: Option<&str>) -> Result<reqwest::Url> {
    let value = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_SOURCE_URL);
    let url = reqwest::Url::parse(value).context("Invalid MUSTER_SOURCE_URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        bail!("MUSTER_SOURCE_URL must be an http(s) address without credentials");
    }
    Ok(url)
}

/// Parses `MUSTER_PUBLIC_URL`: an `https://` origin (scheme, host, optional
/// port, nothing else), or `http://` for a loopback address in development.
pub fn parse_public_url(value: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(value.trim()).context("Invalid MUSTER_PUBLIC_URL")?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    let scheme_ok = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    if !scheme_ok
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("MUSTER_PUBLIC_URL must be an origin such as https://muster.example.org");
    }
    Ok(url)
}

/// Parses a comma-separated list of addresses or CIDR ranges.
/// A range covering every address is refused: it would let any client
/// choose the address the server sees.
pub fn parse_trusted_proxies(value: &str) -> Result<Vec<IpNet>> {
    let mut proxies = Vec::new();
    for entry in value
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let net = entry
            .parse::<IpNet>()
            .or_else(|_| entry.parse::<std::net::IpAddr>().map(IpNet::from))
            .with_context(|| format!("Invalid MUSTER_TRUSTED_PROXIES entry: {entry}"))?;
        if net.prefix_len() == 0 {
            bail!("MUSTER_TRUSTED_PROXIES must not trust every address ({entry})");
        }
        proxies.push(net.trunc());
    }
    Ok(proxies)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_audio_kbps_defaults_to_every_preset_and_keeps_to_opus() {
        assert_eq!(parse_max_audio_kbps(None).unwrap(), 256);
        assert_eq!(parse_max_audio_kbps(Some(" ")).unwrap(), 256);
        assert_eq!(parse_max_audio_kbps(Some("160")).unwrap(), 160);
        assert!(parse_max_audio_kbps(Some("8")).is_err());
        assert!(parse_max_audio_kbps(Some("600")).is_err());
        assert!(parse_max_audio_kbps(Some("fast")).is_err());
    }

    #[test]
    fn source_url_is_never_absent() {
        for unset in [None, Some(""), Some("  ")] {
            assert_eq!(
                parse_source_url(unset).unwrap().as_str(),
                DEFAULT_SOURCE_URL
            );
        }
        assert_eq!(
            parse_source_url(Some(" https://git.example.org/fork/tree/v1 "))
                .unwrap()
                .as_str(),
            "https://git.example.org/fork/tree/v1"
        );
        for bad in [
            "off",
            "javascript:alert(1)",
            "https://me:pw@git.example.org/fork",
        ] {
            assert!(parse_source_url(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn trusted_proxy_parsing() {
        assert!(parse_trusted_proxies("").unwrap().is_empty());
        let proxies = parse_trusted_proxies(" 127.0.0.1, 10.0.0.0/8 ,::1, fd00::/8").unwrap();
        assert_eq!(proxies.len(), 4);
        assert_eq!(proxies[0].to_string(), "127.0.0.1/32");
        assert!(parse_trusted_proxies("0.0.0.0/0").is_err());
        assert!(parse_trusted_proxies("::/0").is_err());
        assert!(parse_trusted_proxies("not-an-ip").is_err());
    }

    #[test]
    fn public_url_parsing() {
        assert_eq!(
            parse_public_url(" https://Muster.Example.org ")
                .unwrap()
                .as_str(),
            "https://muster.example.org/"
        );
        assert!(parse_public_url("https://muster.example.org:8443").is_ok());
        assert!(parse_public_url("http://127.0.0.1:8781").is_ok());
        for bad in [
            "http://muster.example.org",
            "https://muster.example.org/path",
            "https://muster.example.org/?q",
            "https://user@muster.example.org",
            "muster.example.org",
        ] {
            assert!(parse_public_url(bad).is_err(), "{bad}");
        }
    }
}
