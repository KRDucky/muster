//! OBS ingest over WHIP (RFC 9725, Backend 13, MEDIA.md §12).
//!
//! A member makes a stream key for a community. OBS (or any WHIP client)
//! posts its SDP offer to `/api/v1/media/whip` with the key as its bearer
//! token, and its stream becomes the member's screen share, with its sound
//! as the screen's sound, in the voice channel they are in: routed, limited
//! and taken down exactly like a screen shared from the app. Only an
//! instance whose owner turned it on (`MUSTER_MEDIA_OBS_INGEST`) accepts it.
//!
//! mediasoup speaks RTP parameters, not SDP, so this module reads the offer
//! into a producer's parameters per media section and writes the answer from
//! the transport's ICE and DTLS parameters. It accepts what WHIP clients
//! send: one audio and one video section, bundled, sending; the video in one
//! stream, or as simulcast by `rid` or by SSRC.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, post},
};
use futures_util::FutureExt;
use mediasoup::prelude::*;
use mediasoup::types::{
    data_structures::{DtlsState, IceState},
    rtp_parameters::{RtpCodecCapabilityFinalized, RtpCodecParametersParametersValue},
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Source, allowed, media_unavailable, transport_id};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::{Authenticated, BearerToken},
};

/// Largest offer accepted. OBS's and FFmpeg's are about 1–2 KiB, a
/// browser's with simulcast about 5 KiB.
const MAX_OFFER_BYTES: usize = 16 * 1024;

/// Where WHIP clients post their offer.
const ENDPOINT: &str = "/api/v1/media/whip";

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/media/communities/{id}/ingest",
            post(create_key).delete(delete_key),
        )
        // An offer with many candidates outgrows the usual 8 KiB body limit;
        // `publish` refuses anything over `MAX_OFFER_BYTES` itself.
        .route(
            ENDPOINT,
            post(publish).layer(DefaultBodyLimit::max(MAX_OFFER_BYTES + 1)),
        )
        .route("/api/v1/media/whip/{id}", delete(unpublish))
}

/// The DTLS role an offer asks for (`a=setup`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setup {
    Active,
    Passive,
    Actpass,
}

/// ICE and DTLS attributes, at session level or on a media section.
#[derive(Clone, Debug, Default)]
struct Connection {
    ice_ufrag: Option<String>,
    ice_pwd: Option<String>,
    /// Hash function and value.
    fingerprint: Option<(String, String)>,
    setup: Option<Setup>,
}

impl Connection {
    /// `self`, with what it lacks taken from `session`.
    fn or(&self, session: &Connection) -> Connection {
        Connection {
            ice_ufrag: self.ice_ufrag.clone().or(session.ice_ufrag.clone()),
            ice_pwd: self.ice_pwd.clone().or(session.ice_pwd.clone()),
            fingerprint: self.fingerprint.clone().or(session.fingerprint.clone()),
            setup: self.setup.or(session.setup),
        }
    }
}

/// `a=rtpmap`: encoding name, clock rate and channels.
#[derive(Clone, Debug)]
struct Rtpmap {
    name: String,
    clock_rate: u32,
    channels: Option<u8>,
}

/// `a=rid`: an identifier and the size it is limited to, if given.
#[derive(Clone, Debug)]
struct Rid {
    id: String,
    send: bool,
    max_width: Option<u32>,
    max_height: Option<u32>,
}

/// One `m=` section of an offer.
#[derive(Clone, Debug)]
struct Section {
    kind: MediaKind,
    formats: Vec<u8>,
    mid: Option<String>,
    /// `sendonly`, `sendrecv`, `recvonly` or `inactive`; `sendrecv` if
    /// unstated.
    direction: &'static str,
    rtpmap: BTreeMap<u8, Rtpmap>,
    fmtp: BTreeMap<u8, String>,
    /// Payload type (`None` for `*`) and feedback.
    feedback: Vec<(Option<u8>, String)>,
    extmap: Vec<(u8, String)>,
    rids: Vec<Rid>,
    /// The `send` list of `a=simulcast`.
    simulcast: Option<Vec<String>>,
    /// The simulcast streams offered paused (`~rid`).
    paused: Vec<String>,
    /// SSRC, attribute and value.
    ssrcs: Vec<(u32, String, String)>,
    /// Semantics and SSRCs.
    groups: Vec<(String, Vec<u32>)>,
    rtcp_rsize: bool,
    connection: Connection,
}

/// A WHIP client's SDP offer, as far as this module reads it.
#[derive(Clone, Debug)]
pub(crate) struct Offer {
    bundle: Vec<String>,
    sections: Vec<Section>,
    connection: Connection,
}

/// A 400 with `reason`, for offers this server cannot take.
fn unacceptable(reason: impl Into<String>) -> ApiError {
    let reason = reason.into();
    tracing::debug!(%reason, "WHIP offer refused");
    ApiError::new(StatusCode::BAD_REQUEST, "offer_rejected", reason)
}

fn number<T: std::str::FromStr>(value: &str, what: &str) -> Result<T, String> {
    value
        .trim()
        .parse()
        .map_err(|_| format!("Unreadable {what}: {value}"))
}

