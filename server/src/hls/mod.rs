//! HLS broadcast (MEDIA.md §17): a stream channel set to broadcast has
//! each member live in it handed to an owner-run MediaMTX, which makes the
//! HLS viewers far beyond one machine watch, behind a CDN if the owner
//! wants. Muster publishes to MediaMTX over RTSP from plain transports on
//! the streamer's router; MediaMTX repackages, never re-encodes, so the
//! video must be H.264 (HLS cannot carry VP8), and a broadcast channel
//! refuses any other.
//!
//! Each broadcast gets a fresh unguessable path, so its playlist address
//! is the key to it: Muster gives it only to those who can view the
//! channel, and it stops working when the broadcast ends. Anyone it is
//! passed on to can watch until then.
//!
//! Which broadcasts run is worked out at the end of every routing pass
//! (`voice::routing::sync`); starting one talks to MediaMTX, so it runs in
//! the background, and a broadcast that fails waits [`RETRY_AFTER`] before
//! the next pass tries again.

pub mod rtsp;

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use axum::{Router, extract::State, http::StatusCode, routing::get};
use reqwest::Url;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    media::{Media, Outlet, Source},
    permissions::{self, Need, Permission, Scope},
};

/// How long a broadcast that failed to start waits before it is tried
/// again.
pub const RETRY_AFTER: Duration = Duration::from_secs(30);
/// How often the broadcast's video is asked for a key frame: HLS segments
/// start on one, and browsers send them only when asked.
const KEY_FRAMES_EVERY: Duration = Duration::from_secs(2);
/// How often MediaMTX is reminded the publisher is still there.
const KEEP_ALIVE_EVERY: Duration = Duration::from_secs(15);
/// The only video codec HLS takes that every sender can make.
pub const H264: &str = "video/H264";

/// Where broadcasts are published (`MUSTER_HLS_RTSP_URL`) and where
/// viewers fetch them (`MUSTER_HLS_PUBLIC_URL`).
#[derive(Clone, Debug)]
pub struct Settings {
    rtsp: Url,
    public: Url,
}

impl Settings {
    /// Reads `MUSTER_HLS_RTSP_URL` (`rtsp://[user:password@]host[:port]`,
    /// MediaMTX's RTSP address with a publishing account) and
    /// `MUSTER_HLS_PUBLIC_URL` (the `https://` address MediaMTX's HLS, or a
    /// CDN in front of it, is reached at): both, or neither for no
    /// broadcasts.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Result<Option<Self>> {
        let get = |name: &str| {
            var(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        match (get("MUSTER_HLS_RTSP_URL"), get("MUSTER_HLS_PUBLIC_URL")) {
            (None, None) => Ok(None),
            (Some(rtsp), Some(public)) => Self::new(&rtsp, &public).map(Some),
            _ => bail!("Set both MUSTER_HLS_RTSP_URL and MUSTER_HLS_PUBLIC_URL, or neither"),
        }
    }

    pub fn new(rtsp: &str, public: &str) -> Result<Self> {
        let rtsp = Url::parse(rtsp).context("MUSTER_HLS_RTSP_URL is not a URL")?;
        if rtsp.scheme() != "rtsp" || rtsp.host_str().is_none() || rtsp.path().len() > 1 {
            bail!("MUSTER_HLS_RTSP_URL must be rtsp://[user:password@]host[:port]");
        }
        // RTSP sends the password in the clear: only to this machine or a
        // private network. A name is checked where it leads, on connecting
        // (`rtsp::publish`).
        if !rtsp.username().is_empty()
            && let Ok(ip) = rtsp
                .host_str()
                .unwrap_or_default()
                .trim_matches(['[', ']'])
                .parse()
            && !rtsp::private(ip)
        {
            bail!(
                "MUSTER_HLS_RTSP_URL sends its password unencrypted: \
                 MediaMTX must be on this machine or a private network"
            );
        }
        let mut public = Url::parse(public).context("MUSTER_HLS_PUBLIC_URL is not a URL")?;
        if !matches!(public.scheme(), "https" | "http")
            || public.host_str().is_none()
            || !public.username().is_empty()
            || public.query().is_some()
        {
            bail!("MUSTER_HLS_PUBLIC_URL must be an https:// address");
        }
        if !public.path().ends_with('/') {
            let path = format!("{}/", public.path());
            public.set_path(&path);
        }
        Ok(Self { rtsp, public })
    }
}

/// One member's broadcast in one community.
struct Slot {
    id: u64,
    channel: Uuid,
    /// What it sends: the video source and the sound with it.
    sources: (Source, Option<Source>),
    /// The MediaMTX path, `muster/<random>`.
    path: String,
    state: Run,
}

enum Run {
    Starting,
    Live(Live),
    /// Failed to start; tried again after this.
    Failed(Instant),
}

/// A running broadcast: its outlets, and the task that keeps MediaMTX's
/// session and asks for key frames. Dropping it ends the broadcast: the
/// outlets stop at once, and the task tears the session down.
struct Live {
    _outlets: Vec<Outlet>,
    _stop: tokio::sync::oneshot::Sender<()>,
    ended: Arc<AtomicBool>,
}

/// A broadcast routing wants: `user` live in broadcast channel `channel`
/// with `sources`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub user: Uuid,
    pub channel: Uuid,
    pub sources: (Source, Option<Source>),
}

