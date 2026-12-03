//! The parts of OpenID 2.0 that Steam uses, as a relying party in stateless
//! mode: build the sign-in address, check a positive assertion, and ask Steam
//! to confirm its signature (`check_authentication`, OpenID 2.0 §11.4.2).
//!
//! No signature is checked here: Steam checks its own. What this module
//! guarantees is that the assertion is for the expected return address and
//! endpoint, names a Steam identity, and covers every field we rely on with
//! Steam's signature, and that only Steam's fixed endpoint is ever asked.

use std::{collections::HashMap, time::Duration};

use reqwest::Url;

/// Steam's OpenID provider endpoint.
pub const STEAM_ENDPOINT: &str = "https://steamcommunity.com/openid/login";
const NS: &str = "http://specs.openid.net/auth/2.0";
const IDENTIFIER_SELECT: &str = "http://specs.openid.net/auth/2.0/identifier_select";
/// Fields the assertion must have Steam sign (OpenID 2.0 §10.1).
const MUST_SIGN: [&str; 6] = [
    "op_endpoint",
    "return_to",
    "response_nonce",
    "assoc_handle",
    "claimed_id",
    "identity",
];
/// Longest assertion query accepted from a client.
pub const MAX_ASSERTION_CHARS: usize = 4096;
const MAX_REPLY_BYTES: usize = 4096;

/// Why an assertion was refused. Messages are ours; nothing from the client
/// or Steam is echoed.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Malformed,
    NotPositive,
    WrongEndpoint,
    WrongReturnTo,
    NotSteamIdentity,
    UnsignedField,
    /// Steam did not confirm the signature.
    Rejected,
    /// Steam could not be asked.
    Unreachable,
}

impl Refused {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Malformed => "The Steam response is malformed",
            Self::NotPositive => "Steam did not sign you in",
            Self::WrongEndpoint => "The response is not from Steam",
            Self::WrongReturnTo => "The response was issued for a different sign-in",
            Self::NotSteamIdentity => "The response does not name a Steam account",
            Self::UnsignedField => "The response is not fully signed by Steam",
            Self::Rejected => "Steam did not confirm the sign-in",
            Self::Unreachable => "Steam could not be reached; try again shortly",
        }
    }
}

/// The address to send the user to. `return_to` already carries the state.
pub fn sign_in_url(endpoint: &Url, return_to: &Url) -> Url {
    let realm = format!("{}/", return_to.origin().ascii_serialization());
    let mut url = endpoint.clone();
    url.query_pairs_mut()
        .append_pair("openid.ns", NS)
        .append_pair("openid.mode", "checkid_setup")
        .append_pair("openid.return_to", return_to.as_str())
        .append_pair("openid.realm", &realm)
        .append_pair("openid.identity", IDENTIFIER_SELECT)
        .append_pair("openid.claimed_id", IDENTIFIER_SELECT);
    url
}

/// Accepts a loopback return address for a desktop client (RFC 8252 §7.3):
/// `http://127.0.0.1:<port>/<path>` or `http://[::1]:<port>/<path>`, with an
/// explicit port and nothing else.
pub fn loopback_return_to(input: &str) -> Option<Url> {
    if input.len() > 150 {
        return None;
    }
    let url = Url::parse(input).ok()?;
    let host_ok = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
    let ok = url.scheme() == "http"
        && host_ok
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url
            .path()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
    ok.then_some(url)
}

/// The query parameter in `return_to` naming the server the sign-in is for.
/// Clients refuse a sign-in address whose `return_to` names any server but
/// the one they asked, so a malicious server cannot relay another server's
/// sign-in to them.
pub const SERVER_PARAM: &str = "muster_server";
/// The query parameter that carries an attempt's state in `return_to`.
pub const STATE_PARAM: &str = "muster_state";

/// `return_to` with the server's origin and the attempt's state appended,
/// exactly as Steam must echo it.
pub fn bound(return_to: &Url, server: &str, state: &str) -> Url {
    let mut url = return_to.clone();
    url.query_pairs_mut()
        .append_pair(SERVER_PARAM, server)
        .append_pair(STATE_PARAM, state);
    url
}