impl Offer {
    /// Reads an offer, refusing anything malformed rather than guessing.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let mut session = Connection::default();
        let mut bundle = Vec::new();
        let mut sections: Vec<Section> = Vec::new();
        for line in text.lines() {
            let line = line.trim_end();
            if line.is_empty() {
                continue;
            }
            let Some((kind, value)) = line.split_once('=') else {
                return Err(format!("Not an SDP line: {line}"));
            };
            match kind {
                "m" => sections.push(Self::section(value)?),
                "a" => {
                    let (name, value) = match value.split_once(':') {
                        Some((name, value)) => (name, Some(value)),
                        None => (value, None),
                    };
                    match sections.last_mut() {
                        Some(section) => section.attribute(name, value)?,
                        None => {
                            if name == "group"
                                && let Some(rest) = value.and_then(|v| v.strip_prefix("BUNDLE"))
                            {
                                bundle = rest.split_whitespace().map(str::to_owned).collect();
                            } else {
                                connection_attribute(&mut session, name, value)?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if sections.is_empty() {
            return Err("The offer has no media".into());
        }
        Ok(Self {
            bundle,
            sections,
            connection: session,
        })
    }

    /// Starts a section from its `m=` line.
    fn section(value: &str) -> Result<Section, String> {
        let mut parts = value.split_whitespace();
        let kind = match parts.next() {
            Some("audio") => MediaKind::Audio,
            Some("video") => MediaKind::Video,
            other => {
                return Err(format!(
                    "Only audio and video are accepted, not {}",
                    other.unwrap_or("nothing")
                ));
            }
        };
        let _port = parts.next();
        match parts.next() {
            Some("UDP/TLS/RTP/SAVPF") => {}
            other => {
                return Err(format!(
                    "Only UDP/TLS/RTP/SAVPF is accepted, not {}",
                    other.unwrap_or("nothing")
                ));
            }
        }
        let formats = parts
            .map(|format| number::<u8>(format, "payload type"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Section {
            kind,
            formats,
            mid: None,
            direction: "sendrecv",
            rtpmap: BTreeMap::new(),
            fmtp: BTreeMap::new(),
            feedback: Vec::new(),
            extmap: Vec::new(),
            rids: Vec::new(),
            simulcast: None,
            paused: Vec::new(),
            ssrcs: Vec::new(),
            groups: Vec::new(),
            rtcp_rsize: false,
            connection: Connection::default(),
        })
    }
}

/// Reads an ICE or DTLS attribute into `connection`; ignores others.
fn connection_attribute(
    connection: &mut Connection,
    name: &str,
    value: Option<&str>,
) -> Result<(), String> {
    let value = value.map(str::trim);
    match (name, value) {
        ("ice-ufrag", Some(value)) => connection.ice_ufrag = Some(value.to_owned()),
        ("ice-pwd", Some(value)) => connection.ice_pwd = Some(value.to_owned()),
        ("fingerprint", Some(value)) => {
            let (hash, value) = value
                .split_once(' ')
                .ok_or_else(|| format!("Unreadable fingerprint: {value}"))?;
            connection.fingerprint = Some((hash.to_ascii_lowercase(), value.trim().to_owned()));
        }
        ("setup", Some(value)) => {
            connection.setup = Some(match value {
                "active" => Setup::Active,
                "passive" => Setup::Passive,
                "actpass" => Setup::Actpass,
                other => return Err(format!("Unknown setup: {other}")),
            });
        }
        _ => {}
    }
    Ok(())
}

impl Section {
    fn attribute(&mut self, name: &str, value: Option<&str>) -> Result<(), String> {
        let Some(value) = value.map(str::trim) else {
            match name {
                "sendonly" => self.direction = "sendonly",
                "sendrecv" => self.direction = "sendrecv",
                "recvonly" => self.direction = "recvonly",
                "inactive" => self.direction = "inactive",
                "rtcp-rsize" => self.rtcp_rsize = true,
                _ => {}
            }
            return Ok(());
        };
        let (first, rest) = match value.split_once(' ') {
            Some((first, rest)) => (first, rest.trim()),
            None => (value, ""),
        };
        match name {
            "mid" => self.mid = Some(value.to_owned()),
            "rtpmap" => {
                let payload_type = number(first, "payload type")?;
                let mut parts = rest.split('/');
                let name = parts.next().unwrap_or_default().to_owned();
                let clock_rate = number(parts.next().unwrap_or_default(), "clock rate")?;
                let channels = parts
                    .next()
                    .map(|channels| number(channels, "channel count"))
                    .transpose()?;
                self.rtpmap.insert(
                    payload_type,
                    Rtpmap {
                        name,
                        clock_rate,
                        channels,
                    },
                );
            }
            "fmtp" => {
                self.fmtp
                    .insert(number(first, "payload type")?, rest.to_owned());
            }
            "rtcp-fb" => {
                let payload_type = match first {
                    "*" => None,
                    other => Some(number(other, "payload type")?),
                };
                self.feedback.push((payload_type, rest.to_owned()));
            }
            "extmap" => {
                // `id[/direction] uri [attributes]`.
                let id = first.split('/').next().unwrap_or_default();
                let uri = rest.split_whitespace().next().unwrap_or_default();
                self.extmap
                    .push((number(id, "header extension id")?, uri.to_owned()));
            }
            "rid" => {
                let mut parts = rest.split_whitespace();
                let send = parts.next() == Some("send");
                let mut rid = Rid {
                    id: first.to_owned(),
                    send,
                    max_width: None,
                    max_height: None,
                };
                for restriction in parts.next().unwrap_or_default().split(';') {
                    match restriction.split_once('=') {
                        Some(("max-width", width)) => {
                            rid.max_width = Some(number(width, "max-width")?);
                        }
                        Some(("max-height", height)) => {
                            rid.max_height = Some(number(height, "max-height")?);
                        }
                        _ => {}
                    }
                }
                self.rids.push(rid);
            }
            "simulcast" => {
                let mut parts = value.split_whitespace();
                while let Some(direction) = parts.next() {
                    let list = parts.next().unwrap_or_default();
                    if direction == "send" {
                        // `a;b,c;~d`: each stream's first alternative,
                        // paused ones included and noted.
                        let first: Vec<&str> = list
                            .split(';')
                            .filter_map(|stream| stream.split(',').next())
                            .collect();
                        self.paused = first
                            .iter()
                            .filter_map(|rid| rid.strip_prefix('~'))
                            .filter(|rid| !rid.is_empty())
                            .map(str::to_owned)
                            .collect();
                        self.simulcast = Some(
                            first
                                .iter()
                                .map(|rid| rid.trim_start_matches('~').to_owned())
                                .filter(|rid| !rid.is_empty())
                                .collect(),
                        );
                    }
                }
            }
            "ssrc" => {
                let (attribute, value) = rest.split_once(':').unwrap_or((rest, ""));
                self.ssrcs.push((
                    number(first, "SSRC")?,
                    attribute.to_owned(),
                    value.to_owned(),
                ));
            }
            "ssrc-group" => {
                let ssrcs = rest
                    .split_whitespace()
                    .map(|ssrc| number(ssrc, "SSRC"))
                    .collect::<Result<Vec<u32>, _>>()?;
                self.groups.push((first.to_owned(), ssrcs));
            }
            _ => connection_attribute(&mut self.connection, name, Some(value))?,
        }
        Ok(())
    }

    /// `a=fmtp` parameters of `payload_type`, by name.
    fn parameters(&self, payload_type: u8) -> BTreeMap<String, String> {
        self.fmtp
            .get(&payload_type)
            .map(|fmtp| {
                fmtp.split(';')
                    .filter_map(|pair| pair.split_once('='))
                    .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn has_extension(&self, uri: RtpHeaderExtensionUri) -> bool {
        self.extmap
            .iter()
            .any(|(_, offered)| offered == uri.as_str())
    }
}

/// An H.264 profile, from the first two bytes of `profile-level-id`, as
/// mediasoup and libwebrtc tell them apart: producers and the router must
/// agree on it.
fn h264_profile(profile_level_id: &str) -> Option<&'static str> {
    let bytes = hex::decode(profile_level_id).ok()?;
    let [idc, iop, _level] = bytes[..] else {
        return None;
    };
    // Profile idc, constraint flags that must be set and those that must
    // not, per profile (RFC 6184 and libwebrtc's table).
    const PROFILES: &[(u8, u8, u8, &str)] = &[
        (0x42, 0b0100_0000, 0b0000_1111, "constrained-baseline"),
        (0x4d, 0b1000_0000, 0b0000_1111, "constrained-baseline"),
        (0x58, 0b1100_0000, 0b0000_1111, "constrained-baseline"),
        (0x42, 0b0000_0000, 0b0100_1111, "baseline"),
        (0x58, 0b1000_0000, 0b0100_1111, "baseline"),
        (0x4d, 0b0000_0000, 0b1010_1111, "main"),
        (0x64, 0b0000_0000, 0b1111_1111, "high"),
        (0x64, 0b0000_1100, 0b1111_0011, "constrained-high"),
    ];
    PROFILES
        .iter()
        .find(|(profile_idc, set, unset, _)| {
            idc == *profile_idc && iop & set == *set && iop & unset == 0
        })
        .map(|(.., name)| *name)
}

/// A codec parameter's value as mediasoup's clients write it: a number
/// when it is one.
fn parameter_value(value: &str) -> Value {
    match value.parse::<u32>() {
        Ok(number) if !value.starts_with('0') || value == "0" => number.into(),
        _ => value.into(),
    }
}

fn router_parameter(codec: &RtpCodecCapabilityFinalized, key: &str) -> Option<String> {
    codec.parameters().get(key).map(|value| match value {
        RtpCodecParametersParametersValue::String(text) => text.to_string(),
        RtpCodecParametersParametersValue::Number(number) => number.to_string(),
    })
}

/// Whether the router can take `offered` (with its `parameters`) as a
/// producer's codec, by mediasoup's rules: same type, clock rate and
/// channels, and for H.264 the same packetization mode and profile.
fn router_takes(
    kind: MediaKind,
    offered: &Rtpmap,
    parameters: &BTreeMap<String, String>,
    codec: &RtpCodecCapabilityFinalized,
) -> bool {
    let (mime_type, channels) = match codec {
        RtpCodecCapabilityFinalized::Audio {
            mime_type,
            channels,
            ..
        } => (mime_type.as_str(), Some(channels.get())),
        RtpCodecCapabilityFinalized::Video { mime_type, .. } => (mime_type.as_str(), None),
    };
    let prefix = match kind {
        MediaKind::Audio => "audio/",
        MediaKind::Video => "video/",
    };
    let same_type = mime_type
        .strip_prefix(prefix)
        .is_some_and(|name| name.eq_ignore_ascii_case(&offered.name));
    if !same_type
        || codec.clock_rate().get() != offered.clock_rate
        || (kind == MediaKind::Audio && channels != Some(offered.channels.unwrap_or(1)))
    {
        return false;
    }
    if offered.name.eq_ignore_ascii_case("H264") {
        let offered_mode = parameters
            .get("packetization-mode")
            .map_or("0", String::as_str);
        let router_mode = router_parameter(codec, "packetization-mode");
        let offered_profile = h264_profile(
            parameters
                .get("profile-level-id")
                .map_or("42e01f", String::as_str),
        );
        let router_profile = router_parameter(codec, "profile-level-id")
            .as_deref()
            .and_then(h264_profile);
        return router_mode.as_deref().unwrap_or("0") == offered_mode
            && offered_profile.is_some()
            && offered_profile == router_profile;
    }
    true
}

/// Feedback the server acts on, so worth keeping in a producer's codec.
const FEEDBACK: &[&str] = &["nack", "nack pli", "ccm fir", "goog-remb", "transport-cc"];

/// What one section becomes: the producer to make and what to answer.
#[derive(Clone, Debug)]
pub(crate) struct Planned {
    pub(crate) source: Source,
    pub(crate) parameters: RtpParameters,
    section: Section,
    payload_type: u8,
    rtx: Option<u8>,
    feedback: Vec<String>,
    extensions: Vec<(u8, String)>,
    rids: Vec<String>,
}

/// An accepted offer: the producers to make, and the client's DTLS
/// parameters to connect with.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) sections: Vec<Planned>,
    pub(crate) remote: DtlsParameters,
    /// The `a=setup` to answer with.
    setup: &'static str,
}

impl Offer {
    /// The producers this offer makes on a router with `capabilities`, or
    /// why it cannot.
    pub(crate) fn plan(&self, capabilities: &RtpCapabilitiesFinalized) -> ApiResult<Plan> {
        if self.sections.len() > 2
            || self
                .sections
                .iter()
                .filter(|s| s.kind == MediaKind::Video)
                .count()
                > 1
            || self
                .sections
                .iter()
                .filter(|s| s.kind == MediaKind::Audio)
                .count()
                > 1
        {
            return Err(unacceptable("At most one audio and one video section"));
        }
        let first = self.sections[0].connection.or(&self.connection);
        let mut mids = Vec::new();
        for section in &self.sections {
            let connection = section.connection.or(&self.connection);
            if connection.ice_ufrag.is_none()
                || connection.ice_pwd.is_none()
                || connection.fingerprint.is_none()
            {
                return Err(unacceptable(
                    "ICE credentials and a fingerprint are required",
                ));
            }
            if connection.ice_ufrag != first.ice_ufrag
                || connection.fingerprint != first.fingerprint
            {
                return Err(unacceptable("Sections must share one transport"));
            }
            let mid = section
                .mid
                .clone()
                .ok_or_else(|| unacceptable("Each section needs a mid"))?;
            if self.sections.len() > 1 && !self.bundle.contains(&mid) {
                return Err(unacceptable("Sections must be bundled"));
            }
            if mids.contains(&mid) {
                return Err(unacceptable("Each section needs its own mid"));
            }
            mids.push(mid);
        }
        let (hash, value) = first.fingerprint.clone().expect("checked");
        let (role, setup) = match first.setup.unwrap_or(Setup::Actpass) {
            Setup::Actpass | Setup::Active => ("client", "passive"),
            Setup::Passive => ("server", "active"),
        };
        let remote: DtlsParameters = serde_json::from_value(json!({
            "role": role,
            "fingerprints": [{ "algorithm": hash, "value": value }],
        }))
        .map_err(|_| unacceptable("Unreadable fingerprint"))?;
        let sections = self
            .sections
            .iter()
            .map(|section| plan_section(section, capabilities))
            .collect::<ApiResult<Vec<_>>>()?;
        Ok(Plan {
            sections,
            remote,
            setup,
        })
    }
}

fn plan_section(section: &Section, capabilities: &RtpCapabilitiesFinalized) -> ApiResult<Planned> {
    if !matches!(section.direction, "sendonly" | "sendrecv") {
        return Err(unacceptable("Sections must send"));
    }
    let source = match section.kind {
        MediaKind::Audio => Source::ScreenAudio,
        MediaKind::Video => Source::Screen,
    };
    // The client's first choice the router takes.
    let (payload_type, rtpmap, parameters) = section
        .formats
        .iter()
        .filter_map(|pt| Some((*pt, section.rtpmap.get(pt)?, section.parameters(*pt))))
        .find(|(_, rtpmap, parameters)| {
            capabilities
                .codecs
                .iter()
                .filter(|codec| !codec.is_rtx())
                .any(|codec| router_takes(section.kind, rtpmap, parameters, codec))
        })
        .ok_or_else(|| {
            unacceptable(match section.kind {
                MediaKind::Audio => "No audio codec this server takes (Opus)",
                MediaKind::Video => "No video codec this server takes (H.264, VP8 or AV1)",
            })
        })?;
    let rtx = (section.kind == MediaKind::Video)
        .then(|| {
            section.formats.iter().copied().find(|pt| {
                section
                    .rtpmap
                    .get(pt)
                    .is_some_and(|map| map.name.eq_ignore_ascii_case("rtx"))
                    && section.parameters(*pt).get("apt") == Some(&payload_type.to_string())
            })
        })
        .flatten();
    let feedback: Vec<String> = section
        .feedback
        .iter()
        .filter(|(pt, _)| pt.is_none_or(|pt| pt == payload_type))
        .map(|(_, feedback)| feedback.clone())
        .filter(|feedback| FEEDBACK.contains(&feedback.as_str()))
        .collect();
    let extensions: Vec<(u8, String)> = section
        .extmap
        .iter()
        .filter(|(_, uri)| uri.parse::<RtpHeaderExtensionUri>().is_ok())
        .cloned()
        .collect();
    let mut codecs = vec![json!({
        "mimeType": format!(
            "{}/{}",
            match section.kind {
                MediaKind::Audio => "audio",
                MediaKind::Video => "video",
            },
            rtpmap.name
        ),
        "payloadType": payload_type,
        "clockRate": rtpmap.clock_rate,
        "parameters": parameters
            .iter()
            .map(|(key, value)| (key.clone(), parameter_value(value)))
            .collect::<serde_json::Map<_, _>>(),
        "rtcpFeedback": feedback
            .iter()
            .map(|feedback| {
                let (kind, parameter) = feedback.split_once(' ').unwrap_or((feedback, ""));
                json!({ "type": kind, "parameter": parameter })
            })
            .collect::<Vec<_>>(),
    })];
    if let Some(channels) = rtpmap.channels.filter(|_| section.kind == MediaKind::Audio) {
        codecs[0]["channels"] = channels.into();
    }
    if let Some(rtx) = rtx {
        codecs.push(json!({
            "mimeType": "video/rtx",
            "payloadType": rtx,
            "clockRate": 90_000,
            "parameters": { "apt": payload_type },
            "rtcpFeedback": [],
        }));
    }
    // mediasoup cannot switch an H.264 consumer between simulcast streams
    // once it forwards one, so H.264 is taken as one stream: the largest.
    let one_stream = section.kind == MediaKind::Video && rtpmap.name.eq_ignore_ascii_case("H264");
    let (encodings, rids) = encodings(section, rtx.is_some(), one_stream)?;
    let cname = section
        .ssrcs
        .iter()
        .find(|(_, attribute, _)| attribute == "cname")
        .map(|(.., cname)| cname.clone());
    let parameters: RtpParameters = serde_json::from_value(json!({
        "mid": section.mid,
        "codecs": codecs,
        "headerExtensions": extensions
            .iter()
            .map(|(id, uri)| json!({ "uri": uri, "id": id, "encrypt": false, "parameters": {} }))
            .collect::<Vec<_>>(),
        "encodings": encodings,
        "rtcp": { "cname": cname, "reducedSize": section.rtcp_rsize },
    }))
    .map_err(|error| unacceptable(format!("Unusable media parameters: {error}")))?;
    Ok(Planned {
        source,
        parameters,
        section: section.clone(),
        payload_type,
        rtx,
        feedback,
        extensions,
        rids,
    })
}

/// A section's encodings, lowest first as mediasoup counts layers, and the
/// `rid`s to answer: simulcast by `rid`, by SSRC (`a=ssrc-group:SIM`), or
/// one stream by SSRC. With `one_stream`, only the top simulcast stream is
/// taken (and answered, for `rid`s): the top one not offered paused.
fn encodings(
    section: &Section,
    rtx: bool,
    one_stream: bool,
) -> ApiResult<(Vec<Value>, Vec<String>)> {
    if let Some(list) = &section.simulcast {
        if section.kind != MediaKind::Video {
            return Err(unacceptable("Only video can be simulcast"));
        }
        if !section.has_extension(RtpHeaderExtensionUri::RtpStreamId) {
            return Err(unacceptable(
                "Simulcast by rid needs the rtp-stream-id header extension",
            ));
        }
        let mut rids = list
            .iter()
            .map(|id| {
                section
                    .rids
                    .iter()
                    .find(|rid| rid.id == *id && rid.send)
                    .ok_or_else(|| unacceptable(format!("Simulcast names an unknown rid: {id}")))
            })
            .collect::<ApiResult<Vec<_>>>()?;
        if rids.is_empty() || rids.len() > 4 {
            return Err(unacceptable("Simulcast needs one to four streams"));
        }
        // Without sizes the client's order stands; browsers list the
        // smallest first.
        if rids
            .iter()
            .all(|rid| rid.max_width.is_some() || rid.max_height.is_some())
        {
            rids.sort_by_key(|rid| (rid.max_height, rid.max_width));
        }
        if one_stream {
            // The largest stream the client sends from the start; a paused
            // one only when every stream is.
            let top = rids
                .iter()
                .rposition(|rid| !section.paused.contains(&rid.id))
                .unwrap_or(rids.len() - 1);
            rids = vec![rids[top]];
        }
        let ids: Vec<String> = rids.iter().map(|rid| rid.id.clone()).collect();
        return Ok((ids.iter().map(|id| json!({ "rid": id })).collect(), ids));
    }
    let repair = |ssrc: u32| {
        section
            .groups
            .iter()
            .find(|(semantics, ssrcs)| semantics == "FID" && ssrcs.first() == Some(&ssrc))
            .and_then(|(_, ssrcs)| ssrcs.get(1).copied())
    };
    let encoding = |ssrc: u32| match repair(ssrc).filter(|_| rtx) {
        Some(repair) => json!({ "ssrc": ssrc, "rtx": { "ssrc": repair } }),
        None => json!({ "ssrc": ssrc }),
    };
    if let Some((_, ssrcs)) = section
        .groups
        .iter()
        .find(|(semantics, _)| semantics == "SIM")
    {
        if ssrcs.is_empty() || ssrcs.len() > 4 {
            return Err(unacceptable("Simulcast needs one to four streams"));
        }
        let ssrcs = if one_stream {
            &ssrcs[ssrcs.len() - 1..]
        } else {
            &ssrcs[..]
        };
        return Ok((ssrcs.iter().copied().map(encoding).collect(), Vec::new()));
    }
    let first = section
        .groups
        .iter()
        .find(|(semantics, _)| semantics == "FID")
        .and_then(|(_, ssrcs)| ssrcs.first().copied())
        .or_else(|| section.ssrcs.first().map(|(ssrc, ..)| *ssrc))
        .ok_or_else(|| unacceptable("Each section needs an SSRC or simulcast rids"))?;
    Ok((vec![encoding(first)], Vec::new()))
}

/// The SDP answer to an accepted offer, for a transport with these ICE and
/// DTLS parameters. mediasoup is ICE-lite and never trickles, so every
/// candidate is in it.
pub(crate) fn answer(
    plan: &Plan,
    ice: &IceParameters,
    candidates: &[IceCandidate],
    dtls: &DtlsParameters,
) -> String {
    let fingerprint = dtls
        .fingerprints
        .iter()
        .filter_map(|fingerprint| serde_json::to_value(fingerprint).ok())
        .max_by_key(|fingerprint| fingerprint["algorithm"] == "sha-256")
        .unwrap_or_default();
    let mut sdp = String::new();
    // Writing to a String cannot fail.
    let mut line = |text: std::fmt::Arguments| {
        let _ = sdp.write_fmt(text);
        sdp.push_str("\r\n");
    };
    line(format_args!("v=0"));
    line(format_args!(
        "o=- {} 2 IN IP4 127.0.0.1",
        u64::from_be_bytes(Uuid::new_v4().as_bytes()[..8].try_into().expect("8 bytes")) >> 1
    ));
    line(format_args!("s=-"));
    line(format_args!("t=0 0"));
    line(format_args!("a=ice-lite"));
    let mids: Vec<&str> = plan
        .sections
        .iter()
        .filter_map(|planned| planned.section.mid.as_deref())
        .collect();
    line(format_args!("a=group:BUNDLE {}", mids.join(" ")));
    for planned in &plan.sections {
        let section = &planned.section;
        let kind = match section.kind {
            MediaKind::Audio => "audio",
            MediaKind::Video => "video",
        };
        let formats = match planned.rtx {
            Some(rtx) => format!("{} {rtx}", planned.payload_type),
            None => planned.payload_type.to_string(),
        };
        line(format_args!("m={kind} 7 UDP/TLS/RTP/SAVPF {formats}"));
        line(format_args!("c=IN IP4 127.0.0.1"));
        line(format_args!(
            "a=mid:{}",
            section.mid.as_deref().unwrap_or_default()
        ));
        line(format_args!("a=recvonly"));
        line(format_args!("a=ice-ufrag:{}", ice.username_fragment));
        line(format_args!("a=ice-pwd:{}", ice.password));
        line(format_args!(
            "a=fingerprint:{} {}",
            fingerprint["algorithm"].as_str().unwrap_or_default(),
            fingerprint["value"].as_str().unwrap_or_default()
        ));
        line(format_args!("a=setup:{}", plan.setup));
        line(format_args!("a=rtcp-mux"));
        if section.rtcp_rsize {
            line(format_args!("a=rtcp-rsize"));
        }
        let rtpmap = &section.rtpmap[&planned.payload_type];
        match rtpmap.channels.filter(|_| section.kind == MediaKind::Audio) {
            Some(channels) => line(format_args!(
                "a=rtpmap:{} {}/{}/{channels}",
                planned.payload_type, rtpmap.name, rtpmap.clock_rate
            )),
            None => line(format_args!(
                "a=rtpmap:{} {}/{}",
                planned.payload_type, rtpmap.name, rtpmap.clock_rate
            )),
        }
        if let Some(fmtp) = section.fmtp.get(&planned.payload_type) {
            line(format_args!("a=fmtp:{} {fmtp}", planned.payload_type));
        }
        for feedback in &planned.feedback {
            line(format_args!(
                "a=rtcp-fb:{} {feedback}",
                planned.payload_type
            ));
        }
        if let Some(rtx) = planned.rtx {
            line(format_args!("a=rtpmap:{rtx} rtx/90000"));
            line(format_args!("a=fmtp:{rtx} apt={}", planned.payload_type));
        }
        for (id, uri) in &planned.extensions {
            line(format_args!("a=extmap:{id} {uri}"));
        }
        if !planned.rids.is_empty() {
            for rid in &planned.rids {
                line(format_args!("a=rid:{rid} recv"));
            }
            line(format_args!("a=simulcast:recv {}", planned.rids.join(";")));
        }
        for candidate in candidates {
            let protocol = match candidate.protocol {
                Protocol::Udp => "udp",
                Protocol::Tcp => "tcp",
            };
            let tcp = if candidate.protocol == Protocol::Tcp {
                " tcptype passive"
            } else {
                ""
            };
            line(format_args!(
                "a=candidate:{} 1 {protocol} {} {} {} typ host{tcp}",
                candidate.foundation, candidate.priority, candidate.address, candidate.port
            ));
        }
        line(format_args!("a=end-of-candidates"));
    }
    sdp
}

fn ingest_disabled() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "ingest_disabled",
        "This server does not accept OBS ingest",
    )
}

fn key_hash(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

/// The member and community a stream key belongs to, while its member's
/// account is active. `401` otherwise.
async fn key_owner(state: &AppState, headers: &HeaderMap) -> ApiResult<(Uuid, Uuid)> {
    let BearerToken(key) = BearerToken::parse(headers).ok_or_else(ApiError::unauthorized)?;
    sqlx::query_as(
        "SELECT k.user_id, k.community_id FROM media_ingest_keys k
         JOIN users u ON u.id = k.user_id
         WHERE k.key_hash = $1 AND u.status = 'active'",
    )
    .bind(key_hash(&key))
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::unauthorized)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct IngestKey {
    /// Where OBS sends its stream: Settings › Stream › Service "WHIP",
    /// Server.
    url: String,
    /// OBS's Bearer Token. Shown once; only its hash is kept.
    stream_key: String,
}

/// `POST /api/v1/media/communities/{id}/ingest`: a new stream key for the
/// caller in the community, replacing their old one (and ending a stream
/// sent with it). Needs `voice.connect` and an instance that accepts OBS
/// ingest.
async fn create_key(
    State(state): State<AppState>,
    session: Authenticated,
    Path(community): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<IngestKey>)> {
    let media = allowed(&state, community, session.user_id).await?;
    if !media.obs_ingest() {
        return Err(ingest_disabled());
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(ApiError::internal)?;
    let key = hex::encode(bytes);
    sqlx::query(
        "INSERT INTO media_ingest_keys (user_id, community_id, key_hash)
         VALUES ($1, $2, $3)
         ON CONFLICT (user_id, community_id)
         DO UPDATE SET key_hash = EXCLUDED.key_hash, created_at = now()",
    )
    .bind(session.user_id)
    .bind(community)
    .bind(key_hash(&key))
    .execute(&state.db)
    .await?;
    if media.end_ingest(community, session.user_id, None).await {
        crate::voice::resync(&state, community);
    }
    Ok((
        StatusCode::CREATED,
        Json(IngestKey {
            url: format!(
                "{}{ENDPOINT}",
                state.public_origin.as_deref().unwrap_or_default()
            ),
            stream_key: key,
        }),
    ))
}

/// `DELETE /api/v1/media/communities/{id}/ingest`: removes the caller's
/// stream key in the community and ends a stream sent with it.
async fn delete_key(
    State(state): State<AppState>,
    session: Authenticated,
    Path(community): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let media = state.media().ok_or_else(media_unavailable)?;
    let deleted =
        sqlx::query("DELETE FROM media_ingest_keys WHERE user_id = $1 AND community_id = $2")
            .bind(session.user_id)
            .bind(community)
            .execute(&state.db)
            .await?
            .rows_affected();
    if media.end_ingest(community, session.user_id, None).await {
        crate::voice::resync(&state, community);
    }
    if deleted == 0 {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/media/whip` (`Content-Type: application/sdp`, the stream
/// key as bearer token): starts the key owner's stream as their screen
/// share (and its sound) in their voice channel, replacing a stream they
/// were sending with the key. `201` with the SDP answer, and in `Location`
/// the resource that `DELETE` ends it at. Needs `voice.connect` and, in
/// their voice channel, `voice.share`; `409` while they share a screen from
/// the app.
async fn publish(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Response> {
    let media = state.media().ok_or_else(media_unavailable)?;
    if !media.obs_ingest() {
        return Err(ingest_disabled());
    }
    let (user, community) = key_owner(&state, &headers).await?;
    let sdp = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/sdp"));
    if !sdp {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Send the offer as application/sdp",
        ));
    }
    if body.len() > MAX_OFFER_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "The offer is too large",
        ));
    }
    let text = std::str::from_utf8(&body).map_err(|_| unacceptable("The offer is not text"))?;
    let offer = Offer::parse(text).map_err(unacceptable)?;
    allowed(&state, community, user).await?;
    crate::voice::may_send(&state, community, user, Source::Screen).await?;
    // A broadcast channel takes only H.264 (OBS's usual choice); an offer
    // without it is refused before any stream running is touched. Decided
    // inside the community's task, after its check, so a broadcast turned
    // on meanwhile counts.
    let h264_only = {
        let state = state.clone();
        async move { crate::hls::h264_only(&state, community, user).await }.boxed()
    };
    // A refusal leaves the running stream as it was.
    // Checked above for the usual order of refusals, and again inside the
    // community's task, right before the stream starts.
    let (transport, plan) = media
        .ingest_checked(
            community,
            user,
            &offer,
            h264_only,
            super::may_connect_and_send(state.clone(), community, user, Source::Screen),
        )
        .await?;
    // The key may have been replaced or removed while the stream was set
    // up; that ended any stream already running, but not this one. Checked
    // again now, so a stream that started after it either fails here or was
    // running when the key changed and was ended then.
    let still = key_owner(&state, &headers).await;
    if !matches!(still, Ok(owner) if owner == (user, community)) {
        media
            .end_ingest(community, user, Some(transport.id()))
            .await;
        crate::voice::resync(&state, community);
        return Err(still.err().unwrap_or_else(ApiError::unauthorized));
    }
    crate::voice::resync(&state, community);
    watch(&state, &transport, community, user);
    let answer = answer(
        &plan,
        transport.ice_parameters(),
        transport.ice_candidates(),
        &transport.dtls_parameters(),
    );
    let location = format!("{ENDPOINT}/{}", transport.id());
    Ok((
        StatusCode::CREATED,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/sdp"),
            ),
            (
                header::LOCATION,
                HeaderValue::from_str(&location).map_err(ApiError::internal)?,
            ),
        ],
        answer,
    )
        .into_response())
}

/// Ends the stream when its client goes away without saying so: its DTLS
/// session closes or fails, or ICE stops hearing from it.
fn watch(state: &AppState, transport: &WebRtcTransport, community: Uuid, user: Uuid) {
    let id = transport.id();
    let runtime = tokio::runtime::Handle::current();
    let end = {
        let state = state.clone();
        move || {
            let state = state.clone();
            runtime.spawn(async move {
                if let Some(media) = state.media()
                    && media.end_ingest(community, user, Some(id)).await
                {
                    tracing::info!(%community, %user, "OBS ingest ended by its client going away");
                    crate::voice::resync(&state, community);
                }
            });
        }
    };
    let on_dtls = end.clone();
    transport
        .on_dtls_state_change(move |dtls| {
            if matches!(dtls, DtlsState::Closed | DtlsState::Failed) {
                on_dtls();
            }
        })
        .detach();
    transport
        .on_ice_state_change(move |ice| {
            if ice == IceState::Disconnected {
                end();
            }
        })
        .detach();
}

/// `DELETE /api/v1/media/whip/{id}` (the stream key as bearer token): ends
/// that stream.
async fn unpublish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let media = state.media().ok_or_else(media_unavailable)?;
    let (user, community) = key_owner(&state, &headers).await?;
    if !media
        .end_ingest(community, user, Some(transport_id(id)))
        .await
    {
        return Err(ApiError::not_found());
    }
    crate::voice::resync(&state, community);
    Ok(StatusCode::OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FFMPEG: &str = include_str!("../../tests/fixtures/whip/ffmpeg-8.1.sdp");
    const CHROMIUM: &str = include_str!("../../tests/fixtures/whip/chromium-159-simulcast.sdp");

    #[test]
    fn h264_profiles() {
        assert_eq!(h264_profile("42e01f"), Some("constrained-baseline"));
        assert_eq!(h264_profile("42001f"), Some("baseline"));
        assert_eq!(h264_profile("4d001f"), Some("main"));
        assert_eq!(h264_profile("640032"), Some("high"));
        assert_eq!(h264_profile("640c1f"), Some("constrained-high"));
        assert_eq!(h264_profile("f4001f"), None);
        assert_eq!(h264_profile("42e0"), None);
        assert_eq!(h264_profile("zz"), None);
    }

    #[test]
    fn parameter_values() {
        assert_eq!(parameter_value("1"), json!(1));
        assert_eq!(parameter_value("0"), json!(0));
        assert_eq!(parameter_value("42e01f"), json!("42e01f"));
        // A leading zero is text, as profile-level-ids can be.
        assert_eq!(parameter_value("010101"), json!("010101"));
    }

    #[test]
    fn reads_ffmpeg() {
        let offer = Offer::parse(FFMPEG).unwrap();
        assert_eq!(offer.bundle, ["0", "1"]);
        let [audio, video] = &offer.sections[..] else {
            panic!("two sections");
        };
        assert_eq!(audio.kind, MediaKind::Audio);
        assert_eq!(audio.direction, "sendonly");
        assert_eq!(video.formats, [106, 105]);
        assert_eq!(
            video.groups,
            [("FID".to_owned(), vec![879687758, 879687759])]
        );
        assert_eq!(
            video.connection.setup,
            Some(Setup::Passive),
            "FFmpeg asks to be the DTLS server"
        );
    }

    async fn engine() -> super::super::Media {
        let ip: std::net::IpAddr = "127.0.0.1".parse().unwrap();
        super::super::Media::start(
            super::super::Settings::new(ip, None, 45000..=45099, 1)
                .unwrap()
                .with_obs_ingest(true),
        )
        .await
        .unwrap()
    }

    async fn capabilities() -> RtpCapabilitiesFinalized {
        engine().await.capabilities(Uuid::now_v7()).await.unwrap()
    }

    fn encodings_of(planned: &Planned) -> Value {
        serde_json::to_value(&planned.parameters.encodings).unwrap()
    }

    /// FFmpeg 8.1's offer: Opus, and H.264 baseline (not constrained) with
    /// RTX in one stream by SSRC; it asks to be the DTLS server.
    #[tokio::test]
    async fn plans_ffmpeg() {
        let plan = Offer::parse(FFMPEG)
            .unwrap()
            .plan(&capabilities().await)
            .unwrap();
        let [audio, video] = &plan.sections[..] else {
            panic!("two sections");
        };
        assert_eq!(audio.source, Source::ScreenAudio);
        assert_eq!(video.source, Source::Screen);
        assert_eq!((video.payload_type, video.rtx), (106, Some(105)));
        assert_eq!(
            encodings_of(video),
            json!([{ "ssrc": 879687758, "rtx": { "ssrc": 879687759 } }])
        );
        assert_eq!(audio.parameters.rtcp.cname.as_deref(), Some("FFmpeg"));
        assert_eq!(
            serde_json::to_value(&plan.remote).unwrap()["role"],
            "server",
            "FFmpeg is the DTLS server"
        );
        let engine = engine().await;
        let community = Uuid::now_v7();
        let (transport, plan) = engine
            .ingest(
                community,
                Uuid::now_v7(),
                &Offer::parse(FFMPEG).unwrap(),
                false,
            )
            .await
            .unwrap();
        let sdp = answer(
            &plan,
            transport.ice_parameters(),
            transport.ice_candidates(),
            &transport.dtls_parameters(),
        );
        for expected in [
            "a=ice-lite\r\n",
            "a=group:BUNDLE 0 1\r\n",
            "m=audio 7 UDP/TLS/RTP/SAVPF 111\r\n",
            "a=rtpmap:111 opus/48000/2\r\n",
            "m=video 7 UDP/TLS/RTP/SAVPF 106 105\r\n",
            "a=fmtp:106 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f\r\n",
            "a=rtcp-fb:106 nack\r\n",
            "a=fmtp:105 apt=106\r\n",
            "a=setup:active\r\n",
            "a=recvonly\r\n",
            &format!(
                "a=ice-ufrag:{}\r\n",
                transport.ice_parameters().username_fragment
            ),
            &format!(
                "udp {} 127.0.0.1 {} typ host\r\n",
                transport.ice_candidates()[0].priority,
                transport.ice_candidates()[0].port
            ),
            "a=end-of-candidates\r\n",
        ] {
            assert!(sdp.contains(expected), "{expected} in\n{sdp}");
        }
        assert!(sdp.contains("a=fingerprint:sha-256 "), "{sdp}");
        assert!(!sdp.contains("a=simulcast"), "{sdp}");
        let fresh = Offer::parse(&answer(
            &plan,
            transport.ice_parameters(),
            transport.ice_candidates(),
            &transport.dtls_parameters(),
        ));
        assert!(fresh.is_ok(), "the answer reads back as SDP");
    }

    /// Chromium's offer as VP8, which mediasoup switches between simulcast
    /// streams.
    fn vp8(offer: &str) -> String {
        offer.replace("H264/90000", "VP8/90000").replace(
            "a=fmtp:108 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n",
            "",
        )
    }

    /// Chromium 159's offer for a WHIP publish with three H.264 simulcast
    /// streams by rid: only the largest is taken and answered, as mediasoup
    /// cannot switch an H.264 consumer between them; Opus is chosen over
    /// the other audio codecs.
    #[tokio::test]
    async fn plans_chromium_simulcast() {
        let plan = Offer::parse(CHROMIUM)
            .unwrap()
            .plan(&capabilities().await)
            .unwrap();
        let [audio, video] = &plan.sections[..] else {
            panic!("two sections");
        };
        assert_eq!(audio.payload_type, 111);
        assert_eq!(
            serde_json::to_value(&audio.parameters.codecs).unwrap()[0]["parameters"],
            json!({ "minptime": 10, "useinbandfec": 1 })
        );
        assert_eq!((video.payload_type, video.rtx), (108, Some(109)));
        assert_eq!(encodings_of(video), json!([{ "rid": "f" }]));
        assert_eq!(video.rids, ["f"]);
        assert_eq!(
            video.feedback,
            ["goog-remb", "transport-cc", "ccm fir", "nack", "nack pli"]
        );
        // Header extensions mediasoup does not know are left out.
        let uris: Vec<&str> = video
            .extensions
            .iter()
            .map(|(_, uri)| uri.as_str())
            .collect();
        assert!(uris.contains(&"urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id"));
        assert!(
            !uris
                .iter()
                .any(|uri| uri.contains("toffset") || uri.contains("color-space"))
        );
        assert_eq!(
            serde_json::to_value(&plan.remote).unwrap()["role"],
            "client"
        );
        let sdp = answer(
            &plan,
            &IceParameters {
                username_fragment: "u".into(),
                password: "p".into(),
                ice_lite: Some(true),
            },
            &[],
            &DtlsParameters {
                role: mediasoup::types::data_structures::DtlsRole::Auto,
                fingerprints: Vec::new(),
            },
        );
        for expected in [
            "a=setup:passive\r\n",
            "a=rid:f recv\r\na=simulcast:recv f\r\n",
            "a=rtcp-rsize\r\n",
        ] {
            assert!(sdp.contains(expected), "{expected} in\n{sdp}");
        }
        assert!(!sdp.contains("a=rid:q"), "{sdp}");
    }

    /// VP8 simulcast streams by rid become encodings in the client's order,
    /// answered with the same rids.
    #[tokio::test]
    async fn plans_vp8_simulcast() {
        let plan = Offer::parse(&vp8(CHROMIUM))
            .unwrap()
            .plan(&capabilities().await)
            .unwrap();
        let video = &plan.sections[1];
        assert_eq!(
            serde_json::to_value(&video.parameters.codecs).unwrap()[0]["mimeType"],
            "video/VP8"
        );
        assert_eq!(
            encodings_of(video),
            json!([{ "rid": "q" }, { "rid": "h" }, { "rid": "f" }])
        );
        assert_eq!(video.rids, ["q", "h", "f"]);
    }

    /// Simulcast by SSRC: every stream for VP8, the last (largest) with its
    /// repair stream for H.264.
    #[tokio::test]
    async fn plans_simulcast_by_ssrc() {
        let offer = FFMPEG.replace(
            "a=ssrc-group:FID 879687758 879687759\r\n",
            "a=ssrc-group:SIM 11 21 31\r\na=ssrc-group:FID 11 12\r\n\
             a=ssrc-group:FID 21 22\r\na=ssrc-group:FID 31 32\r\n",
        );
        let capabilities = capabilities().await;
        let plan = Offer::parse(&offer).unwrap().plan(&capabilities).unwrap();
        assert_eq!(
            encodings_of(&plan.sections[1]),
            json!([{ "ssrc": 31, "rtx": { "ssrc": 32 } }])
        );
        let offer = offer.replace("H264/90000", "VP8/90000");
        let plan = Offer::parse(&offer).unwrap().plan(&capabilities).unwrap();
        assert_eq!(
            encodings_of(&plan.sections[1]),
            json!([
                { "ssrc": 11, "rtx": { "ssrc": 12 } },
                { "ssrc": 21, "rtx": { "ssrc": 22 } },
                { "ssrc": 31, "rtx": { "ssrc": 32 } },
            ])
        );
    }

    /// Sized rids are put lowest first, whatever order the client lists
    /// them in; for H.264 the largest is the one taken.
    #[tokio::test]
    async fn orders_sized_simulcast_lowest_first() {
        let sized = CHROMIUM
            .replace("a=rid:q send", "a=rid:q send max-width=320;max-height=180")
            .replace("a=rid:h send", "a=rid:h send max-width=1280;max-height=720")
            .replace("a=rid:f send", "a=rid:f send max-width=640;max-height=360")
            .replace("a=simulcast:send q;h;f", "a=simulcast:send h;~f;q");
        let capabilities = capabilities().await;
        let rids = |offer: &str| {
            Offer::parse(offer)
                .unwrap()
                .plan(&capabilities)
                .unwrap()
                .sections[1]
                .rids
                .clone()
        };
        assert_eq!(rids(&vp8(&sized)), ["q", "f", "h"]);
        assert_eq!(rids(&sized), ["h"]);
        // A paused largest stream is passed over for the largest sent;
        // when every stream is paused, the largest stands.
        let largest_paused = sized.replace("a=simulcast:send h;~f;q", "a=simulcast:send ~h;f;q");
        assert_eq!(rids(&largest_paused), ["f"]);
        assert_eq!(rids(&vp8(&largest_paused)), ["q", "f", "h"]);
        let all_paused = sized.replace("a=simulcast:send h;~f;q", "a=simulcast:send ~h;~f;~q");
        assert_eq!(rids(&all_paused), ["h"]);
    }

    #[tokio::test]
    async fn refuses_offers_it_cannot_route() {
        let capabilities = capabilities().await;
        let refused = |offer: String| {
            Offer::parse(&offer)
                .map_err(|_| ())
                .and_then(|offer| offer.plan(&capabilities).map(drop).map_err(|_| ()))
                .is_err()
        };
        assert!(!refused(FFMPEG.to_owned()));
        for (offer, why) in [
            (FFMPEG.replace("a=sendonly", "a=recvonly"), "receiving"),
            (FFMPEG.replace("H264/90000", "VP9/90000"), "VP9"),
            (
                FFMPEG.replace("profile-level-id=42001f", "profile-level-id=f4001f"),
                "4:4:4",
            ),
            (
                FFMPEG.replace("packetization-mode=1", "packetization-mode=0"),
                "mode 0",
            ),
            (FFMPEG.replace("opus/48000/2", "PCMU/8000"), "no Opus"),
            (
                FFMPEG.replace("a=fingerprint:", "a=x-fingerprint:"),
                "no fingerprint",
            ),
            (
                FFMPEG.replace("a=group:BUNDLE 0 1", "a=group:BUNDLE 0"),
                "unbundled",
            ),
            (FFMPEG.replace("a=mid:1", "a=mid:0"), "same mid"),
            (
                format!("{FFMPEG}m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:2\r\n"),
                "three",
            ),
            (
                FFMPEG
                    .replace("a=ssrc-group:FID 879687758 879687759\r\n", "")
                    .replace("a=ssrc:879687758 cname:FFmpeg\r\n", "")
                    .replace("a=ssrc:879687758 msid:FFmpeg video\r\n", ""),
                "no SSRC",
            ),
            (
                CHROMIUM.replace(
                    "a=extmap:10 urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id\r\n",
                    "",
                ),
                "rid without its extension",
            ),
            (
                CHROMIUM.replace("a=simulcast:send q;h;f", "a=simulcast:send q;h;x"),
                "unknown rid",
            ),
        ] {
            assert!(refused(offer), "{why}");
        }
    }

    /// Whether a channel takes only H.264 is decided inside the community's
    /// task after its check, so a broadcast turned on while a publish
    /// waits still refuses an offer without H.264.
    #[tokio::test]
    async fn the_h264_rule_is_decided_inside_the_task() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let engine = engine().await;
        let (community, alice) = (Uuid::now_v7(), Uuid::now_v7());
        let vp8 = Offer::parse(
            &FFMPEG
                .replace("a=rtpmap:106 H264/90000", "a=rtpmap:106 VP8/90000")
                .replace(
                    "a=fmtp:106 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f\r\n",
                    "",
                ),
        )
        .unwrap();
        let broadcasting = Arc::new(AtomicBool::new(false));
        // The broadcast is turned on while the publish waits for its check.
        let guard = {
            let broadcasting = broadcasting.clone();
            async move {
                broadcasting.store(true, Ordering::SeqCst);
                Ok(())
            }
            .boxed()
        };
        let h264_only = async move { Ok(broadcasting.load(Ordering::SeqCst)) }.boxed();
        let refused = engine
            .ingest_checked(community, alice, &vp8, h264_only, guard)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    }

    /// Closing the app's transports (its last socket gone) leaves a WHIP
    /// stream running.
    #[tokio::test]
    async fn closing_the_app_keeps_the_stream() {
        let engine = engine().await;
        let (community, alice) = (Uuid::now_v7(), Uuid::now_v7());
        let offer = Offer::parse(FFMPEG).unwrap();
        let _stream = engine
            .ingest(community, alice, &offer, false)
            .await
            .unwrap();
        drop(
            engine
                .plain_transport(community, alice, Some("127.0.0.1:9".parse().unwrap()))
                .await
                .unwrap(),
        );
        // Back before the close: nothing is closed.
        assert!(!engine.close_app(community, alice, || None::<()>).await);
        assert_eq!(engine.senders(community).await.len(), 2);
        assert!(engine.close_app(community, alice, || Some(())).await);
        let mut sending = engine.senders(community).await;
        sending.sort();
        assert_eq!(
            sending,
            [(alice, Source::Screen), (alice, Source::ScreenAudio)]
        );
        assert!(
            !engine.close_app(community, alice, || Some(())).await,
            "nothing left"
        );
    }

    /// An offer refused because the app sends one of its sources leaves the
    /// running stream going.
    #[tokio::test]
    async fn a_conflicting_offer_keeps_the_stream() {
        let engine = engine().await;
        let (community, alice) = (Uuid::now_v7(), Uuid::now_v7());
        // Video only from OBS, and screen sound from the app.
        let audio = FFMPEG.find("m=audio").unwrap();
        let video = FFMPEG.find("m=video").unwrap();
        let video_only = format!("{}{}", &FFMPEG[..audio], &FFMPEG[video..])
            .replace("a=group:BUNDLE 0 1", "a=group:BUNDLE 1");
        let _stream = engine
            .ingest(community, alice, &Offer::parse(&video_only).unwrap(), false)
            .await
            .unwrap();
        let app = engine
            .plain_transport(community, alice, None)
            .await
            .unwrap();
        let parameters = serde_json::from_value(json!({
            "codecs": [{
                "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                "channels": 2, "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 4242 }],
            "rtcp": { "cname": "", "reducedSize": true }
        }))
        .unwrap();
        engine
            .produce(app.id(), alice, Source::ScreenAudio, parameters)
            .await
            .unwrap();
        let refused = engine
            .ingest(community, alice, &Offer::parse(FFMPEG).unwrap(), false)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        let mut sending = engine.senders(community).await;
        sending.sort();
        assert_eq!(
            sending,
            [(alice, Source::Screen), (alice, Source::ScreenAudio)]
        );
    }

    /// A stream the engine refuses for a newcomer leaves no empty room.
    #[tokio::test]
    async fn a_refused_stream_leaves_no_room() {
        let engine = engine().await;
        let community = Uuid::now_v7();
        // One SSRC in both sections: mediasoup refuses the second producer.
        let clash = Offer::parse(&FFMPEG.replace("879687757", "879687758")).unwrap();
        assert!(
            engine
                .ingest(community, Uuid::now_v7(), &clash, false)
                .await
                .is_err()
        );
        assert!(!engine.communities().await.contains(&community));
        // Refused before anything is made (no H.264 for a broadcast): same.
        let vp8 =
            Offer::parse(&FFMPEG.replace("a=rtpmap:106 H264/90000", "a=rtpmap:106 VP8/90000"))
                .unwrap();
        assert!(
            engine
                .ingest(community, Uuid::now_v7(), &vp8, true)
                .await
                .is_err()
        );
        assert!(!engine.communities().await.contains(&community));
    }

    /// The engine's side: a WHIP stream is the member's screen and its
    /// sound, on a transport of its own. A new one replaces it; ending it
    /// takes both down; it cannot start while the member shares a screen
    /// from the app, and a refused one leaves nothing behind.
    #[tokio::test]
    async fn ingest_is_the_members_screen_share() {
        let engine = engine().await;
        let (community, alice) = (Uuid::now_v7(), Uuid::now_v7());
        let offer = Offer::parse(FFMPEG).unwrap();
        // Weak handles: a transport closes when its last handle goes.
        // Closing is asynchronous: wait up to a second for it.
        async fn gone(transport: &mediasoup::webrtc_transport::WeakWebRtcTransport) -> bool {
            for _ in 0..100 {
                if transport
                    .upgrade()
                    .is_none_or(|transport| transport.closed())
                {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            false
        }
        // Only weak handles are kept (a shadowed strong one would live on).
        let weak = |transport: WebRtcTransport| (transport.id(), transport.downgrade());
        let (first_id, first) = weak(
            engine
                .ingest(community, alice, &offer, false)
                .await
                .unwrap()
                .0,
        );
        let mut sending = engine.senders(community).await;
        sending.sort();
        assert_eq!(
            sending,
            [(alice, Source::Screen), (alice, Source::ScreenAudio)]
        );
        let (_, second) = weak(
            engine
                .ingest(community, alice, &offer, false)
                .await
                .unwrap()
                .0,
        );
        assert!(gone(&first).await, "the new stream replaced the old");
        // In a broadcast channel (H.264 only), a replacement in VP8 is
        // refused for its codec and the running stream goes on.
        let vp8 = Offer::parse(
            &FFMPEG
                .replace("a=rtpmap:106 H264/90000", "a=rtpmap:106 VP8/90000")
                .replace(
                    "a=fmtp:106 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f\r\n",
                    "",
                ),
        )
        .unwrap();
        let refused = engine
            .ingest(community, alice, &vp8, true)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(
            !gone(&second).await,
            "a refused replacement left the stream alone"
        );
        assert_eq!(engine.senders(community).await.len(), 2);
        assert!(!engine.end_ingest(community, alice, Some(first_id)).await);
        assert_eq!(engine.senders(community).await.len(), 2);
        // Taking down the screen (out of the channel, say) keeps its sound
        // going until that goes too, then ends the stream.
        assert!(
            engine
                .stop(community, alice, Source::Screen)
                .await
                .is_some()
        );
        assert!(!gone(&second).await);
        assert!(
            engine
                .stop(community, alice, Source::ScreenAudio)
                .await
                .is_some()
        );
        assert!(gone(&second).await, "nothing left to send");
        assert!(engine.members(community).await.is_empty());

        let (third_id, third) = weak(
            engine
                .ingest(community, alice, &offer, false)
                .await
                .unwrap()
                .0,
        );
        assert!(engine.end_ingest(community, alice, Some(third_id)).await);
        assert!(gone(&third).await);
        assert!(engine.senders(community).await.is_empty());
        assert!(
            engine.communities().await.is_empty(),
            "the router closed with its last member"
        );

        // A screen from the app comes first.
        let app = engine
            .plain_transport(community, alice, None)
            .await
            .unwrap();
        let parameters: RtpParameters = serde_json::from_value(json!({
            "codecs": [{
                "mimeType": "video/VP8", "payloadType": 96, "clockRate": 90000,
                "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 1234 }],
            "rtcp": { "cname": "app", "reducedSize": true }
        }))
        .unwrap();
        engine
            .produce(app.id(), alice, Source::Screen, parameters)
            .await
            .unwrap();
        let refused = engine
            .ingest(community, alice, &offer, false)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert_eq!(engine.senders(community).await, [(alice, Source::Screen)]);
        // Closing the app's sending transport leaves a WHIP stream alone.
        engine.stop(community, alice, Source::Screen).await.unwrap();
        let (_, fourth) = weak(
            engine
                .ingest(community, alice, &offer, false)
                .await
                .unwrap()
                .0,
        );
        let app_id = app.id();
        drop(app);
        engine.close_transport(app_id, alice).await.unwrap();
        assert!(!gone(&fourth).await);
        assert_eq!(engine.senders(community).await.len(), 2);
        assert!(engine.close_member(community, alice).await);
        assert!(gone(&fourth).await);
    }

    #[test]
    fn refuses_what_it_cannot_take() {
        for (bad, why) in [
            ("", "no media"),
            (
                "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n",
                "data",
            ),
            ("m=video 9 RTP/AVP 96\r\n", "plain RTP"),
            ("m=video 9 UDP/TLS/RTP/SAVPF 300\r\n", "payload type"),
            (
                "m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=setup:sideways\r\n",
                "setup",
            ),
            (
                "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/fast\r\n",
                "rate",
            ),
            ("nonsense\r\n", "not SDP"),
        ] {
            assert!(Offer::parse(bad).is_err(), "{why}");
        }
    }
}