/// The broadcasts running, or starting, by community and member.
pub struct Broadcasts {
    settings: Settings,
    slots: Mutex<HashMap<(Uuid, Uuid), Slot>>,
    next: AtomicU64,
}

impl Broadcasts {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            slots: Mutex::default(),
            next: AtomicU64::new(1),
        }
    }

    /// Makes `community`'s broadcasts `wanted`: ends the others (and any
    /// whose stream ended), and starts the missing ones in the background.
    pub async fn reconcile(
        self: &Arc<Self>,
        media: &Arc<Media>,
        community: Uuid,
        wanted: &[Wanted],
    ) {
        let mut slots = self.slots.lock().await;
        slots.retain(|&(theirs, user), slot| {
            if theirs != community {
                return true;
            }
            let still = wanted.iter().any(|want| {
                want.user == user && want.channel == slot.channel && want.sources == slot.sources
            });
            still
                && match &slot.state {
                    Run::Starting => true,
                    Run::Live(live) => !live.ended.load(Ordering::Relaxed),
                    Run::Failed(at) => at.elapsed() < RETRY_AFTER,
                }
        });
        for want in wanted {
            if slots.contains_key(&(community, want.user)) {
                continue;
            }
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            let mut token = [0_u8; 16];
            if getrandom::fill(&mut token).is_err() {
                continue;
            }
            slots.insert(
                (community, want.user),
                Slot {
                    id,
                    channel: want.channel,
                    sources: want.sources,
                    path: format!("muster/{}", hex::encode(token)),
                    state: Run::Starting,
                },
            );
            let (this, media, want) = (self.clone(), media.clone(), *want);
            let path = slots[&(community, want.user)].path.clone();
            tokio::spawn(async move {
                let started = this.start(&media, community, want, &path).await;
                let mut slots = this.slots.lock().await;
                let Some(slot) = slots
                    .get_mut(&(community, want.user))
                    .filter(|s| s.id == id)
                else {
                    // Ended while it started: dropping it ends it.
                    return;
                };
                slot.state = match started {
                    Ok(live) => {
                        tracing::info!(%community, user = %want.user, "HLS broadcast started");
                        Run::Live(live)
                    }
                    Err(error) => {
                        tracing::warn!(
                            %community,
                            user = %want.user,
                            error = format!("{error:#}"),
                            "HLS broadcast failed to start"
                        );
                        Run::Failed(Instant::now())
                    }
                };
            });
        }
    }

    /// Publishes `want`'s sources at `path`.
    async fn start(
        &self,
        media: &Media,
        community: Uuid,
        want: Wanted,
        path: &str,
    ) -> Result<Live> {
        let (video, sound) = want.sources;
        let mut outlets = vec![
            media
                .outlet(community, want.user, video)
                .await
                .map_err(|error| anyhow::anyhow!("{}", error.message()))?,
        ];
        if let Some(sound) = sound
            && let Ok(outlet) = media.outlet(community, want.user, sound).await
        {
            outlets.push(outlet);
        }
        let tracks = outlets.iter().map(track).collect::<Result<Vec<_>>>()?;
        let mut session = rtsp::publish(&self.settings.rtsp, path, &tracks).await?;
        for (outlet, (rtp, rtcp)) in outlets.iter().zip(&session.server_ports) {
            outlet.connect(session.server_ip, *rtp, *rtcp).await?;
        }
        let ended = Arc::new(AtomicBool::new(false));
        let video = outlets[0].consumer.clone();
        let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn({
            let ended = ended.clone();
            async move {
                let mut key_frames = tokio::time::interval(KEY_FRAMES_EVERY);
                let mut keep_alive = tokio::time::interval(KEEP_ALIVE_EVERY);
                keep_alive.tick().await;
                loop {
                    tokio::select! {
                        _ = &mut stopped => {
                            session.teardown().await;
                            break;
                        }
                        _ = key_frames.tick() => {
                            if video.closed() {
                                tracing::debug!("HLS broadcast: its video ended");
                                break;
                            }
                            if let Err(error) = video.request_key_frame().await {
                                tracing::debug!(%error, "HLS broadcast: key frame request failed");
                                break;
                            }
                        }
                        _ = keep_alive.tick() => {
                            if let Err(error) = session.keep_alive().await {
                                tracing::debug!(error = format!("{error:#}"), "HLS broadcast: MediaMTX went away");
                                break;
                            }
                        }
                    }
                }
                ended.store(true, Ordering::Relaxed);
            }
        });
        Ok(Live {
            _outlets: outlets,
            _stop: stop,
            ended,
        })
    }

    /// What `user`'s broadcast in `community` carries, running or not:
    /// its video and sound sources.
    pub async fn sources_of(
        &self,
        community: Uuid,
        user: Uuid,
    ) -> Option<(Source, Option<Source>)> {
        self.slots
            .lock()
            .await
            .get(&(community, user))
            .map(|slot| slot.sources)
    }

    /// Where viewers watch `user`'s broadcast in `community`, while it
    /// runs.
    pub async fn url(&self, community: Uuid, user: Uuid) -> Option<String> {
        let slots = self.slots.lock().await;
        let slot = slots.get(&(community, user))?;
        match &slot.state {
            Run::Live(live) if !live.ended.load(Ordering::Relaxed) => self
                .settings
                .public
                .join(&format!("{}/index.m3u8", slot.path))
                .ok()
                .map(String::from),
            _ => None,
        }
    }
}