/// A parsed assertion: the client's copy of the query Steam redirected to.
pub struct Assertion {
    fields: HashMap<String, String>,
}

impl Assertion {
    /// Parses the query string (with or without a leading `?`). Only
    /// `openid.*` fields are kept; a repeated field is malformed.
    pub fn parse(query: &str) -> Result<Self, Refused> {
        let query = query.strip_prefix('?').unwrap_or(query);
        if query.len() > MAX_ASSERTION_CHARS {
            return Err(Refused::Malformed);
        }
        let url = Url::parse(&format!("http://assertion.invalid/?{query}"))
            .map_err(|_| Refused::Malformed)?;
        let mut fields = HashMap::new();
        for (key, value) in url.query_pairs() {
            if let Some(name) = key.strip_prefix("openid.")
                && fields.insert(name.to_owned(), value.into_owned()).is_some()
            {
                return Err(Refused::Malformed);
            }
        }
        Ok(Self { fields })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }

    /// The state token from the signed `return_to`, to find the attempt.
    pub fn state(&self) -> Option<String> {
        let return_to = Url::parse(self.get("return_to")?).ok()?;
        let mut states = return_to
            .query_pairs()
            .filter(|(key, _)| key == STATE_PARAM)
            .map(|(_, value)| value.into_owned());
        let state = states.next()?;
        states.next().is_none().then_some(state)
    }

    /// Everything that can be checked without Steam. Returns the SteamID the
    /// assertion claims.
    pub fn check(&self, endpoint: &Url, expected_return_to: &Url) -> Result<i64, Refused> {
        if self.get("ns") != Some(NS) {
            return Err(Refused::Malformed);
        }
        if self.get("mode") != Some("id_res") {
            return Err(Refused::NotPositive);
        }
        if self.get("op_endpoint") != Some(endpoint.as_str()) {
            return Err(Refused::WrongEndpoint);
        }
        if self.get("return_to") != Some(expected_return_to.as_str()) {
            return Err(Refused::WrongReturnTo);
        }
        let claimed = self.get("claimed_id").ok_or(Refused::NotSteamIdentity)?;
        if self.get("identity") != Some(claimed) {
            return Err(Refused::NotSteamIdentity);
        }
        let steam_id = steam_id(claimed).ok_or(Refused::NotSteamIdentity)?;
        let signed: Vec<&str> = self.get("signed").unwrap_or("").split(',').collect();
        let complete = MUST_SIGN
            .iter()
            .all(|field| signed.contains(field) && self.get(field).is_some_and(|v| !v.is_empty()))
            && self.get("sig").is_some_and(|sig| !sig.is_empty());
        if !complete {
            return Err(Refused::UnsignedField);
        }
        Ok(steam_id)
    }

    /// The `check_authentication` request body: the assertion verbatim,
    /// with the mode changed (OpenID 2.0 §11.4.2.1).
    fn verification_body(&self) -> String {
        let mut keys: Vec<&String> = self.fields.keys().collect();
        keys.sort();
        let mut url = Url::parse("http://body.invalid/").expect("static URL");
        {
            let mut pairs = url.query_pairs_mut();
            for key in keys {
                let value = if key == "mode" {
                    "check_authentication"
                } else {
                    &self.fields[key]
                };
                pairs.append_pair(&format!("openid.{key}"), value);
            }
        }
        url.query().unwrap_or("").to_owned()
    }

    /// Asks Steam whether it issued this assertion. Only `endpoint`, never an
    /// address taken from the assertion, is contacted.
    pub async fn confirm(&self, client: &reqwest::Client, endpoint: &Url) -> Result<(), Refused> {
        let mut response = client
            .post(endpoint.clone())
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(self.verification_body())
            .send()
            .await
            .map_err(|_| Refused::Unreachable)?;
        if !response.status().is_success() {
            return Err(Refused::Unreachable);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Refused::Unreachable)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_REPLY_BYTES {
                return Err(Refused::Unreachable);
            }
        }
        if is_valid(&String::from_utf8_lossy(&body)) {
            Ok(())
        } else {
            Err(Refused::Rejected)
        }
    }
}

