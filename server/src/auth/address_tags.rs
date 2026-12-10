//! Address tags: a keyed hash of a sign-in address. The same address always
//! gives the same tag, so administrators can see which accounts share an
//! address and act on it, but a tag cannot be turned back into the address.
//! Each address also has a network tag for its /24 (IPv4) or /64 (IPv6), so
//! an action can cover someone whose address changes within that network.
//!
//! The key is 32 random bytes the server makes on first use and keeps in the
//! database; no API returns it.

use anyhow::{Result, anyhow};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use sqlx::{PgConnection, PgPool};
use std::net::IpAddr;
use uuid::Uuid;

/// Bytes kept of each HMAC: enough that unrelated addresses do not collide.
pub const TAG_BYTES: usize = 8;
pub type Tag = [u8; TAG_BYTES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tags {
    pub address: Tag,
    pub network: Tag,
}

/// IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) are the IPv4 address: a
/// dual-stack listener must not give one client two tags.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

fn mac(key: &[u8], domain: &[u8], data: &[u8]) -> Tag {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(domain);
    mac.update(b"\0");
    mac.update(data);
    let digest = mac.finalize().into_bytes();
    let mut tag = [0u8; TAG_BYTES];
    tag.copy_from_slice(&digest[..TAG_BYTES]);
    tag
}

/// The address and network tags of `ip` under `key`.
pub fn tags(key: &[u8], ip: IpAddr) -> Tags {
    match canonical(ip) {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            Tags {
                address: mac(key, b"address/v4", &octets),
                network: mac(key, b"network/v4/24", &octets[..3]),
            }
        }
        IpAddr::V6(v6) => {
            let octets = v6.octets();
            Tags {
                address: mac(key, b"address/v6", &octets),
                network: mac(key, b"network/v6/64", &octets[..8]),
            }
        }
    }
}

/// `IPv4` or `IPv6`, after the same mapping as the tags.
pub fn family(ip: IpAddr) -> &'static str {
    match canonical(ip) {
        IpAddr::V4(_) => "IPv4",
        IpAddr::V6(_) => "IPv6",
    }
}

/// A tag as administrators see it: four groups of four hex digits.
pub fn format(tag: &[u8]) -> String {
    let hex = hex::encode(tag);
    let groups: Vec<&str> = (0..hex.len())
        .step_by(4)
        .map(|start| &hex[start..(start + 4).min(hex.len())])
        .collect();
    groups.join("-")
}

/// Reads a tag as `format` writes it; dashes are optional, case is ignored.
pub fn parse(text: &str) -> Option<Tag> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != TAG_BYTES * 2 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut tag = [0u8; TAG_BYTES];
    hex::decode_to_slice(hex.to_ascii_lowercase(), &mut tag).ok()?;
    Some(tag)
}

/// The instance's tag key, made on first use. Concurrent first uses agree:
/// only one insert wins and every caller reads the stored key.
pub async fn key(conn: &mut PgConnection) -> Result<Vec<u8>> {
    let stored: Option<Vec<u8>> = sqlx::query_scalar("SELECT key FROM address_tag_key")
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(key) = stored {
        return Ok(key);
    }
    let mut fresh = vec![0u8; 32];
    getrandom::fill(&mut fresh).map_err(|error| anyhow!("Random source failed: {error}"))?;
    sqlx::query("INSERT INTO address_tag_key (key) VALUES ($1) ON CONFLICT (id) DO NOTHING")
        .bind(fresh)
        .execute(&mut *conn)
        .await?;
    Ok(sqlx::query_scalar("SELECT key FROM address_tag_key")
        .fetch_one(&mut *conn)
        .await?)
}

/// Tags active sessions that have an address but no tags: those from before
/// tags existed. Returns how many it tagged.
pub async fn tag_untagged_sessions(pool: &PgPool) -> Result<u64> {
    const BATCH: usize = 1000;
    let mut conn = pool.acquire().await?;
    let key = key(&mut conn).await?;
    let mut total = 0;
    loop {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, host(ip_address) FROM user_sessions
             WHERE address_tag IS NULL AND ip_address IS NOT NULL
               AND revoked_at IS NULL AND expires_at > now()
             LIMIT $1",
        )
        .bind(BATCH as i64)
        .fetch_all(&mut *conn)
        .await?;
        let fetched = rows.len();
        let mut tagged = 0;
        for (id, host) in rows {
            let Ok(ip) = host.parse::<IpAddr>() else {
                continue;
            };
            let tags = tags(&key, ip);
            tagged += sqlx::query(
                "UPDATE user_sessions SET address_tag = $2, network_tag = $3
                 WHERE id = $1 AND address_tag IS NULL",
            )
            .bind(id)
            .bind(&tags.address[..])
            .bind(&tags.network[..])
            .execute(&mut *conn)
            .await?
            .rows_affected();
        }
        total += tagged;
        if fetched < BATCH || tagged == 0 {
            return Ok(total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"0123456789abcdef0123456789abcdef";

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn same_address_same_tag() {
        assert_eq!(tags(KEY, ip("203.0.113.9")), tags(KEY, ip("203.0.113.9")));
        assert_ne!(
            tags(KEY, ip("203.0.113.9")).address,
            tags(KEY, ip("203.0.113.10")).address
        );
    }

    #[test]
    fn network_covers_the_slash_24_and_slash_64() {
        let one = tags(KEY, ip("203.0.113.9"));
        let neighbour = tags(KEY, ip("203.0.113.200"));
        let other = tags(KEY, ip("203.0.114.9"));
        assert_eq!(one.network, neighbour.network);
        assert_ne!(one.network, other.network);

        let six = tags(KEY, ip("2001:db8:1:2::1"));
        let six_neighbour = tags(KEY, ip("2001:db8:1:2:ffff::9"));
        let six_other = tags(KEY, ip("2001:db8:1:3::1"));
        assert_ne!(six.address, six_neighbour.address);
        assert_eq!(six.network, six_neighbour.network);
        assert_ne!(six.network, six_other.network);
    }

    #[test]
    fn mapped_ipv4_is_the_ipv4_address() {
        assert_eq!(
            tags(KEY, ip("::ffff:203.0.113.9")),
            tags(KEY, ip("203.0.113.9"))
        );
        assert_eq!(family(ip("::ffff:203.0.113.9")), "IPv4");
        assert_eq!(family(ip("2001:db8::1")), "IPv6");
    }

    #[test]
    fn address_and_network_tags_differ() {
        // Domain separation: a /24 tag is not the tag of any address.
        let tags = tags(KEY, ip("203.0.113.0"));
        assert_ne!(tags.address, tags.network);
    }

    #[test]
    fn key_changes_every_tag() {
        let other = b"fedcba9876543210fedcba9876543210";
        assert_ne!(tags(KEY, ip("203.0.113.9")), tags(other, ip("203.0.113.9")));
    }

    #[test]
    fn format_round_trips() {
        let tag = [0x7f, 0x3a, 0x91, 0xc2, 0x4b, 0xe7, 0x0a, 0x19];
        assert_eq!(format(&tag), "7f3a-91c2-4be7-0a19");
        assert_eq!(parse("7f3a-91c2-4be7-0a19"), Some(tag));
        assert_eq!(parse("7F3A91C24BE70A19"), Some(tag));
        for bad in [
            "",
            "7f3a-91c2-4be7",
            "7f3a-91c2-4be7-0a1g",
            "7f3a-91c2-4be7-0a19-00",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