/// The RTSP track an outlet sends.
fn track(outlet: &Outlet) -> Result<rtsp::Track> {
    let parameters = outlet.consumer.rtp_parameters();
    let codec = serde_json::to_value(parameters.codecs.first().context("no codec")?)?;
    let mime = codec["mimeType"].as_str().unwrap_or_default();
    let (kind, name) = mime.split_once('/').context("no MIME type")?;
    let kind = match kind {
        "video" => "video",
        "audio" => "audio",
        _ => bail!("not audio or video: {mime}"),
    };
    let mut rtpmap = format!("{name}/{}", codec["clockRate"]);
    if let Some(channels) = codec["channels"].as_u64() {
        rtpmap.push_str(&format!("/{channels}"));
    }
    let fmtp = codec["parameters"]
        .as_object()
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.iter()
                .map(|(key, value)| match value {
                    Value::String(text) => format!("{key}={text}"),
                    other => format!("{key}={other}"),
                })
                .collect::<Vec<_>>()
                .join(";")
        });
    Ok(rtsp::Track {
        kind,
        payload_type: codec["payloadType"].as_u64().context("no payload type")? as u8,
        rtpmap,
        fmtp,
        ports: outlet.ports(),
    })
}

/// What `user` broadcasts from `senders` (their sources), as [`pick`]
/// chooses; `None` without H.264 video.
pub async fn sources(
    media: &Media,
    community: Uuid,
    user: Uuid,
    senders: &[(Uuid, Source)],
    heard: bool,
    muted: bool,
) -> Option<(Source, Option<Source>)> {
    let (video, sound) = pick(|source| senders.contains(&(user, source)), heard, muted)?;
    if !media
        .codec(community, user, video)
        .await
        .is_some_and(|codec| codec.eq_ignore_ascii_case(H264))
    {
        return None;
    }
    Some((video, sound))
}