/// The SteamID in a Steam claimed identifier.
fn steam_id(claimed: &str) -> Option<i64> {
    let digits = claimed
        .strip_prefix("https://steamcommunity.com/openid/id/")
        .or_else(|| claimed.strip_prefix("http://steamcommunity.com/openid/id/"))?;
    (digits.len() == 17 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|id: &i64| *id > 0)
}

/// Reads a key-value form reply (OpenID 2.0 §5.1.1) for `is_valid:true`.
fn is_valid(reply: &str) -> bool {
    let mut ns = false;
    let mut valid = None;
    for line in reply.lines() {
        match line.split_once(':') {
            Some(("ns", value)) => ns = value == NS,
            Some(("is_valid", value)) => {
                if valid.is_some() {
                    return false;
                }
                valid = Some(value == "true");
            }
            _ => {}
        }
    }
    ns && valid == Some(true)
}

/// The HTTP client for `check_authentication`: short timeouts, no redirects.
pub fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("muster/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "76561197960287930";

    fn endpoint() -> Url {
        Url::parse(STEAM_ENDPOINT).unwrap()
    }

    fn return_to() -> Url {
        bound(
            &loopback_return_to("http://127.0.0.1:53682/steam").unwrap(),
            "https://muster.example.org",
            "abc",
        )
    }

    fn assertion(edit: impl FnOnce(&mut Vec<(String, String)>)) -> Assertion {
        let claimed = format!("https://steamcommunity.com/openid/id/{ID}");
        let mut fields: Vec<(String, String)> = [
            ("ns", NS),
            ("mode", "id_res"),
            ("op_endpoint", STEAM_ENDPOINT),
            ("claimed_id", &claimed),
            ("identity", &claimed),
            ("return_to", return_to().as_str()),
            ("response_nonce", "2026-12-03T10:00:00Zabc"),
            ("assoc_handle", "1234567890"),
            (
                "signed",
                "signed,op_endpoint,claimed_id,identity,return_to,response_nonce,assoc_handle",
            ),
            ("sig", "c2lnbmF0dXJl"),
        ]
        .into_iter()
        .map(|(k, v)| (format!("openid.{k}"), v.to_owned()))
        .collect();
        edit(&mut fields);
        let mut url = Url::parse("http://x/").unwrap();
        url.query_pairs_mut().extend_pairs(fields);
        Assertion::parse(url.query().unwrap()).unwrap()
    }

    fn set(fields: &mut [(String, String)], key: &str, value: &str) {
        fields
            .iter_mut()
            .find(|(k, _)| k == &format!("openid.{key}"))
            .unwrap()
            .1 = value.to_owned();
    }

    #[test]
    fn accepts_a_well_formed_assertion() {
        let a = assertion(|_| {});
        assert_eq!(a.check(&endpoint(), &return_to()), Ok(ID.parse().unwrap()));
        assert_eq!(a.state().as_deref(), Some("abc"));
    }

    #[test]
    fn refuses_each_broken_rule() {
        type Edit = fn(&mut Vec<(String, String)>);
        let cases: [(Edit, Refused); 11] = [
            (
                |f| set(f, "ns", "http://openid.net/signon/1.1"),
                Refused::Malformed,
            ),
            (|f| set(f, "mode", "cancel"), Refused::NotPositive),
            (
                |f| set(f, "op_endpoint", "https://evil.example/openid/login"),
                Refused::WrongEndpoint,
            ),
            (
                |f| {
                    set(
                        f,
                        "return_to",
                        "http://127.0.0.1:53682/steam?muster_state=other",
                    )
                },
                Refused::WrongReturnTo,
            ),
            (
                |f| {
                    set(
                        f,
                        "return_to",
                        "http://127.0.0.1:53682/steam?muster_server=https%3A%2F%2Fother.example&muster_state=abc",
                    )
                },
                Refused::WrongReturnTo,
            ),
            (
                |f| {
                    set(
                        f,
                        "identity",
                        "https://steamcommunity.com/openid/id/76561197960287931",
                    )
                },
                Refused::NotSteamIdentity,
            ),
            (
                |f| {
                    let other = "https://evil.example/openid/id/76561197960287930";
                    set(f, "claimed_id", other);
                    set(f, "identity", other);
                },
                Refused::NotSteamIdentity,
            ),
            (
                |f| {
                    let short = "https://steamcommunity.com/openid/id/123";
                    set(f, "claimed_id", short);
                    set(f, "identity", short);
                },
                Refused::NotSteamIdentity,
            ),
            (
                |f| set(f, "signed", "op_endpoint,claimed_id,identity,return_to"),
                Refused::UnsignedField,
            ),
            (|f| set(f, "sig", ""), Refused::UnsignedField),
            (|f| set(f, "response_nonce", ""), Refused::UnsignedField),
        ];
        for (edit, expected) in cases {
            assert_eq!(
                assertion(edit).check(&endpoint(), &return_to()),
                Err(expected)
            );
        }
        assert!(matches!(
            Assertion::parse("openid.mode=id_res&openid.mode=id_res"),
            Err(Refused::Malformed)
        ));
        assert!(matches!(
            Assertion::parse(&"a".repeat(MAX_ASSERTION_CHARS + 1)),
            Err(Refused::Malformed)
        ));
    }

    #[test]
    fn verification_body_changes_only_the_mode() {
        let body = assertion(|_| {}).verification_body();
        let parsed = Assertion::parse(&body).unwrap();
        assert_eq!(parsed.get("mode"), Some("check_authentication"));
        assert_eq!(parsed.get("sig"), Some("c2lnbmF0dXJl"));
        assert_eq!(parsed.get("return_to"), Some(return_to().as_str()));
        assert_eq!(parsed.fields.len(), 10);
    }

    #[test]
    fn reads_only_an_unambiguous_positive_reply() {
        assert!(is_valid(&format!("ns:{NS}\nis_valid:true\n")));
        assert!(!is_valid(&format!("ns:{NS}\nis_valid:false\n")));
        assert!(!is_valid("is_valid:true\n"));
        assert!(!is_valid(&format!(
            "ns:{NS}\nis_valid:true\nis_valid:false\n"
        )));
        assert!(!is_valid(&format!("ns:{NS}\nis_valid: true\n")));
    }

    #[test]
    fn accepts_only_loopback_return_addresses() {
        for ok in [
            "http://127.0.0.1:53682/steam",
            "http://127.0.0.1:1024",
            "http://[::1]:8080/cb",
        ] {
            assert!(loopback_return_to(ok).is_some(), "{ok}");
        }
        for bad in [
            "https://127.0.0.1:53682/",
            "http://localhost:53682/",
            "http://127.0.0.1/steam",
            "http://10.0.0.1:53682/",
            "http://evil.example:53682/",
            "http://user@127.0.0.1:53682/",
            "http://127.0.0.1:53682/?x=1",
            "http://127.0.0.1:53682/#x",
            "http://127.0.0.1:53682/a%20b",
            "not a url",
        ] {
            assert!(loopback_return_to(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn sign_in_url_names_the_loopback_realm() {
        let url = sign_in_url(&endpoint(), &return_to());
        let pairs: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(pairs["openid.mode"], "checkid_setup");
        assert_eq!(pairs["openid.realm"], "http://127.0.0.1:53682/");
        assert_eq!(pairs["openid.return_to"], return_to().as_str());
        let named: HashMap<_, _> = Url::parse(&pairs["openid.return_to"])
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(named[SERVER_PARAM], "https://muster.example.org");
        assert!(url.as_str().starts_with(STEAM_ENDPOINT));
    }
}