/// The video and sound a broadcast carries from what its streamer `sends`:
/// their screen, else their camera; with the screen's sound, else their
/// microphone when its channel hears it (`heard`; nobody transmits from a
/// stream channel, so a whisper never gets here). A server-muted streamer (`muted`) is
/// broadcast without sound, as their channel hears none of it.
fn pick(
    sends: impl Fn(Source) -> bool,
    heard: bool,
    muted: bool,
) -> Option<(Source, Option<Source>)> {
    let video = [Source::Screen, Source::Camera]
        .into_iter()
        .find(|source| sends(*source))?;
    if muted {
        return Some((video, None));
    }
    let microphone = (heard && sends(Source::Microphone)).then_some(Source::Microphone);
    let sound = match video {
        Source::Screen if sends(Source::ScreenAudio) => Some(Source::ScreenAudio),
        _ => microphone,
    };
    Some((video, sound))
}

/// The community's channels set to broadcast.
pub async fn channels(state: &AppState, community: Uuid) -> Result<Vec<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT channel_id FROM channel_broadcasts WHERE community_id = $1")
            .bind(community)
            .fetch_all(&state.db)
            .await?,
    )
}

/// Refuses video other than H.264 from someone in a broadcast channel:
/// HLS cannot carry it, and MediaMTX does not re-encode.
pub async fn check_codec(
    state: &AppState,
    community: Uuid,
    user: Uuid,
    source: Source,
    mime: &str,
) -> ApiResult<()> {
    if !matches!(source, Source::Camera | Source::Screen) || mime.eq_ignore_ascii_case(H264) {
        return Ok(());
    }
    if h264_only(state, community, user).await? {
        return Err(not_h264());
    }
    Ok(())
}

/// Whether `user`'s video in `community` must be H.264: they are in a
/// channel that broadcasts over HLS.
pub async fn h264_only(state: &AppState, community: Uuid, user: Uuid) -> ApiResult<bool> {
    if state.hls.is_none() {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM voice_states v
             JOIN channel_broadcasts b ON b.channel_id = v.channel_id
             WHERE v.user_id = $1 AND v.community_id = $2)",
    )
    .bind(user)
    .bind(community)
    .fetch_one(&state.db)
    .await?)
}

/// The refusal of video other than H.264 in a broadcast channel.
pub fn not_h264() -> ApiError {
    ApiError::invalid_request(
        "This channel broadcasts over HLS, which carries only H.264 video: send H.264",
    )
}

pub(crate) fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/channels/{id}/broadcast",
        get(show).put(turn_on).delete(turn_off),
    )
}

/// A channel's community, after checking `user` has `permission` there
/// (`404` for a channel they cannot view).
async fn channel(
    state: &AppState,
    user: Uuid,
    channel: Uuid,
    permission: Permission,
) -> ApiResult<(Uuid, String)> {
    let mut conn = state.db.acquire().await?;
    let found: Option<(Option<Uuid>, String)> =
        sqlx::query_as("SELECT community_id, type FROM channels WHERE id = $1")
            .bind(channel)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((Some(community), kind)) = found else {
        return Err(ApiError::not_found());
    };
    for need in [Permission::ChannelsView, permission] {
        permissions::check_in_shared(
            &mut conn,
            community,
            user,
            Scope::Channel(channel),
            Need::Permission(need),
        )
        .await?;
    }
    Ok((community, kind))
}

/// `GET /api/v1/channels/{id}/broadcast` → `{ broadcast, available }`:
/// whether the channel broadcasts over HLS, and whether this server can.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    channel(&state, session.user_id, id, Permission::ChannelsView).await?;
    let on: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channel_broadcasts WHERE channel_id = $1)",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(
        json!({ "broadcast": on, "available": state.hls.is_some() }),
    ))
}

/// `PUT /api/v1/channels/{id}/broadcast`: the stream channel broadcasts
/// its live members over HLS. Needs `channels.manage` there.
async fn turn_on(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let (community, kind) =
        channel(&state, session.user_id, id, Permission::ChannelsManage).await?;
    if kind != "stream" {
        return Err(ApiError::invalid_request("Only stream channels broadcast"));
    }
    if state.hls.is_none() {
        return Err(ApiError::conflict(
            "This server has no HLS broadcasting (MUSTER_HLS_RTSP_URL)",
        ));
    }
    sqlx::query(
        "INSERT INTO channel_broadcasts (channel_id, community_id) VALUES ($1, $2)
         ON CONFLICT (channel_id) DO NOTHING",
    )
    .bind(id)
    .bind(community)
    .execute(&state.db)
    .await?;
    crate::voice::resync(&state, community);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/channels/{id}/broadcast`: stops broadcasting it. Needs
/// `channels.manage` there.
async fn turn_off(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let (community, _) = channel(&state, session.user_id, id, Permission::ChannelsManage).await?;
    sqlx::query("DELETE FROM channel_broadcasts WHERE channel_id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    crate::voice::resync(&state, community);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_what_a_broadcast_carries() {
        use Source::*;
        let from = |sent: &'static [Source]| move |source: Source| sent.contains(&source);
        let all = from(&[Screen, ScreenAudio, Camera, Microphone]);
        assert_eq!(pick(all, true, false), Some((Screen, Some(ScreenAudio))));
        assert_eq!(
            pick(from(&[Screen, Microphone]), true, false),
            Some((Screen, Some(Microphone)))
        );
        assert_eq!(
            pick(from(&[Camera, Microphone]), true, false),
            Some((Camera, Some(Microphone)))
        );
        // A microphone nobody may hear is not broadcast either.
        assert_eq!(
            pick(from(&[Camera, Microphone]), false, false),
            Some((Camera, None))
        );
        // Server-muted: no sound at all, the screen's included.
        assert_eq!(pick(all, true, true), Some((Screen, None)));
        assert_eq!(pick(from(&[Microphone, ScreenAudio]), true, false), None);
    }

    #[test]
    fn settings() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        assert!(Settings::from_env(env(&[])).unwrap().is_none());
        let settings = Settings::from_env(env(&[
            ("MUSTER_HLS_RTSP_URL", "rtsp://muster:secret@127.0.0.1:8554"),
            ("MUSTER_HLS_PUBLIC_URL", "https://live.example.org/hls"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(settings.public.as_str(), "https://live.example.org/hls/");
        // A private address, a name (checked on connecting), or no password.
        for rtsp in [
            "rtsp://muster:secret@10.0.0.5:8554",
            "rtsp://muster:secret@[fd00::5]:8554",
            "rtsp://muster:secret@mediamtx:8554",
            "rtsp://203.0.113.7:8554",
        ] {
            Settings::new(rtsp, "https://live.example.org").unwrap();
        }
        assert_eq!(
            settings
                .public
                .join("muster/ab/index.m3u8")
                .unwrap()
                .as_str(),
            "https://live.example.org/hls/muster/ab/index.m3u8"
        );
        for bad in [
            &[("MUSTER_HLS_RTSP_URL", "rtsp://127.0.0.1:8554")][..],
            &[("MUSTER_HLS_PUBLIC_URL", "https://live.example.org")],
            &[
                ("MUSTER_HLS_RTSP_URL", "http://127.0.0.1:8554"),
                ("MUSTER_HLS_PUBLIC_URL", "https://live.example.org"),
            ],
            &[
                ("MUSTER_HLS_RTSP_URL", "rtsp://127.0.0.1:8554/path"),
                ("MUSTER_HLS_PUBLIC_URL", "https://live.example.org"),
            ],
            &[
                ("MUSTER_HLS_RTSP_URL", "rtsp://127.0.0.1:8554"),
                ("MUSTER_HLS_PUBLIC_URL", "ftp://live.example.org"),
            ],
            &[
                ("MUSTER_HLS_RTSP_URL", "rtsp://127.0.0.1:8554"),
                ("MUSTER_HLS_PUBLIC_URL", "https://live.example.org/?a=1"),
            ],
            // A password to a public address.
            &[
                (
                    "MUSTER_HLS_RTSP_URL",
                    "rtsp://muster:secret@203.0.113.7:8554",
                ),
                ("MUSTER_HLS_PUBLIC_URL", "https://live.example.org"),
            ],
            &[
                (
                    "MUSTER_HLS_RTSP_URL",
                    "rtsp://muster:secret@[2001:db8::7]:8554",
                ),
                ("MUSTER_HLS_PUBLIC_URL", "https://live.example.org"),
            ],
        ] {
            assert!(Settings::from_env(env(bad)).is_err(), "{bad:?}");
        }
    }
}
