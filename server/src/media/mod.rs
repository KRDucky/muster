//! Media: the mediasoup engine, run in-process through the `mediasoup`
//! crate (`docs/backend/MEDIA.md` §9, Weft decision "Media engine: mediasoup
//! with Rust control for voice, video and screen share").
//!
//! Muster owns the media path. A community's room is placed on first use on
//! mediasoup `Router`s spread across workers (chosen round robin), and grows
//! onto more of them as it fills (see `Room`, MEDIA.md §16). Members reach it
//! through WebRTC transports they create over Muster's authenticated API: at
//! most one sending and one receiving transport each. They may produce only
//! the sources the server allows (`Source`: microphone, camera, screen and
//! screen audio).
//!
//! Clients never create consumers. The server makes them (`consume`), paused,
//! for the listeners routing decides on, and tells clients which exist.
//!
//! Media is optional. Without `MUSTER_MEDIA_LISTEN_IP` no workers start, the
//! `media.webrtc` capability is not advertised, and these endpoints answer
//! `503`.
//!
//! OBS and other WHIP clients send a member's screen share through `whip`,
//! when the instance's owner turns that on.

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    num::{NonZeroU8, NonZeroU32},
    ops::RangeInclusive,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get, post},
};
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use mediasoup::prelude::*;
use mediasoup::worker::WorkerLogLevel;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use actors::{Actors, Refused};

/// Requests a community's task holds before it answers `Busy`.
pub(crate) const MAILBOX: usize = 256;
use uuid::Uuid;

pub(crate) mod actors;
mod whip;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    permissions::{self, Need, Permission, Scope, Snapshot, Users},
};

/// Most workers a server may run: one per core is the most that helps.
const MAX_WORKERS: usize = 64;

/// Members a community's router takes, by default, before the next member
/// goes to a router of the community on another worker (`MEDIA.md` §16).
pub const ROUTER_PEERS: usize = 200;

/// The bitrate a new transport starts its bandwidth estimate at, in bit/s.
/// mediasoup's default (600 kbit/s) makes a 1080p stream take about 20 s to
/// reach full quality (`MEDIA.md` §9, "ramp").
const INITIAL_OUTGOING_BITRATE: u64 = 1_000_000;

/// The layers a new camera or screen consumer starts on. A viewer's first
/// frame waits for a key frame; at 1080p that frame is large and Chrome's
/// pacer holds it for about 300 ms, while the lowest layer's arrives at once
/// (bench: warm join p50 530 → 272 ms, `MEDIA.md` §11). mediasoup goes on
/// forwarding it until the higher layer's key frame is there, so the raise
/// that follows costs no gap.
const LOWEST_LAYERS: ConsumerLayers = ConsumerLayers {
    spatial_layer: 0,
    temporal_layer: None,
};

/// A video consumer's start on its lowest layers: `chosen` once its viewer
/// has picked layers, which the raise must then leave alone. Kept in the
/// consumer's app data, so it lives exactly as long as the consumer.
#[derive(Default)]
struct Layering {
    chosen: Mutex<bool>,
}

/// Raises a layered video consumer started on [`LOWEST_LAYERS`] to its top
/// layers the first time it forwards, unless its viewer has chosen layers by
/// then. A consumer with one layer has nothing to raise.
fn raise_once_forwarding(consumer: &Consumer) {
    if !matches!(
        consumer.r#type(),
        mediasoup::consumer::ConsumerType::Simulcast | mediasoup::consumer::ConsumerType::Svc
    ) || consumer.app_data().downcast_ref::<Layering>().is_none()
    {
        return;
    }
    let Some(mode) = consumer
        .rtp_parameters()
        .encodings
        .first()
        .map(|encoding| encoding.scalability_mode.clone())
    else {
        return;
    };
    let top = ConsumerLayers {
        spatial_layer: mode.spatial_layers().get() - 1,
        temporal_layer: Some(mode.temporal_layers().get() - 1),
    };
    // Weak: the handler lives in the consumer, which must not keep itself
    // open.
    let weak = consumer.downgrade();
    let runtime = tokio::runtime::Handle::current();
    let raised = AtomicBool::new(false);
    consumer
        .on_layers_change(move |layers| {
            if layers.is_none() || raised.swap(true, Ordering::SeqCst) {
                return;
            }
            let Some(consumer) = weak.upgrade() else {
                return;
            };
            runtime.spawn(async move {
                let Some(layering) = consumer.app_data().downcast_ref::<Layering>() else {
                    return;
                };
                let chosen = layering.chosen.lock().await;
                if !*chosen && !consumer.closed() {
                    // Closing races it; nothing is left to raise then.
                    let _ = consumer.set_preferred_layers(top).await;
                }
            });
        })
        .detach();
}

/// Where mediasoup listens, and how many workers it runs.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The address RTC sockets bind to.
    listen_ip: IpAddr,
    /// The address or host name clients are told to reach, when it differs
    /// from `listen_ip` (NAT, containers).
    announced_address: Option<String>,
    /// UDP ports RTC sockets bind in.
    rtc_ports: RangeInclusive<u16>,
    workers: usize,
    /// Whether OBS and other WHIP clients may send screen shares
    /// (`MUSTER_MEDIA_OBS_INGEST`): the owner's opt-in, as a stream costs
    /// the server what a screen share from the app does.
    obs_ingest: bool,
    /// Members a community's router takes before the next member goes to
    /// a router on another worker (`MUSTER_MEDIA_ROUTER_PEERS`).
    router_peers: usize,
}

impl Settings {
    /// Reads `MUSTER_MEDIA_LISTEN_IP` (required to turn media on),
    /// `MUSTER_MEDIA_ANNOUNCED_ADDRESS`, `MUSTER_MEDIA_RTC_PORTS`
    /// (default `40000-40999`), `MUSTER_MEDIA_WORKERS` (default 1),
    /// `MUSTER_MEDIA_ROUTER_PEERS` (default [`ROUTER_PEERS`]) and
    /// `MUSTER_MEDIA_OBS_INGEST` (`true` or `false`, the default).
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Result<Option<Self>> {
        let get = |name: &str| {
            var(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let Some(listen_ip) = get("MUSTER_MEDIA_LISTEN_IP") else {
            for name in [
                "MUSTER_MEDIA_ANNOUNCED_ADDRESS",
                "MUSTER_MEDIA_RTC_PORTS",
                "MUSTER_MEDIA_WORKERS",
                "MUSTER_MEDIA_ROUTER_PEERS",
                "MUSTER_MEDIA_OBS_INGEST",
            ] {
                if get(name).is_some() {
                    bail!("{name} needs MUSTER_MEDIA_LISTEN_IP");
                }
            }
            return Ok(None);
        };
        let listen_ip = listen_ip
            .parse()
            .context("MUSTER_MEDIA_LISTEN_IP must be an IP address")?;
        let rtc_ports =
            parse_ports(&get("MUSTER_MEDIA_RTC_PORTS").unwrap_or("40000-40999".into()))?;
        let workers = match get("MUSTER_MEDIA_WORKERS") {
            None => 1,
            Some(value) => value
                .parse()
                .ok()
                .filter(|count| (1..=MAX_WORKERS).contains(count))
                .with_context(|| {
                    format!("MUSTER_MEDIA_WORKERS must be a number from 1 to {MAX_WORKERS}")
                })?,
        };
        let router_peers = match get("MUSTER_MEDIA_ROUTER_PEERS") {
            None => ROUTER_PEERS,
            Some(value) => value
                .parse()
                .ok()
                .filter(|count| *count >= 1)
                .context("MUSTER_MEDIA_ROUTER_PEERS must be a number of at least 1")?,
        };
        let obs_ingest = match get("MUSTER_MEDIA_OBS_INGEST").as_deref() {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => bail!("MUSTER_MEDIA_OBS_INGEST must be true or false"),
        };
        Self::new(
            listen_ip,
            get("MUSTER_MEDIA_ANNOUNCED_ADDRESS"),
            rtc_ports,
            workers,
        )
        .map(|settings| {
            Some(
                settings
                    .with_obs_ingest(obs_ingest)
                    .with_router_peers(router_peers),
            )
        })
    }

    /// Sets how many members a community's router takes before the next
    /// goes to a router on another worker (at least 1).
    pub fn with_router_peers(mut self, peers: usize) -> Self {
        self.router_peers = peers.max(1);
        self
    }

    /// Turns OBS ingest on or off.
    pub fn with_obs_ingest(mut self, on: bool) -> Self {
        self.obs_ingest = on;
        self
    }

    pub fn new(
        listen_ip: IpAddr,
        announced_address: Option<String>,
        rtc_ports: RangeInclusive<u16>,
        workers: usize,
    ) -> Result<Self> {
        if listen_ip.is_unspecified() && announced_address.is_none() {
            bail!(
                "MUSTER_MEDIA_LISTEN_IP is {listen_ip}: set MUSTER_MEDIA_ANNOUNCED_ADDRESS \
                 to the address clients reach"
            );
        }
        if let Some(address) = &announced_address
            && (address.len() > 253
                || !address
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')))
        {
            bail!("MUSTER_MEDIA_ANNOUNCED_ADDRESS must be an IP address or host name");
        }
        if !(1..=MAX_WORKERS).contains(&workers) {
            bail!("MUSTER_MEDIA_WORKERS must be a number from 1 to {MAX_WORKERS}");
        }
        Ok(Self {
            listen_ip,
            announced_address,
            rtc_ports,
            workers,
            obs_ingest: false,
            router_peers: ROUTER_PEERS,
        })
    }

    fn listen_info(&self) -> ListenInfo {
        ListenInfo {
            protocol: Protocol::Udp,
            ip: self.listen_ip,
            announced_address: self.announced_address.clone(),
            expose_internal_ip: false,
            port: None,
            port_range: Some(self.rtc_ports.clone()),
            flags: None,
            send_buffer_size: None,
            recv_buffer_size: None,
        }
    }
}

/// `a-b`, unprivileged, `a <= b`.
fn parse_ports(value: &str) -> Result<RangeInclusive<u16>> {
    let range = value
        .split_once('-')
        .and_then(|(low, high)| Some((low.trim().parse().ok()?, high.trim().parse().ok()?)))
        .filter(|&(low, high): &(u16, u16)| low >= 1024 && low <= high)
        .map(|(low, high)| low..=high);
    range.context("MUSTER_MEDIA_RTC_PORTS must be a range such as 40000-40999, from port 1024 up")
}

/// What the router can carry. Opus asks for in-band FEC: audio loss
/// recovery is the client's (FEC and its jitter buffer), and consumers carry
/// the producer's parameters, so a sender that enables FEC reaches every
/// listener with it. VP8, H.264 and AV1 are for video (MEDIA.md §9).
fn codecs() -> Vec<RtpCodecCapability> {
    let feedback = vec![
        RtcpFeedback::Nack,
        RtcpFeedback::NackPli,
        RtcpFeedback::CcmFir,
        RtcpFeedback::GoogRemb,
        RtcpFeedback::TransportCc,
    ];
    let video = |mime_type, parameters| RtpCodecCapability::Video {
        mime_type,
        preferred_payload_type: None,
        clock_rate: NonZeroU32::new(90_000).expect("non-zero"),
        parameters,
        rtcp_feedback: feedback.clone(),
    };
    let h264 = |profile_level_id: &'static str| {
        video(
            MimeTypeVideo::H264,
            RtpCodecParametersParameters::from([
                ("packetization-mode", 1_u32.into()),
                ("level-asymmetry-allowed", 1_u32.into()),
                ("profile-level-id", profile_level_id.into()),
            ]),
        )
    };
    vec![
        RtpCodecCapability::Audio {
            mime_type: MimeTypeAudio::Opus,
            preferred_payload_type: None,
            clock_rate: NonZeroU32::new(48_000).expect("non-zero"),
            channels: NonZeroU8::new(2).expect("non-zero"),
            parameters: RtpCodecParametersParameters::from([("useinbandfec", 1_u32.into())]),
            rtcp_feedback: vec![RtcpFeedback::TransportCc],
        },
        video(MimeTypeVideo::Vp8, RtpCodecParametersParameters::default()),
        h264("42e01f"),
        video(MimeTypeVideo::AV1, RtpCodecParametersParameters::default()),
        // After the others, so browsers keep sending constrained baseline:
        // OBS and FFmpeg may declare these (MEDIA.md §12).
        h264("42001f"),
        h264("4d001f"),
        h264("64001f"),
    ]
}

/// Which way a transport carries media, seen from the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Send,
    Recv,
}

/// What a producer captures. The server decides which sources a member may
/// send (`voice::may_send`) and who receives each (`voice::routing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Microphone,
    Camera,
    /// A shared screen or window.
    Screen,
    /// The sound of a shared screen.
    ScreenAudio,
}

impl Source {
    pub fn kind(self) -> MediaKind {
        match self {
            Self::Microphone | Self::ScreenAudio => MediaKind::Audio,
            Self::Camera | Self::Screen => MediaKind::Video,
        }
    }
}

/// A member's transport: WebRTC for clients, plain RTP for tests and tools
/// that send or receive media without ICE and DTLS.
#[derive(Clone, Debug)]
enum MemberTransport {
    WebRtc(WebRtcTransport),
    Plain(PlainTransport),
}

impl MemberTransport {
    fn id(&self) -> TransportId {
        match self {
            Self::WebRtc(transport) => transport.id(),
            Self::Plain(transport) => transport.id(),
        }
    }

    async fn produce(&self, options: ProducerOptions) -> Result<Producer, ProduceError> {
        match self {
            Self::WebRtc(transport) => transport.produce(options).await,
            Self::Plain(transport) => transport.produce(options).await,
        }
    }

    async fn consume(&self, options: ConsumerOptions) -> Result<Consumer, ConsumeError> {
        match self {
            Self::WebRtc(transport) => transport.consume(options).await,
            Self::Plain(transport) => transport.consume(options).await,
        }
    }
}

/// A router codec's MIME type, as `video/H264`. (The WHIP planner takes
/// retransmission from the offer, so dropping `video/rtx` loses nothing.)
fn codec_capability_mime(
    codec: &mediasoup::types::rtp_parameters::RtpCodecCapabilityFinalized,
) -> String {
    serde_json::to_value(codec)
        .ok()
        .and_then(|value| value["mimeType"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A codec's MIME type, as `video/H264`.
fn codec_mime(codec: &RtpCodecParameters) -> String {
    serde_json::to_value(codec)
        .ok()
        .and_then(|value| value["mimeType"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A member's source sent out of the engine over plain RTP (see
/// [`Media::outlet`]): dropping it closes both.
pub struct Outlet {
    pub transport: PlainTransport,
    pub consumer: Consumer,
}

impl Outlet {
    /// The local RTP and RTCP ports it sends from.
    pub fn ports(&self) -> (u16, u16) {
        let rtcp = self
            .transport
            .rtcp_tuple()
            .map(|tuple| tuple.local_port())
            .unwrap_or_default();
        (self.transport.tuple().local_port(), rtcp)
    }

    /// Starts sending to `ip`'s `rtp` and `rtcp` ports.
    pub async fn connect(&self, ip: IpAddr, rtp: u16, rtcp: u16) -> Result<()> {
        self.transport
            .connect(PlainTransportRemoteParameters {
                ip: Some(ip),
                port: Some(rtp),
                rtcp_port: Some(rtcp),
                srtp_parameters: None,
            })
            .await?;
        self.consumer.resume().await?;
        Ok(())
    }
}

/// One member's media in one community.
#[derive(Default)]
///
/// Producers and consumers each hold their transport open, so the engine is
/// their only long-lived owner: dropping them here is what closes them.
struct Peer {
    /// Which of the community's routers the member's transports are on.
    router: usize,
    transports: HashMap<Direction, MemberTransport>,
    producers: HashMap<Source, Producer>,
    /// What the member receives, on its receiving transport, by producer.
    consumers: HashMap<ProducerId, Consumer>,
    /// The consumers among those that have run at least once (the member
    /// has heard that speaker), kept when the member may no longer know of
    /// the speaker otherwise.
    heard: HashSet<ProducerId>,
    /// What the member's client can receive, given with its receiving
    /// transport.
    rtp_capabilities: Option<RtpCapabilities>,
    /// A stream from OBS or another WHIP client: its own transport, which
    /// the member's API calls cannot reach, and the sources it sends.
    ingest: Option<Ingest>,
}

struct Ingest {
    transport: WebRtcTransport,
    sources: Vec<Source>,
}

impl Peer {
    /// Ends the WHIP stream, with what it sends.
    fn end_ingest(&mut self) -> bool {
        let Some(ingest) = self.ingest.take() else {
            return false;
        };
        for source in ingest.sources {
            self.producers.remove(&source);
        }
        true
    }

    /// Ends the WHIP stream once none of what it sent remains.
    fn end_empty_ingest(&mut self) {
        if let Some(ingest) = &self.ingest
            && !ingest
                .sources
                .iter()
                .any(|source| self.producers.contains_key(source))
        {
            self.ingest = None;
        }
    }

    fn is_empty(&self) -> bool {
        self.transports.is_empty() && self.ingest.is_none()
    }
}

/// A community's routers and the members using them. The first router
/// takes members until it has `router_peers`; then the community gets a
/// router on another worker, up to one on each, and so on (`MEDIA.md` §16).
/// What a member sends reaches listeners on another router through a pipe.
struct Room {
    routers: Vec<Shard>,
    peers: HashMap<Uuid, Peer>,
    /// A producer piped into another of the community's routers, by its id
    /// and that router, while a listener there consumes it.
    pipes: HashMap<(ProducerId, usize), Pipe>,
}

/// One of a community's routers, and the worker it runs on.
struct Shard {
    router: mediasoup::router::Router,
    worker: usize,
    _load: Load,
}

/// Counts a router against its worker for as long as it exists, so router
/// placement sees every room's routers without looking into the rooms.
struct Load {
    loads: Arc<std::sync::Mutex<Vec<usize>>>,
    worker: usize,
}

impl Drop for Load {
    fn drop(&mut self) {
        held(&self.loads)[self.worker] -= 1;
    }
}

/// A short-held `std` lock, poison ignored (its holders never panic midway).
fn held<T>(lock: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What every community shares: the workers and their load, and which
/// community and member each transport belongs to.
struct Engine {
    settings: Settings,
    workers: Vec<Worker>,
    next: AtomicUsize,
    /// Routers on each worker, across every community.
    loads: Arc<std::sync::Mutex<Vec<usize>>>,
    /// Transport id to its community and member.
    owners: std::sync::Mutex<HashMap<TransportId, (Uuid, Uuid)>>,
}

impl Engine {
    /// A new router on `worker`, counted against it while it exists.
    async fn router(&self, worker: usize) -> ApiResult<Shard> {
        let router = self.workers[worker]
            .create_router(RouterOptions::new(codecs()))
            .await
            .map_err(ApiError::internal)?;
        held(&self.loads)[worker] += 1;
        Ok(Shard {
            router,
            worker,
            _load: Load {
                loads: self.loads.clone(),
                worker,
            },
        })
    }

    /// The community's room, created on the next worker in turn.
    async fn room<'a>(&self, rooms: &'a mut Rooms, community: Uuid) -> ApiResult<&'a mut Room> {
        use std::collections::hash_map::Entry;
        match rooms.by_community.entry(community) {
            Entry::Occupied(room) => Ok(room.into_mut()),
            Entry::Vacant(slot) => {
                let engine = self;
                let index = engine.next.fetch_add(1, Ordering::Relaxed) % engine.workers.len();
                let shard = engine.router(index).await?;
                Ok(slot.insert(Room {
                    routers: vec![shard],
                    peers: HashMap::new(),
                    pipes: HashMap::new(),
                }))
            }
        }
    }
    /// Which of `community`'s routers `user` is on, placing a newcomer on
    /// the first with room, else on a new router on a worker the community
    /// has none on (the least busy), else on its emptiest router.
    async fn place(&self, rooms: &mut Rooms, community: Uuid, user: Uuid) -> ApiResult<usize> {
        if let Some(peer) = rooms
            .by_community
            .get(&community)
            .and_then(|room| room.peers.get(&user))
        {
            return Ok(peer.router);
        }
        let busy = held(&self.loads).clone();
        let room = self.room(rooms, community).await?;
        let mut members = vec![0_usize; room.routers.len()];
        for peer in room.peers.values() {
            members[peer.router] += 1;
        }
        if let Some(index) = members
            .iter()
            .position(|&count| count < self.settings.router_peers)
        {
            return Ok(index);
        }
        let free = (0..self.workers.len())
            .filter(|worker| room.routers.iter().all(|shard| shard.worker != *worker))
            .min_by_key(|worker| busy[*worker]);
        if let Some(worker) = free {
            room.routers.push(self.router(worker).await?);
            return Ok(room.routers.len() - 1);
        }
        Ok((0..members.len())
            .min_by_key(|index| members[*index])
            .expect("a room has a router"))
    }
    fn owners(&self) -> std::sync::MutexGuard<'_, HashMap<TransportId, (Uuid, Uuid)>> {
        held(&self.owners)
    }
}

/// A producer's copy on another router (same id), fed by a consumer on
/// its own: dropping them closes both.
struct Pipe {
    _consumer: Consumer,
    _producer: Producer,
}

#[derive(Default)]
struct Rooms {
    by_community: HashMap<Uuid, Room>,
}

impl Rooms {
    /// An actor's rooms (only ever its own community's) once that room is gone.
    fn is_idle(&self) -> bool {
        self.by_community.is_empty()
    }

    /// Closes `listener`'s receiving transport in `community`, with its
    /// consumers (added to `closed`), forgetting them once nothing is left.
    fn cut_off(
        &mut self,
        owners: &mut HashMap<TransportId, (Uuid, Uuid)>,
        community: Uuid,
        listener: Uuid,
        closed: &mut Vec<(Uuid, ConsumerId)>,
    ) {
        let Some(peer) = self
            .by_community
            .get_mut(&community)
            .and_then(|room| room.peers.get_mut(&listener))
        else {
            return;
        };
        if let Some(transport) = peer.transports.remove(&Direction::Recv) {
            owners.remove(&transport.id());
        }
        for (_, consumer) in peer.consumers.drain() {
            closed.push((listener, consumer.id()));
        }
        self.tidy(community, listener);
    }

    /// Forgets `user` in `community` once they have nothing left there, and
    /// the room once it has no one.
    fn tidy(&mut self, community: Uuid, user: Uuid) {
        let Some(room) = self.by_community.get_mut(&community) else {
            return;
        };
        if room.peers.get(&user).is_some_and(Peer::is_empty) {
            room.peers.remove(&user);
        }
        if room.peers.is_empty() {
            // Dropping the router closes it.
            self.by_community.remove(&community);
        }
    }
}

/// The running engine: its workers and every community's router.
pub struct Media {
    /// Keeps the workers' threads alive.
    _manager: WorkerManager,
    /// Told when a worker dies (`died`).
    died: Arc<tokio::sync::Notify>,
    engine: Arc<Engine>,
    /// Each community's room, in a task of its own (`actors`).
    rooms: Actors<Rooms>,
}

impl std::fmt::Debug for Media {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Media")
            .field("settings", &self.engine.settings)
            .finish_non_exhaustive()
    }
}

impl Media {
    /// Starts `settings.workers` workers.
    pub async fn start(settings: Settings) -> Result<Self> {
        let manager = WorkerManager::new();
        let died = Arc::new(tokio::sync::Notify::new());
        let mut workers = Vec::with_capacity(settings.workers);
        for _ in 0..settings.workers {
            let mut worker_settings = WorkerSettings::default();
            worker_settings.log_level = WorkerLogLevel::Warn;
            let worker = manager
                .create_worker(worker_settings)
                .await
                .context("Failed to start a media worker")?;
            worker
                .on_dead({
                    let died = died.clone();
                    move |result| {
                        tracing::error!(?result, "Media worker died");
                        died.notify_one();
                    }
                })
                .detach();
            workers.push(worker);
        }
        tracing::info!(workers = workers.len(), ports = ?settings.rtc_ports, "Media engine started");
        Ok(Self {
            _manager: manager,
            died,
            engine: Arc::new(Engine {
                loads: Arc::new(std::sync::Mutex::new(vec![0; workers.len()])),
                settings,
                workers,
                next: AtomicUsize::new(0),
                owners: std::sync::Mutex::default(),
            }),
            rooms: Actors::new(MAILBOX, Rooms::is_idle),
        })
    }

    /// Whether `community` has a room (a router), from inside its task.
    #[cfg(test)]
    async fn has_room(&self, community: Uuid) -> bool {
        self.on(community, move |_engine, rooms| {
            async move { rooms.by_community.contains_key(&community) }.boxed()
        })
        .await
        .expect("answered")
    }

    /// What `look` sees of `community`'s room, from inside its task.
    #[cfg(test)]
    async fn peek<R: Send + 'static>(
        &self,
        community: Uuid,
        look: impl FnOnce(&Room) -> R + Send + 'static,
    ) -> R {
        self.on(community, move |_engine, rooms| {
            async move { look(&rooms.by_community[&community]) }.boxed()
        })
        .await
        .expect("answered")
    }

    /// Holds `community`'s task busy until `until` resolves (or is
    /// dropped); returns once the holding job runs.
    #[cfg(test)]
    pub(crate) async fn hold(
        self: &Arc<Self>,
        community: Uuid,
        until: tokio::sync::oneshot::Receiver<()>,
    ) {
        let (running, started) = tokio::sync::oneshot::channel();
        let media = self.clone();
        tokio::spawn(async move {
            media
                .on(community, move |_engine, _rooms| {
                    async move {
                        let _ = running.send(());
                        let _ = until.await;
                    }
                    .boxed()
                })
                .await
        });
        started.await.expect("the hold runs");
    }

    /// Routers on each worker, across every community.
    #[cfg(test)]
    pub(crate) fn loads(&self) -> Vec<usize> {
        held(&self.engine.loads).clone()
    }

    /// Runs `request` in `community`'s own task, after the requests before
    /// it there; other communities never wait on it.
    async fn on<R: Send + 'static>(
        &self,
        community: Uuid,
        request: impl for<'a> FnOnce(Arc<Engine>, &'a mut Rooms) -> BoxFuture<'a, R> + Send + 'static,
    ) -> ApiResult<R> {
        let engine = self.engine.clone();
        self.rooms
            .ask(community, move |rooms| request(engine, rooms))
            .await
            .map_err(|refused| match refused {
                Refused::Busy => ApiError::unavailable("Voice is busy, try again"),
                Refused::Failed => ApiError::internal("voice request failed"),
            })
    }

    /// [`Self::on`], waiting for room when the community's mailbox is full:
    /// for the background check, which must not skip a community.
    async fn on_waiting<R: Send + 'static>(
        &self,
        community: Uuid,
        request: impl for<'a> FnOnce(Arc<Engine>, &'a mut Rooms) -> BoxFuture<'a, R> + Send + 'static,
    ) -> ApiResult<R> {
        let engine = self.engine.clone();
        self.rooms
            .ask_waiting(community, move |rooms| request(engine, rooms))
            .await
            .map_err(|_| ApiError::internal("voice request failed"))
    }

    /// [`Self::on`] for an answer with a default, which a refusal gives
    /// (and logs).
    async fn on_or_default<R: Default + Send + 'static>(
        &self,
        community: Uuid,
        request: impl for<'a> FnOnce(Arc<Engine>, &'a mut Rooms) -> BoxFuture<'a, R> + Send + 'static,
    ) -> R {
        self.on(community, request).await.unwrap_or_else(|error| {
            tracing::warn!(%community, error = error.message(), "Voice request refused");
            R::default()
        })
    }

    /// Resolves once a worker has died. Voice cannot recover in-process,
    /// so the server shuts down and exits with an error for its service
    /// manager to restart it.
    pub async fn died(&self) {
        self.died.notified().await;
    }

    /// `ok` while every worker runs.
    pub fn probe(&self) -> &'static str {
        if self.engine.workers.iter().any(Worker::closed) {
            "unavailable"
        } else {
            "ok"
        }
    }

    /// The community router's RTP capabilities (every router of a
    /// community has the same).
    pub async fn capabilities(&self, community: Uuid) -> ApiResult<RtpCapabilitiesFinalized> {
        self.on(community, move |engine, rooms| {
            async move {
                Ok(engine.room(rooms, community).await?.routers[0]
                    .router
                    .rtp_capabilities()
                    .clone())
            }
            .boxed()
        })
        .await?
    }

    /// How many members are on each of `community`'s routers, in order.
    pub async fn placement(&self, community: Uuid) -> Vec<usize> {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                let Some(room) = rooms.by_community.get(&community) else {
                    return Vec::new();
                };
                let mut members = vec![0; room.routers.len()];
                for peer in room.peers.values() {
                    members[peer.router] += 1;
                }
                members
            }
            .boxed()
        })
        .await
    }

    /// A new WebRTC transport for `user` in `community`, replacing the one
    /// in the same direction, if any. Unchecked: for tests and tools; HTTP
    /// handlers use [`open_transport`], which checks inside the task.
    pub async fn create_transport(
        &self,
        community: Uuid,
        user: Uuid,
        direction: Direction,
        rtp_capabilities: Option<RtpCapabilities>,
    ) -> ApiResult<WebRtcTransport> {
        self.create_transport_checked(community, user, direction, rtp_capabilities, unchecked())
            .await
    }

    /// [`Self::create_transport`], after `guard` allows it, checked inside
    /// the community's task so nothing can change between the check and
    /// the transport.
    pub(crate) async fn create_transport_checked(
        &self,
        community: Uuid,
        user: Uuid,
        direction: Direction,
        rtp_capabilities: Option<RtpCapabilities>,
        guard: Guard,
    ) -> ApiResult<WebRtcTransport> {
        self.on(community, move |engine, rooms| {
            async move {
                guard.await?;
                crate::pause::point_in("media.transport.checked", user).await;
                let router = engine.place(rooms, community, user).await?;
                let room = &rooms.by_community[&community];
                let mut options = WebRtcTransportOptions::new(WebRtcTransportListenInfos::new(
                    engine.settings.listen_info(),
                ));
                options.initial_available_outgoing_bitrate = INITIAL_OUTGOING_BITRATE;
                let transport = room.routers[router]
                    .router
                    .create_webrtc_transport(options)
                    .await
                    .map_err(ApiError::internal)?;
                Self::attach(
                    &mut engine.owners(),
                    rooms,
                    community,
                    user,
                    router,
                    direction,
                    rtp_capabilities,
                    MemberTransport::WebRtc(transport.clone()),
                );
                Ok(transport)
            }
            .boxed()
        })
        .await?
    }

    /// A plain RTP transport for `user` in `community`, replacing the one in
    /// the same direction, if any: for tests and tools that carry real media
    /// without ICE and DTLS. A sending one learns its peer from the first
    /// packet; a receiving one sends to `remote` and can receive every codec
    /// the router has.
    pub async fn plain_transport(
        &self,
        community: Uuid,
        user: Uuid,
        remote: Option<SocketAddr>,
    ) -> Result<PlainTransport> {
        self.on(community, move |engine, rooms| {
            async move {
                let router = engine
                    .place(rooms, community, user)
                    .await
                    .map_err(|error| anyhow::anyhow!("{}", error.message()))?;
                let room = &rooms.by_community[&community];
                let mut options = PlainTransportOptions::new(engine.settings.listen_info());
                options.rtcp_mux = true;
                options.comedia = remote.is_none();
                let transport = room.routers[router]
                    .router
                    .create_plain_transport(options)
                    .await?;
                let (direction, capabilities) = match remote {
                    None => (Direction::Send, None),
                    Some(remote) => {
                        transport
                            .connect(PlainTransportRemoteParameters {
                                ip: Some(remote.ip()),
                                port: Some(remote.port()),
                                rtcp_port: None,
                                srtp_parameters: None,
                            })
                            .await?;
                        let capabilities = room.routers[router].router.rtp_capabilities().clone();
                        let capabilities =
                            serde_json::from_value(serde_json::to_value(capabilities)?)?;
                        (Direction::Recv, Some(capabilities))
                    }
                };
                Self::attach(
                    &mut engine.owners(),
                    rooms,
                    community,
                    user,
                    router,
                    direction,
                    capabilities,
                    MemberTransport::Plain(transport.clone()),
                );
                Ok(transport)
            }
            .boxed()
        })
        .await
        .map_err(|error| anyhow::anyhow!("{}", error.message()))?
    }

    /// Makes `transport` `user`'s one in `direction`, closing the old one.
    #[allow(clippy::too_many_arguments)] // Until the room is passed alone (one community per actor).
    fn attach(
        owners: &mut HashMap<TransportId, (Uuid, Uuid)>,
        rooms: &mut Rooms,
        community: Uuid,
        user: Uuid,
        router: usize,
        direction: Direction,
        rtp_capabilities: Option<RtpCapabilities>,
        transport: MemberTransport,
    ) {
        let id = transport.id();
        let room = rooms.by_community.get_mut(&community).expect("created");
        let peer = room.peers.entry(user).or_insert_with(|| Peer {
            router,
            ..Peer::default()
        });
        if direction == Direction::Recv {
            peer.rtp_capabilities = rtp_capabilities;
        }
        let old = peer.transports.insert(direction, transport);
        // Producers and consumers live on the transport they replace.
        match direction {
            Direction::Send => {
                let ingest = peer.ingest.as_ref().map(|i| i.sources.clone());
                peer.producers
                    .retain(|source, _| ingest.as_ref().is_some_and(|i| i.contains(source)));
            }
            Direction::Recv => peer.consumers.clear(),
        }
        if let Some(old) = old {
            owners.remove(&old.id());
        }
        owners.insert(id, (community, user));
    }

    /// `user`'s transport `id`, with its direction and community.
    async fn owned(
        &self,
        id: TransportId,
        user: Uuid,
    ) -> ApiResult<(Uuid, Direction, MemberTransport)> {
        let community = self
            .engine
            .owners()
            .get(&id)
            .map(|&(community, _)| community)
            .ok_or_else(ApiError::not_found)?;
        self.on(community, move |engine, rooms| {
            async move {
                let &(community, owner) =
                    engine.owners().get(&id).ok_or_else(ApiError::not_found)?;
                if owner != user {
                    return Err(ApiError::not_found());
                }
                let peer = &rooms.by_community[&community].peers[&user];
                let (direction, transport) = peer
                    .transports
                    .iter()
                    .find(|(_, transport)| transport.id() == id)
                    .ok_or_else(ApiError::not_found)?;
                Ok((community, *direction, transport.clone()))
            }
            .boxed()
        })
        .await?
    }

    /// Closes `user`'s transport `id`, with its producers and consumers.
    /// Returns its community.
    pub async fn close_transport(&self, id: TransportId, user: Uuid) -> ApiResult<Uuid> {
        let community = self
            .engine
            .owners()
            .get(&id)
            .map(|&(community, _)| community)
            .ok_or_else(ApiError::not_found)?;
        self.on(community, move |engine, rooms| {
            async move {
                let &(community, owner) =
                    engine.owners().get(&id).ok_or_else(ApiError::not_found)?;
                if owner != user {
                    return Err(ApiError::not_found());
                }
                engine.owners().remove(&id);
                let room = rooms.by_community.get_mut(&community).expect("owned");
                let peer = room.peers.get_mut(&user).expect("owned");
                peer.transports.retain(|_, transport| transport.id() != id);
                if !peer.transports.contains_key(&Direction::Send) {
                    let ingest = peer.ingest.as_ref().map(|i| i.sources.clone());
                    peer.producers
                        .retain(|source, _| ingest.as_ref().is_some_and(|i| i.contains(source)));
                }
                if !peer.transports.contains_key(&Direction::Recv) {
                    peer.consumers.clear();
                }
                if peer.is_empty() {
                    room.peers.remove(&user);
                }
                if room.peers.is_empty() {
                    // Dropping the router closes it.
                    rooms.by_community.remove(&community);
                }
                Ok(community)
            }
            .boxed()
        })
        .await?
    }

    /// A producer of `source` on `user`'s sending transport `id`. Unchecked:
    /// for tests and tools; HTTP handlers use `produce_checked`, which
    /// checks inside the task.
    pub async fn produce(
        &self,
        id: TransportId,
        user: Uuid,
        source: Source,
        parameters: RtpParameters,
    ) -> ApiResult<ProducerId> {
        self.produce_checked(id, user, source, parameters, unchecked())
            .await
    }

    /// [`Self::produce`], after `guard` allows it, inside the community's
    /// task.
    pub(crate) async fn produce_checked(
        &self,
        id: TransportId,
        user: Uuid,
        source: Source,
        mut parameters: RtpParameters,
        guard: Guard,
    ) -> ApiResult<ProducerId> {
        let community = self
            .engine
            .owners()
            .get(&id)
            .map(|&(community, _)| community)
            .ok_or_else(ApiError::not_found)?;
        self.on(community, move |engine, rooms| {
            async move {
                guard.await?;
                let &(community, owner) =
                    engine.owners().get(&id).ok_or_else(ApiError::not_found)?;
                if owner != user {
                    return Err(ApiError::not_found());
                }
                let peer = rooms
                    .by_community
                    .get_mut(&community)
                    .and_then(|room| room.peers.get_mut(&user))
                    .expect("owned");
                let transport = match peer.transports.get(&Direction::Send) {
                    Some(transport) if transport.id() == id => transport.clone(),
                    _ => {
                        return Err(ApiError::conflict(
                            "Media is produced on a sending transport",
                        ));
                    }
                };
                if peer.producers.contains_key(&source) {
                    return Err(ApiError::conflict("That source is already being sent"));
                }
                // Browsers may leave the CNAME empty. mediasoup's Node library fills
                // one in; the Rust crate does not, and the worker rejects an empty one.
                if parameters.rtcp.cname.as_deref().is_none_or(str::is_empty) {
                    parameters.rtcp.cname = Some(user.simple().to_string());
                }
                let producer = transport
                    .produce(ProducerOptions::new(source.kind(), parameters))
                    .await
                    .map_err(media_rejected)?;
                let id = producer.id();
                peer.producers.insert(source, producer);
                Ok(id)
            }
            .boxed()
        })
        .await?
    }

    /// Whether OBS and other WHIP clients may send screen shares.
    pub fn obs_ingest(&self) -> bool {
        self.engine.settings.obs_ingest
    }

    /// Starts `user`'s WHIP stream in `community` from `offer`, replacing
    /// one they were sending: a transport of its own, connected with the
    /// client's DTLS parameters, and a producer per section (the video as
    /// their screen, the sound as its sound). Unchecked, for tests; WHIP
    /// publish uses `ingest_checked`. `409` while they share one from the
    /// app; on any failure nothing of it remains.
    #[cfg(test)]
    async fn ingest(
        &self,
        community: Uuid,
        user: Uuid,
        offer: &whip::Offer,
        h264_only: bool,
    ) -> ApiResult<(WebRtcTransport, whip::Plan)> {
        self.ingest_checked(
            community,
            user,
            offer,
            async move { Ok(h264_only) }.boxed(),
            unchecked(),
        )
        .await
    }

    /// [`Self::ingest`], after `guard` allows it, inside the community's
    /// task. Whether only H.264 is taken (`h264_only`) is decided there
    /// too, after the guard, so a broadcast turned on meanwhile counts.
    async fn ingest_checked(
        &self,
        community: Uuid,
        user: Uuid,
        offer: &whip::Offer,
        h264_only: BoxFuture<'static, ApiResult<bool>>,
        guard: Guard,
    ) -> ApiResult<(WebRtcTransport, whip::Plan)> {
        let offer = offer.clone();
        self.on(community, move |engine, rooms| {
            async move {
                guard.await?;
                let h264_only = h264_only.await?;
                let router = engine.place(rooms, community, user).await?;
                let room = rooms.by_community.get_mut(&community).expect("placed");
                let all = room.routers[router].router.rtp_capabilities().clone();
                // In a broadcast channel, the video can only be H.264 (`hls`): the
                // plan picks it or refuses, before the stream running is touched.
                let planned = if h264_only {
                    let mut capabilities = all.clone();
                    capabilities.codecs.retain(|codec| {
                        let mime = codec_capability_mime(codec);
                        !mime.starts_with("video/") || mime.eq_ignore_ascii_case(crate::hls::H264)
                    });
                    offer.plan(&capabilities).map_err(|error| {
                        // Refused only for its codec: say so.
                        if offer.plan(&all).is_ok() {
                            crate::hls::not_h264()
                        } else {
                            error
                        }
                    })
                } else {
                    offer.plan(&all)
                };
                let plan = match planned {
                    Ok(plan) => plan,
                    Err(error) => {
                        // A newcomer's room may have just been made for this.
                        rooms.tidy(community, user);
                        return Err(error);
                    }
                };
                // Refusals leave the running stream alone: it is replaced only once
                // the new one is made.
                if let Some(peer) = room.peers.get(&user) {
                    let streaming = peer.ingest.as_ref().map(|i| i.sources.as_slice());
                    let from_app = |source: &Source| {
                        peer.producers.contains_key(source)
                            && !streaming.is_some_and(|sources| sources.contains(source))
                    };
                    if plan
                        .sections
                        .iter()
                        .any(|planned| from_app(&planned.source))
                    {
                        return Err(ApiError::conflict(
                            "A screen is already being shared from the app",
                        ));
                    }
                }
                let made = async {
                    let mut options = WebRtcTransportOptions::new(WebRtcTransportListenInfos::new(
                        engine.settings.listen_info(),
                    ));
                    options.initial_available_outgoing_bitrate = INITIAL_OUTGOING_BITRATE;
                    let transport = room.routers[router]
                        .router
                        .create_webrtc_transport(options)
                        .await
                        .map_err(ApiError::internal)?;
                    transport
                        .connect(WebRtcTransportRemoteParameters {
                            dtls_parameters: plan.remote.clone(),
                        })
                        .await
                        .map_err(media_rejected)?;
                    let mut producers = Vec::new();
                    for planned in &plan.sections {
                        let mut parameters = planned.parameters.clone();
                        if parameters.rtcp.cname.as_deref().is_none_or(str::is_empty) {
                            parameters.rtcp.cname = Some(user.simple().to_string());
                        }
                        let producer = transport
                            .produce(ProducerOptions::new(planned.source.kind(), parameters))
                            .await
                            .map_err(media_rejected)?;
                        producers.push((planned.source, producer));
                    }
                    ApiResult::Ok((transport, producers))
                }
                .await;
                let (transport, producers) = match made {
                    Ok(made) => made,
                    Err(error) => {
                        rooms.tidy(community, user);
                        return Err(error);
                    }
                };
                let peer = room.peers.entry(user).or_insert_with(|| Peer {
                    router,
                    ..Peer::default()
                });
                peer.end_ingest();
                let sources = producers.iter().map(|(source, _)| *source).collect();
                peer.producers.extend(producers);
                peer.ingest = Some(Ingest {
                    transport: transport.clone(),
                    sources,
                });
                Ok((transport, plan))
            }
            .boxed()
        })
        .await?
    }

    /// Ends `user`'s WHIP stream in `community` (only if it is on transport
    /// `id`, when given), with what it sends. `false` when there was none.
    pub(crate) async fn end_ingest(
        &self,
        community: Uuid,
        user: Uuid,
        id: Option<TransportId>,
    ) -> bool {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                let Some(room) = rooms.by_community.get_mut(&community) else {
                    return false;
                };
                let Some(peer) = room.peers.get_mut(&user) else {
                    return false;
                };
                if id.is_some_and(|id| {
                    peer.ingest
                        .as_ref()
                        .is_none_or(|ingest| ingest.transport.id() != id)
                }) {
                    return false;
                }
                let ended = peer.end_ingest();
                rooms.tidy(community, user);
                ended
            }
            .boxed()
        })
        .await
    }

    /// The codec `user` sends `source` in, in `community` (`video/H264`,
    /// `audio/opus`, …), if they send it.
    pub async fn codec(&self, community: Uuid, user: Uuid, source: Source) -> Option<String> {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                let producer = rooms
                    .by_community
                    .get(&community)?
                    .peers
                    .get(&user)?
                    .producers
                    .get(&source)?;
                let codec = producer.rtp_parameters().codecs.first()?;
                Some(codec_mime(codec))
            }
            .boxed()
        })
        .await
    }

    /// An outlet for `user`'s `source` in `community`: a plain RTP
    /// transport on their router with a paused consumer of it, which sends
    /// once connected. For handing a stream to another server (HLS, §17):
    /// the routing never sees it, and it closes when dropped or when the
    /// producer goes.
    pub async fn outlet(&self, community: Uuid, user: Uuid, source: Source) -> ApiResult<Outlet> {
        self.on(community, move |engine, rooms| async move {
        let room = rooms
            .by_community
            .get(&community)
            .ok_or_else(ApiError::not_found)?;
        let peer = room.peers.get(&user).ok_or_else(ApiError::not_found)?;
        let producer = peer
            .producers
            .get(&source)
            .ok_or_else(ApiError::not_found)?;
        let router = &room.routers[peer.router].router;
        let mut options = PlainTransportOptions::new(engine.settings.listen_info());
        options.rtcp_mux = false;
        options.comedia = false;
        let transport = router
            .create_plain_transport(options)
            .await
            .map_err(ApiError::internal)?;
        // Only the producer's own codec, without retransmission or header
        // extensions: the receiving end takes plain RTP.
        let finalized = router.rtp_capabilities();
        let wanted = producer
            .rtp_parameters()
            .codecs
            .first()
            .map(codec_mime)
            .unwrap_or_default();
        let capabilities: RtpCapabilities = serde_json::from_value(serde_json::json!({
            "codecs": serde_json::to_value(&finalized.codecs)
                .map_err(ApiError::internal)?
                .as_array()
                .into_iter()
                .flatten()
                .filter(|codec| codec["mimeType"].as_str().is_some_and(|mime| mime.eq_ignore_ascii_case(&wanted)))
                .cloned()
                .collect::<Vec<_>>(),
            "headerExtensions": [],
        }))
        .map_err(ApiError::internal)?;
        let mut consume = ConsumerOptions::new(producer.id(), capabilities);
        consume.paused = true;
        let consumer = transport.consume(consume).await.map_err(media_rejected)?;
        Ok(Outlet {
            transport,
            consumer,
        })

}.boxed()).await?
    }

    /// Communities with a router.
    pub async fn communities(&self) -> Vec<Uuid> {
        self.rooms.keys()
    }

    /// Runs `act` inside `community`'s task with who has a transport there
    /// now, so no one connects or leaves while it acts on that list. Waits
    /// for room when the task is busy.
    pub(crate) async fn with_members<R: Send + 'static>(
        &self,
        community: Uuid,
        act: impl FnOnce(HashSet<Uuid>) -> BoxFuture<'static, R> + Send + 'static,
    ) -> ApiResult<R> {
        self.on_waiting(community, move |_engine, rooms| {
            let members = rooms
                .by_community
                .get(&community)
                .map(|room| room.peers.keys().copied().collect())
                .unwrap_or_default();
            act(members)
        })
        .await
    }

    /// Members with a transport in `community`.
    pub async fn members(&self, community: Uuid) -> Vec<Uuid> {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                rooms
                    .by_community
                    .get(&community)
                    .map(|room| room.peers.keys().copied().collect())
                    .unwrap_or_default()
            }
            .boxed()
        })
        .await
    }

    /// What each member sends in `community`: member and source.
    pub async fn senders(&self, community: Uuid) -> Vec<(Uuid, Source)> {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                rooms
                    .by_community
                    .get(&community)
                    .map(|room| {
                        room.peers
                            .iter()
                            .flat_map(|(user, peer)| {
                                peer.producers.keys().map(move |source| (*user, *source))
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            }
            .boxed()
        })
        .await
    }

    /// Members sending a microphone in `community`.
    pub async fn speakers(&self, community: Uuid) -> Vec<Uuid> {
        self.senders(community)
            .await
            .into_iter()
            .filter(|(_, source)| *source == Source::Microphone)
            .map(|(user, _)| user)
            .collect()
    }

    /// Closes `user`'s producer of `source` in `community`, and with it
    /// every consumer of it: the server taking down what a member may no
    /// longer send. The producer's id, if there was one.
    pub async fn stop(&self, community: Uuid, user: Uuid, source: Source) -> Option<ProducerId> {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                let peer = rooms
                    .by_community
                    .get_mut(&community)?
                    .peers
                    .get_mut(&user)?;
                // Dropping the producer closes it, and its consumers with it.
                let stopped = peer.producers.remove(&source).map(|producer| producer.id());
                peer.end_empty_ingest();
                rooms.tidy(community, user);
                stopped
            }
            .boxed()
        })
        .await
    }

    /// Closes `user`'s producer `id`, as their client stopping it. Returns
    /// its community and source.
    pub async fn close_producer(&self, id: ProducerId, user: Uuid) -> ApiResult<(Uuid, Source)> {
        // Looked for in each community with a room (one per server, in practice).
        // A community that refuses is skipped, not taken as the answer: the
        // producer may be in another, and only if it is nowhere does the
        // refusal stand.
        let mut refused = None;
        for community in self.rooms.keys() {
            let closed = match self
                .on(community, move |_engine, rooms| {
                    async move {
                        let peer = rooms
                            .by_community
                            .get_mut(&community)?
                            .peers
                            .get_mut(&user)?;
                        let source = peer
                            .producers
                            .iter()
                            .find(|(_, producer)| producer.id() == id)
                            .map(|(source, _)| *source)?;
                        peer.producers.remove(&source);
                        peer.end_empty_ingest();
                        rooms.tidy(community, user);
                        Some(source)
                    }
                    .boxed()
                })
                .await
            {
                Ok(closed) => closed,
                Err(error) => {
                    refused = Some(error);
                    continue;
                }
            };
            if let Some(source) = closed {
                return Ok((community, source));
            }
        }
        Err(refused.unwrap_or_else(ApiError::not_found))
    }

    /// Caps which simulcast or SVC layers `user`'s consumer `id` receives:
    /// a client showing a stream small asks for less. The engine still
    /// steps lower on its own while the listener's bandwidth is short, and
    /// a consumer with one layer ignores it.
    pub async fn set_layers(
        &self,
        id: ConsumerId,
        user: Uuid,
        layers: ConsumerLayers,
    ) -> ApiResult<()> {
        let (mut found, mut refused) = (None, None);
        for community in self.rooms.keys() {
            found = match self
                .on(community, move |_engine, rooms| {
                    async move {
                        rooms
                            .by_community
                            .get(&community)?
                            .peers
                            .get(&user)?
                            .consumers
                            .values()
                            .find(|consumer| consumer.id() == id)
                            .cloned()
                    }
                    .boxed()
                })
                .await
            {
                Ok(found) => found,
                // Skipped like close_producer's.
                Err(error) => {
                    refused = Some(error);
                    continue;
                }
            };
            if found.is_some() {
                break;
            }
        }
        let consumer = found.ok_or_else(|| refused.unwrap_or_else(ApiError::not_found))?;
        // Held while setting them, so the raise after a start on the lowest
        // layer cannot land after the viewer's own choice. Only a choice
        // mediasoup took counts: a refused one leaves the raise to come.
        let mut chosen = match consumer.app_data().downcast_ref::<Layering>() {
            Some(layering) => Some(layering.chosen.lock().await),
            None => None,
        };
        consumer
            .set_preferred_layers(layers)
            .await
            .map_err(media_rejected)?;
        if let Some(chosen) = chosen.as_deref_mut() {
            *chosen = true;
        }
        Ok(())
    }

    /// Closes the transports of each member of `community` that `refuse`
    /// names, given everyone with media there. Who has media is read in one
    /// short job of the community's task and the refused are closed in
    /// another; the check between runs outside it, so its connects and
    /// produces are not held up by it. That is safe because a connect made
    /// meanwhile is checked inside the task itself. Waits for room when the
    /// task is busy, so a kicked member is never skipped. When the check
    /// cannot decide, everyone is kept and checked again next time. Returns
    /// how many were closed.
    pub(crate) async fn close_members_unless(
        &self,
        community: Uuid,
        refuse: Refuse,
    ) -> Result<usize> {
        let refused_by_task =
            |error: ApiError| anyhow::anyhow!("voice request refused: {}", error.message());
        let members: Vec<Uuid> = self
            .on_waiting(community, move |_engine, rooms| {
                async move {
                    rooms
                        .by_community
                        .get(&community)
                        .map(|room| room.peers.keys().copied().collect())
                        .unwrap_or_default()
                }
                .boxed()
            })
            .await
            .map_err(refused_by_task)?;
        if members.is_empty() {
            return Ok(0);
        }
        let refused = match refuse(members).await {
            Ok(refused) => refused,
            // Undecided: everyone kept, and checked again next time, so an
            // error never removes someone who may stay.
            Err(error) => {
                tracing::warn!(%community, %error, "media check failed");
                return Ok(0);
            }
        };
        if refused.is_empty() {
            return Ok(0);
        }
        self.on_waiting(community, move |engine, rooms| {
            async move {
                let mut closed = 0;
                for user in refused {
                    let Some(room) = rooms.by_community.get_mut(&community) else {
                        break;
                    };
                    let Some(peer) = room.peers.remove(&user) else {
                        continue;
                    };
                    for transport in peer.transports.values() {
                        engine.owners().remove(&transport.id());
                    }
                    if room.peers.is_empty() {
                        rooms.by_community.remove(&community);
                    }
                    tracing::info!(%community, %user, "removed from media");
                    closed += 1;
                }
                closed
            }
            .boxed()
        })
        .await
        .map_err(refused_by_task)
    }

    /// Closes all of `user`'s transports in `community`, with everything on
    /// them. `false` when they had none.
    pub async fn close_member(&self, community: Uuid, user: Uuid) -> bool {
        self.on_or_default(community, move |engine, rooms| {
            async move {
                let rooms = &mut *rooms;
                let Some(room) = rooms.by_community.get_mut(&community) else {
                    return false;
                };
                let Some(peer) = room.peers.remove(&user) else {
                    return false;
                };
                for transport in peer.transports.values() {
                    engine.owners().remove(&transport.id());
                }
                if room.peers.is_empty() {
                    rooms.by_community.remove(&community);
                }
                true
            }
            .boxed()
        })
        .await
    }

    /// Closes `user`'s own transports in `community`, with what runs on
    /// them, keeping a WHIP stream, while `still_gone()` gives a hold.
    /// `false` when nothing was closed.
    pub async fn close_app<H>(
        &self,
        community: Uuid,
        user: Uuid,
        still_gone: impl FnOnce() -> Option<H> + Send + 'static,
    ) -> bool {
        self.on_or_default(community, move |engine, rooms| {
            async move {
                // Asked when the close runs, not while it waits its turn, and
                // held until it is done: a return keeps their media or comes
                // after the close, and never waits for other requests.
                let Some(_held) = still_gone() else {
                    return false;
                };
                let rooms = &mut *rooms;
                let Some(peer) = rooms
                    .by_community
                    .get_mut(&community)
                    .and_then(|room| room.peers.get_mut(&user))
                else {
                    return false;
                };
                if peer.transports.is_empty() {
                    return false;
                }
                for (_, transport) in peer.transports.drain() {
                    engine.owners().remove(&transport.id());
                }
                let ingest = peer.ingest.as_ref().map(|i| i.sources.clone());
                peer.producers
                    .retain(|source, _| ingest.as_ref().is_some_and(|i| i.contains(source)));
                peer.consumers.clear();
                rooms.tidy(community, user);
                true
            }
            .boxed()
        })
        .await
    }

    /// Applies `community`'s routing. `receives(listener, sender, source)`
    /// decides which consumers run. Every member with a receiving transport
    /// gets a consumer, created paused:
    ///
    /// - of each other member's microphone it may know of
    ///   (`may_know(listener, speaker)`: the listener can see where the
    ///   speaker is) or receives now. One that never ran is closed once its
    ///   listener may no longer know of the speaker, so a consumer never
    ///   tells anyone of a speaker they cannot see; one that ran is kept, so
    ///   the next whisper starts at once.
    /// - of every other source it receives now, closed when it no longer
    ///   does: a camera or screen is not switched in a hurry the way speech
    ///   is, and a closed one costs nothing.
    ///
    /// Consumers are paused before any is resumed, so a listener never
    /// hears an old and a new audience at once. A listener whose pause
    /// fails is cut off (its receiving transport closed) before anyone is
    /// resumed, rather than left receiving someone it may not; the pass
    /// then reports the failure.
    pub async fn route(
        &self,
        community: Uuid,
        may_know: impl Fn(Uuid, Uuid) -> bool + Send + Sync + 'static,
        receives: impl Fn(Uuid, Uuid, Source) -> bool + Send + Sync + 'static,
    ) -> Result<Routed> {
        let mut routed = Routed::default();
        self.on(community, move |engine, rooms| {
            async move {
                let rooms = &mut *rooms;
                let Some(room) = rooms.by_community.get_mut(&community) else {
                    return Ok(routed);
                };
                let Room {
                    routers,
                    peers,
                    pipes,
                } = room;
                // Each producer, with its sender, source and router.
                let producers: Vec<(Uuid, Source, ProducerId, usize)> = peers
                    .iter()
                    .flat_map(|(user, peer)| {
                        peer.producers.iter().map(move |(source, producer)| {
                            (*user, *source, producer.id(), peer.router)
                        })
                    })
                    .collect();
                let sent: HashMap<ProducerId, (Uuid, Source)> = producers
                    .iter()
                    .map(|&(sender, source, producer, _)| (producer, (sender, source)))
                    .collect();
                // Whether `listener` should have a consumer of `sender`'s `source`.
                let keeps = |listener: Uuid, sender: Uuid, source: Source, ran: bool| match source {
                    Source::Microphone => {
                        ran || may_know(listener, sender) || receives(listener, sender, source)
                    }
                    _ => receives(listener, sender, source),
                };
                let wanted = |listener: Uuid, producer: &ProducerId| {
                    sent.get(producer)
                        .is_some_and(|&(sender, source)| receives(listener, sender, source))
                };
                let mut failure = None;
                // Consumers whose producer is gone, and those no longer the
                // listener's to have, are closed; the missing ones are made, paused.
                for (&listener, peer) in peers.iter_mut() {
                    let gone: Vec<ProducerId> = peer
                        .consumers
                        .iter()
                        .filter(|(producer, consumer)| {
                            consumer.closed()
                                || sent.get(producer).is_none_or(|&(sender, source)| {
                                    !keeps(listener, sender, source, peer.heard.contains(producer))
                                })
                        })
                        .map(|(producer, _)| *producer)
                        .collect();
                    for producer in gone {
                        if let Some(consumer) = peer.consumers.remove(&producer) {
                            routed.closed.push((listener, consumer.id()));
                        }
                    }
                    let consumers = &peer.consumers;
                    peer.heard
                        .retain(|producer| consumers.contains_key(producer));
                    let (Some(transport), Some(capabilities)) = (
                        peer.transports.get(&Direction::Recv),
                        peer.rtp_capabilities.as_ref(),
                    ) else {
                        continue;
                    };
                    let here = peer.router;
                    for &(sender, source, producer, there) in &producers {
                        if sender == listener
                            || !keeps(listener, sender, source, false)
                            || peer.consumers.contains_key(&producer)
                        {
                            continue;
                        }
                        // From another router, through a pipe into the listener's.
                        if there != here && !pipes.contains_key(&(producer, here)) {
                            match routers[there]
                                .router
                                .pipe_producer_to_router(
                                    producer,
                                    PipeToRouterOptions::new(routers[here].router.clone()),
                                )
                                .await
                            {
                                Ok(pair) => {
                                    pipes.insert(
                                        (producer, here),
                                        Pipe {
                                            _consumer: pair.pipe_consumer,
                                            _producer: pair.pipe_producer.into_inner(),
                                        },
                                    );
                                }
                                Err(error) => {
                                    failure.get_or_insert(anyhow::Error::from(error));
                                    continue;
                                }
                            }
                        }
                        if !routers[here].router.can_consume(&producer, capabilities) {
                            continue;
                        }
                        let mut options = ConsumerOptions::new(producer, capabilities.clone());
                        options.paused = true;
                        if source.kind() == MediaKind::Video {
                            options.preferred_layers = Some(LOWEST_LAYERS);
                            options.app_data = AppData::new(Layering::default());
                        }
                        match transport.consume(options).await {
                            Ok(consumer) => {
                                raise_once_forwarding(&consumer);
                                routed.created.push(Created {
                                    listener,
                                    sender,
                                    source,
                                    consumer: Consumed {
                                        id: consumer.id(),
                                        producer_id: producer,
                                        kind: consumer.kind(),
                                        rtp_parameters: consumer.rtp_parameters().clone(),
                                    },
                                });
                                peer.consumers.insert(producer, consumer);
                            }
                            Err(error) => {
                                failure.get_or_insert(anyhow::Error::from(error));
                            }
                        }
                    }
                }
                // Pipes no listener consumes any more are closed.
                let home: HashMap<ProducerId, usize> = producers
                    .iter()
                    .map(|&(_, _, producer, there)| (producer, there))
                    .collect();
                let piped: HashSet<(ProducerId, usize)> = peers
                    .values()
                    .flat_map(|peer| {
                        peer.consumers
                            .keys()
                            .filter(|producer| {
                                home.get(producer)
                                    .is_some_and(|&there| there != peer.router)
                            })
                            .map(|producer| (*producer, peer.router))
                    })
                    .collect();
                pipes.retain(|key, _| piped.contains(key));
                // Pause first.
                for (&listener, peer) in peers.iter() {
                    for (producer, consumer) in &peer.consumers {
                        if !wanted(listener, producer)
                            && !consumer.paused()
                            && let Err(error) = pause(consumer).await
                        {
                            routed.cut_off.push(listener);
                            failure.get_or_insert(error.into());
                            break;
                        }
                    }
                }
                // Who could not be paused is cut off before anyone is resumed.
                for &listener in &routed.cut_off {
                    rooms.cut_off(
                        &mut engine.owners(),
                        community,
                        listener,
                        &mut routed.closed,
                    );
                }
                // What this pass made for them they were never told of: neither
                // made nor closed, for them.
                let unannounced: HashSet<ConsumerId> = routed
                    .created
                    .iter()
                    .filter(|made| routed.cut_off.contains(&made.listener))
                    .map(|made| made.consumer.id)
                    .collect();
                routed
                    .created
                    .retain(|made| !unannounced.contains(&made.consumer.id));
                routed
                    .closed
                    .retain(|(_, consumer)| !unannounced.contains(consumer));
                // Then resume.
                let peers = rooms
                    .by_community
                    .get_mut(&community)
                    .map(|room| &mut room.peers);
                for (&listener, peer) in peers.into_iter().flatten() {
                    for (producer, consumer) in &peer.consumers {
                        if !wanted(listener, producer) {
                            continue;
                        }
                        // Heard only once it runs: a consumer whose resume failed
                        // has still never run, and closes like any other that has
                        // not once its speaker is out of sight.
                        if consumer.paused()
                            && let Err(error) = consumer.resume().await
                        {
                            failure.get_or_insert(error.into());
                            continue;
                        }
                        peer.heard.insert(*producer);
                    }
                }
                // Reported once the room is done, so the next pass retries.
                match failure {
                    None => Ok(routed),
                    Some(error) => Err(error.context(RouteFailed(routed))),
                }
            }
            .boxed()
        })
        .await
        .map_err(|error| anyhow::anyhow!("{}", error.message()))?
    }

    /// What `listener` receives in `community` now, sorted: sender and
    /// source of every consumer that runs.
    pub async fn receiving(&self, community: Uuid, listener: Uuid) -> Vec<(Uuid, Source)> {
        let mut running: Vec<(Uuid, Source)> = self
            .consumers(community, listener)
            .await
            .into_iter()
            .filter(|(_, _, _, paused)| !paused)
            .map(|(sender, source, _, _)| (sender, source))
            .collect();
        running.sort_unstable();
        running
    }

    /// The speakers `listener` hears in `community` now: those whose
    /// microphone's consumer runs.
    pub async fn hearing(&self, community: Uuid, listener: Uuid) -> Vec<Uuid> {
        self.receiving(community, listener)
            .await
            .into_iter()
            .filter(|(_, source)| *source == Source::Microphone)
            .map(|(speaker, _)| speaker)
            .collect()
    }

    /// `listener`'s consumers in `community`: whose source each carries,
    /// and whether it is paused.
    pub async fn consumers(
        &self,
        community: Uuid,
        listener: Uuid,
    ) -> Vec<(Uuid, Source, Consumed, bool)> {
        self.on_or_default(community, move |_engine, rooms| {
            async move {
                let Some(room) = rooms.by_community.get(&community) else {
                    return Vec::new();
                };
                let Some(peer) = room.peers.get(&listener) else {
                    return Vec::new();
                };
                room.peers
                    .iter()
                    .flat_map(|(sender, theirs)| {
                        theirs
                            .producers
                            .iter()
                            .map(move |(source, producer)| (*sender, *source, producer))
                    })
                    .filter_map(|(sender, source, producer)| {
                        let consumer = peer.consumers.get(&producer.id())?;
                        (!consumer.closed()).then(|| {
                            (
                                sender,
                                source,
                                Consumed {
                                    id: consumer.id(),
                                    producer_id: producer.id(),
                                    kind: consumer.kind(),
                                    rtp_parameters: consumer.rtp_parameters().clone(),
                                },
                                consumer.paused(),
                            )
                        })
                    })
                    .collect()
            }
            .boxed()
        })
        .await
    }
}

/// A consumer a routing pass made.
#[derive(Debug)]
pub struct Created {
    pub listener: Uuid,
    /// Whose producer it carries.
    pub sender: Uuid,
    pub source: Source,
    pub consumer: Consumed,
}

/// What a routing pass changed for clients.
#[derive(Debug, Default)]
pub struct Routed {
    pub created: Vec<Created>,
    /// Consumers gone: listener, consumer.
    pub closed: Vec<(Uuid, ConsumerId)>,
    /// Listeners cut off after a failed pause.
    pub cut_off: Vec<Uuid>,
}

/// A failed routing pass, carrying what it changed before failing so
/// clients can still be told.
#[derive(Debug)]
pub struct RouteFailed(pub Routed);

impl std::fmt::Display for RouteFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "media routing failed; {} listeners cut off",
            self.0.cut_off.len()
        )
    }
}

/// A consumer the engine made, as its client needs to receive it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Consumed {
    pub id: ConsumerId,
    pub producer_id: ProducerId,
    pub kind: MediaKind,
    pub rtp_parameters: RtpParameters,
}

/// Pauses `consumer`. In tests, fails for the one `tests::FAIL_PAUSE`
/// names, as a pause the worker refuses would.
async fn pause(consumer: &Consumer) -> Result<(), mediasoup::worker::RequestError> {
    #[cfg(test)]
    if tests::FAIL_PAUSE.get() == Some(consumer.id()) {
        return Err(mediasoup::worker::RequestError::ChannelClosed);
    }
    consumer.pause().await
}

/// Whether ICE, checked a grace after the client connected or lost it,
/// has stalled.
fn stalled(ice: mediasoup::types::data_structures::IceState) -> bool {
    use mediasoup::types::data_structures::IceState;
    // ICE-lite never goes back to `New`.
    matches!(ice, IceState::New | IceState::Disconnected)
}

/// One pending timer, cancelled when the next replaces it.
#[derive(Default)]
struct Rearm(std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>);

impl Rearm {
    fn set(&self, timer: tokio::task::JoinHandle<()>) {
        let mut pending = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(old) = pending.replace(timer) {
            old.abort();
        }
    }
}

/// Closes `user`'s `transport` `after` from now if its ICE has stalled.
fn close_if_stalled(
    state: &AppState,
    transport: &WebRtcTransport,
    user: Uuid,
    after: Duration,
) -> tokio::task::JoinHandle<()> {
    // Weak: a transport closed or replaced meanwhile is not kept open.
    let (weak, id, state) = (transport.downgrade(), transport.id(), state.clone());
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        if !weak
            .upgrade()
            .is_some_and(|transport| stalled(transport.ice_state()))
        {
            return;
        }
        if let Some(media) = state.media()
            && let Ok(community) = media.close_transport(id, user).await
        {
            tracing::info!(%community, %user, "closed a transport whose ICE stalled");
            crate::voice::resync(&state, community);
        }
    })
}

/// Watches `user`'s `transport` once its client connects it: closed when
/// ICE has not connected `ICE_GRACE` later, or was lost and not regained
/// within `ICE_GRACE` of the latest loss (one timer per transport). A
/// transport never connected is left alone: clients connect one only when
/// they first send or receive on it.
fn watch_ice(state: &AppState, transport: &WebRtcTransport, user: Uuid) {
    let timer = std::sync::Arc::new(Rearm::default());
    timer.set(close_if_stalled(state, transport, user, ICE_GRACE));
    let (weak, state) = (transport.downgrade(), state.clone());
    let runtime = tokio::runtime::Handle::current();
    transport
        .on_ice_state_change(move |ice| {
            if ice == mediasoup::types::data_structures::IceState::Disconnected
                && let Some(transport) = weak.upgrade()
            {
                let _runtime = runtime.enter();
                timer.set(close_if_stalled(&state, &transport, user, ICE_GRACE));
            }
        })
        .detach();
}

/// One pass: closes the transports, with their producers and consumers, of
/// every member who may no longer connect to their community's media
/// (kicked, banned, left, lost `voice.connect`, community suspended or
/// being deleted, account gone). Checking every member, rather than acting
/// on each change, also covers role and override edits and anything a
/// missed nudge would leave. Returns how many were disconnected; a failure
/// to decide is an error, so nobody is removed by mistake.
pub async fn revoke(state: &AppState) -> Result<usize> {
    let Some(media) = state.media() else {
        return Ok(0);
    };
    let mut removed = 0;
    for community in media.communities().await {
        removed += revoke_in(state, community).await?;
    }
    Ok(removed)
}

/// `revoke` for one community.
pub async fn revoke_in(state: &AppState, community: Uuid) -> Result<usize> {
    let Some(media) = state.media() else {
        return Ok(0);
    };
    let state = state.clone();
    media
        .close_members_unless(
            community,
            Arc::new(move |members: Vec<Uuid>| {
                let state = state.clone();
                async move {
                    let mut conn = state.db.acquire().await?;
                    let perms = Snapshot::load(&mut conn, community, Users::Only(&members)).await?;
                    Ok(members
                        .into_iter()
                        .filter(|user| !perms.allows_here(*user, Permission::VoiceConnect))
                        .collect())
                }
                .boxed()
            }),
        )
        .await
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/media/capabilities", post(capabilities))
        .route("/api/v1/media/transports", post(create_transport))
        .route("/api/v1/media/communities/{id}/consumers", get(consumers))
        .route("/api/v1/media/transports/{id}", delete(close_transport))
        .route("/api/v1/media/transports/{id}/connect", post(connect))
        .route("/api/v1/media/transports/{id}/produce", post(produce))
        .route("/api/v1/media/producers/{id}", delete(close_producer))
        .route("/api/v1/media/consumers/{id}/layers", post(set_layers))
        .merge(whip::router())
}

fn media_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "media_unavailable",
        "This server has no media engine configured",
    )
}

/// A client's parameters that mediasoup refused.
fn media_rejected(cause: impl std::fmt::Display) -> ApiError {
    tracing::debug!(error = %cause, "Media parameters rejected");
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "media_rejected",
        "The media parameters were not accepted",
    )
}

/// Of the members given, those who may no longer connect
/// (`Media::close_members_unless`).
pub(crate) type Refuse =
    Arc<dyn Fn(Vec<Uuid>) -> BoxFuture<'static, Result<Vec<Uuid>>> + Send + Sync>;

/// A check a media action awaits inside the community's task, right
/// before it acts, so nothing can change in between.
pub(crate) type Guard = BoxFuture<'static, ApiResult<()>>;

/// No check: for tests and tools that drive the engine directly.
fn unchecked() -> Guard {
    async { Ok(()) }.boxed()
}

/// Whether `user` may connect in `community` (`voice.connect`).
pub(crate) fn may_connect(state: AppState, community: Uuid, user: Uuid) -> Guard {
    async move {
        let mut conn = state.db.acquire().await?;
        permissions::check_in_shared(
            &mut conn,
            community,
            user,
            Scope::Community,
            Need::Permission(Permission::VoiceConnect),
        )
        .await?;
        Ok(())
    }
    .boxed()
}

/// [`may_connect`], and whether they may send `source` now (`voice::may_send`).
pub(crate) fn may_connect_and_send(
    state: AppState,
    community: Uuid,
    user: Uuid,
    source: Source,
) -> Guard {
    async move {
        may_connect(state.clone(), community, user).await?;
        crate::voice::may_send(&state, community, user, source).await
    }
    .boxed()
}

/// The media engine, after checking `user` may connect in `community`.
async fn allowed(state: &AppState, community: Uuid, user: Uuid) -> ApiResult<&Media> {
    let media = state.media().ok_or_else(media_unavailable)?;
    let mut conn = state.db.acquire().await?;
    permissions::check_in_shared(
        &mut conn,
        community,
        user,
        Scope::Community,
        Need::Permission(Permission::VoiceConnect),
    )
    .await?;
    Ok(media)
}

fn transport_id(id: Uuid) -> TransportId {
    // Only the textual form converts; a UUID's is always valid.
    id.to_string().parse().expect("UUID")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CommunityRequest {
    community_id: Uuid,
}

/// `POST /api/v1/media/capabilities` `{ communityId }`: the community
/// router's RTP capabilities. Needs `voice.connect`.
async fn capabilities(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<CommunityRequest>,
) -> ApiResult<Json<RtpCapabilitiesFinalized>> {
    let media = allowed(&state, input.community_id, session.user_id).await?;
    Ok(Json(media.capabilities(input.community_id).await?))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Received {
    /// Whose source it carries.
    user_id: Uuid,
    source: Source,
    consumer: Consumed,
}

#[derive(Serialize)]
struct Items<T> {
    items: Vec<T>,
}

/// `GET /api/v1/media/communities/{id}/consumers`: the caller's consumers
/// there, paused or not, as `media.consumer.created` events describe them.
/// For a client catching up after reconnecting. Needs `voice.connect`.
async fn consumers(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Items<Received>>> {
    let media = allowed(&state, id, session.user_id).await?;
    let items = media
        .consumers(id, session.user_id)
        .await
        .into_iter()
        .map(|(user_id, source, consumer, _)| Received {
            user_id,
            source,
            consumer,
        })
        .collect();
    Ok(Json(Items { items }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TransportRequest {
    community_id: Uuid,
    direction: Direction,
    /// What the client can receive; required for a receiving transport.
    #[serde(default)]
    rtp_capabilities: Option<RtpCapabilities>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TransportDescriptor {
    id: TransportId,
    direction: Direction,
    ice_parameters: IceParameters,
    ice_candidates: Vec<IceCandidate>,
    dtls_parameters: DtlsParameters,
}

/// How long a member transport may go without ICE once its client has
/// connected it (`watch_ice`).
const ICE_GRACE: Duration = Duration::from_secs(15);

/// `POST /api/v1/media/transports` `{ communityId, direction,
/// rtpCapabilities? }`: a WebRTC transport, replacing the member's previous
/// one in that direction. Needs `voice.connect`.
async fn create_transport(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<TransportRequest>,
) -> ApiResult<(StatusCode, Json<TransportDescriptor>)> {
    match (input.direction, &input.rtp_capabilities) {
        (Direction::Recv, None) => {
            return Err(ApiError::validation([(
                "rtpCapabilities",
                "Required for a receiving transport",
            )]));
        }
        (Direction::Send, Some(_)) => {
            return Err(ApiError::validation([(
                "rtpCapabilities",
                "Only for a receiving transport",
            )]));
        }
        _ => {}
    }
    let transport = open_transport(
        &state,
        session.user_id,
        input.community_id,
        input.direction,
        input.rtp_capabilities,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(TransportDescriptor {
            id: transport.id(),
            direction: input.direction,
            ice_parameters: transport.ice_parameters().clone(),
            ice_candidates: transport.ice_candidates().clone(),
            dtls_parameters: transport.dtls_parameters(),
        }),
    ))
}

/// A new transport for `user` in `community`, if they may connect.
pub(crate) async fn open_transport(
    state: &AppState,
    user: Uuid,
    community: Uuid,
    direction: Direction,
    rtp_capabilities: Option<RtpCapabilities>,
) -> ApiResult<WebRtcTransport> {
    // Checked here first, so a caller who may not connect is refused
    // without queueing in the community's task; then again inside it.
    let media = allowed(state, community, user).await?;
    let transport = media
        .create_transport_checked(
            community,
            user,
            direction,
            rtp_capabilities,
            may_connect(state.clone(), community, user),
        )
        .await?;
    // A new receiving transport gets consumers; a new sending one ends the
    // old one's microphone.
    crate::voice::resync(state, community);
    Ok(transport)
}

/// `DELETE /api/v1/media/transports/{id}`: closes one of the caller's
/// transports.
async fn close_transport(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let media = state.media().ok_or_else(media_unavailable)?;
    let community = media
        .close_transport(transport_id(id), session.user_id)
        .await?;
    // Others' consumers of what it carried are gone; tell them.
    crate::voice::resync(&state, community);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConnectRequest {
    dtls_parameters: DtlsParameters,
}

/// `POST /api/v1/media/transports/{id}/connect` `{ dtlsParameters }`.
/// Needs `voice.connect`, checked again.
async fn connect(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<ConnectRequest>,
) -> ApiResult<StatusCode> {
    let media = state.media().ok_or_else(media_unavailable)?;
    let (community, _, transport) = media.owned(transport_id(id), session.user_id).await?;
    let MemberTransport::WebRtc(transport) = transport else {
        return Err(ApiError::conflict("Not a WebRTC transport"));
    };
    allowed(&state, community, session.user_id).await?;
    transport
        .connect(WebRtcTransportRemoteParameters {
            dtls_parameters: input.dtls_parameters,
        })
        .await
        .map_err(media_rejected)?;
    watch_ice(&state, &transport, session.user_id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProduceRequest {
    kind: MediaKind,
    source: Source,
    rtp_parameters: RtpParameters,
}

#[derive(Serialize)]
struct Produced {
    id: ProducerId,
}

/// `POST /api/v1/media/transports/{id}/produce` `{ kind, source,
/// rtpParameters }`: a producer on the caller's sending transport, for a
/// source the server allows. Needs `voice.connect`, checked again; a camera
/// also `voice.video`, and a screen or its sound `voice.share`, in the
/// caller's voice channel. H.264 video is one stream (no simulcast).
async fn produce(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<ProduceRequest>,
) -> ApiResult<(StatusCode, Json<Produced>)> {
    let media = state.media().ok_or_else(media_unavailable)?;
    let id = transport_id(id);
    let (community, direction, _) = media.owned(id, session.user_id).await?;
    if direction != Direction::Send {
        return Err(ApiError::conflict(
            "Media is produced on a sending transport",
        ));
    }
    if input.kind != input.source.kind() {
        return Err(ApiError::validation([(
            "kind",
            "Does not match the source",
        )]));
    }
    let mime = input
        .rtp_parameters
        .codecs
        .first()
        .map(codec_mime)
        .unwrap_or_default();
    // mediasoup cannot switch an H.264 consumer between simulcast streams
    // once it forwards one: simulcast is VP8, layers otherwise AV1 SVC.
    if mime.eq_ignore_ascii_case(crate::hls::H264) && input.rtp_parameters.encodings.len() > 1 {
        return Err(ApiError::validation([(
            "rtpParameters",
            "H.264 is sent as one stream; simulcast is VP8",
        )]));
    }
    // Checked here first so refusals come in their usual order, then again
    // inside the community's task, right before producing.
    allowed(&state, community, session.user_id).await?;
    crate::voice::may_send(&state, community, session.user_id, input.source).await?;
    crate::hls::check_codec(&state, community, session.user_id, input.source, &mime).await?;
    let producer = media
        .produce_checked(
            id,
            session.user_id,
            input.source,
            input.rtp_parameters,
            may_connect_and_send(state.clone(), community, session.user_id, input.source),
        )
        .await?;
    crate::voice::resync(&state, community);
    Ok((StatusCode::CREATED, Json(Produced { id: producer })))
}

/// `DELETE /api/v1/media/producers/{id}`: stops one of the caller's
/// producers (a camera or screen share turned off), closing every consumer
/// of it.
async fn close_producer(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let media = state.media().ok_or_else(media_unavailable)?;
    // Only the textual form converts; a UUID's is always valid.
    let id: ProducerId = id.to_string().parse().expect("UUID");
    let (community, _) = media.close_producer(id, session.user_id).await?;
    crate::voice::resync(&state, community);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LayersRequest {
    spatial_layer: u8,
    #[serde(default)]
    temporal_layer: Option<u8>,
}

/// `POST /api/v1/media/consumers/{id}/layers` `{ spatialLayer,
/// temporalLayer? }`: the highest simulcast or SVC layers the caller's
/// consumer should receive (`0` lowest). The server may send less while
/// bandwidth is short.
async fn set_layers(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<LayersRequest>,
) -> ApiResult<StatusCode> {
    let media = state.media().ok_or_else(media_unavailable)?;
    // Only the textual form converts; a UUID's is always valid.
    let id: ConsumerId = id.to_string().parse().expect("UUID");
    media
        .set_layers(
            id,
            session.user_id,
            ConsumerLayers {
                spatial_layer: input.spatial_layer,
                temporal_layer: input.temporal_layer,
            },
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn settings() {
        assert!(Settings::from_env(env(&[])).unwrap().is_none());
        assert!(Settings::from_env(env(&[("MUSTER_MEDIA_WORKERS", "2")])).is_err());
        let settings = Settings::from_env(env(&[("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1")]))
            .unwrap()
            .unwrap();
        assert_eq!(settings.rtc_ports, 40000..=40999);
        assert_eq!(settings.workers, 1);
        assert!(!settings.obs_ingest, "OBS ingest is the owner's opt-in");
        let settings = Settings::from_env(env(&[
            ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
            ("MUSTER_MEDIA_OBS_INGEST", "true"),
        ]))
        .unwrap()
        .unwrap();
        assert!(settings.obs_ingest);
        assert!(Settings::from_env(env(&[("MUSTER_MEDIA_OBS_INGEST", "true")])).is_err());
        assert!(Settings::from_env(env(&[("MUSTER_MEDIA_ROUTER_PEERS", "50")])).is_err());
        assert_eq!(settings.router_peers, ROUTER_PEERS);
        let settings = Settings::from_env(env(&[
            ("MUSTER_MEDIA_LISTEN_IP", "0.0.0.0"),
            ("MUSTER_MEDIA_ANNOUNCED_ADDRESS", "media.example.org"),
            ("MUSTER_MEDIA_RTC_PORTS", "50000-50099"),
            ("MUSTER_MEDIA_WORKERS", "4"),
            ("MUSTER_MEDIA_ROUTER_PEERS", "50"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(settings.rtc_ports, 50000..=50099);
        assert_eq!(settings.workers, 4);
        assert_eq!(settings.router_peers, 50);
        assert_eq!(
            settings.listen_info().announced_address.as_deref(),
            Some("media.example.org")
        );
        for bad in [
            &[("MUSTER_MEDIA_LISTEN_IP", "0.0.0.0")][..],
            &[("MUSTER_MEDIA_LISTEN_IP", "media.example.org")],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_RTC_PORTS", "500-600"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_RTC_PORTS", "50000-40000"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_RTC_PORTS", "50000"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_WORKERS", "0"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_WORKERS", "65"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "0.0.0.0"),
                ("MUSTER_MEDIA_ANNOUNCED_ADDRESS", "a b"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_OBS_INGEST", "yes"),
            ],
            &[
                ("MUSTER_MEDIA_LISTEN_IP", "127.0.0.1"),
                ("MUSTER_MEDIA_ROUTER_PEERS", "0"),
            ],
        ] {
            assert!(Settings::from_env(env(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn opus_asks_for_fec() {
        let RtpCodecCapability::Audio { parameters, .. } = &codecs()[0] else {
            panic!("Opus first");
        };
        assert_eq!(parameters.get("useinbandfec"), Some(&1_u32.into()));
    }

    /// An Opus RTP packet: payload type 100, SSRC 1111.
    fn rtp(seq: u16, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![0x80, 100];
        packet.extend_from_slice(&seq.to_be_bytes());
        packet.extend_from_slice(&(u32::from(seq) * 960).to_be_bytes());
        packet.extend_from_slice(&1111_u32.to_be_bytes());
        packet.extend_from_slice(payload);
        packet
    }

    /// The payloads of the RTP packets with `ssrc` that `socket` receives
    /// within `wait`. Others, such as mediasoup's bandwidth probes and RTCP,
    /// are skipped.
    async fn received(
        socket: &tokio::net::UdpSocket,
        ssrc: u32,
        wait: std::time::Duration,
    ) -> Vec<Vec<u8>> {
        let mut packets = Vec::new();
        let mut buffer = [0_u8; 1500];
        while let Ok(Ok(len)) = tokio::time::timeout(wait, socket.recv(&mut buffer)).await {
            let packet = &buffer[..len];
            if len < 12 || packet[8..12] != ssrc.to_be_bytes() {
                continue;
            }
            let mut offset = 12 + 4 * usize::from(packet[0] & 0x0f);
            if packet[0] & 0x10 != 0 && len >= offset + 4 {
                let words = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]);
                offset += 4 + 4 * usize::from(words);
            }
            if offset <= len {
                packets.push(packet[offset..].to_vec());
            }
        }
        packets
    }

    fn ssrc(consumer: &Consumed) -> u32 {
        consumer.rtp_parameters.encodings[0].ssrc.expect("SSRC")
    }

    /// A VP8 RTP packet (payload type 96) of one picture in one packet:
    /// a key frame or not, tagged with `tag` so a receiver can tell which
    /// simulcast stream it came from.
    fn vp8(ssrc: u32, seq: u16, picture: u16, key: bool, tag: &[u8]) -> Vec<u8> {
        let mut packet = vec![0x80, 0x80 | 96];
        packet.extend_from_slice(&seq.to_be_bytes());
        packet.extend_from_slice(&(u32::from(seq) * 3000).to_be_bytes());
        packet.extend_from_slice(&ssrc.to_be_bytes());
        // Descriptor: extended, start of partition 0; a 15-bit picture id.
        packet.extend_from_slice(&[0x90, 0x80]);
        packet.extend_from_slice(&(0x8000 | (picture & 0x7fff)).to_be_bytes());
        // VP8 payload header: the inverse key frame bit first.
        packet.push(u8::from(!key));
        packet.extend_from_slice(tag);
        packet
    }

    /// An RTCP sender report for `ssrc`, as a browser sends one about every
    /// second: mediasoup scores a stream when one arrives, and a simulcast
    /// layer with no score is never chosen.
    fn sender_report(ssrc: u32, packets: u32) -> Vec<u8> {
        let mut report = vec![0x80, 200, 0, 6];
        report.extend_from_slice(&ssrc.to_be_bytes());
        report.extend_from_slice(&0xEA00_0000_u32.to_be_bytes()); // NTP seconds
        report.extend_from_slice(&0_u32.to_be_bytes()); // NTP fraction
        report.extend_from_slice(&(packets * 3000).to_be_bytes()); // RTP time
        report.extend_from_slice(&packets.to_be_bytes());
        report.extend_from_slice(&(packets * 20).to_be_bytes());
        report
    }

    /// Simulcast end to end: a camera sent as three VP8 streams reaches a
    /// viewer as one. It starts on the lowest layer and is raised to the
    /// best once it forwards; asking for the lowest switches to it at its
    /// next key frame, and asking for the best again switches back. A viewer
    /// who chose layers before anything was forwarded keeps them. Another
    /// member's consumer is not theirs to change.
    #[tokio::test]
    async fn simulcast_layers_follow_the_viewer() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(Settings::new(ip, None, 45100..=45199, 1).unwrap())
            .await
            .unwrap();
        let community = Uuid::now_v7();
        let (alice, bob, carol) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let mut sockets = HashMap::new();
        for viewer in [bob, carol] {
            let socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
            drop(
                media
                    .plain_transport(community, viewer, Some(socket.local_addr().unwrap()))
                    .await
                    .unwrap(),
            );
            sockets.insert(viewer, socket);
        }
        let send = media.plain_transport(community, alice, None).await.unwrap();
        let ssrcs = [2001_u32, 2002, 2003];
        let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
            "codecs": [{
                "mimeType": "video/VP8", "payloadType": 96, "clockRate": 90000,
                "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": ssrcs.iter().map(|ssrc| serde_json::json!({ "ssrc": ssrc })).collect::<Vec<_>>(),
            "rtcp": { "cname": "", "reducedSize": true }
        }))
        .unwrap();
        media
            .produce(send.id(), alice, Source::Camera, parameters)
            .await
            .unwrap();
        let routed = media
            .route(
                community,
                |_, _| true,
                |_, _, source| source == Source::Camera,
            )
            .await
            .unwrap();
        let consumer_of = |viewer: Uuid| {
            routed
                .created
                .iter()
                .find(|created| created.listener == viewer)
                .map(|created| created.consumer.clone())
                .expect("a consumer per viewer")
        };
        let (to_bob, to_carol) = (consumer_of(bob), consumer_of(carol));
        // Carol shows it small and says so before anything is forwarded.
        let middle = ConsumerLayers {
            spatial_layer: 1,
            temporal_layer: None,
        };
        media.set_layers(to_carol.id, carol, middle).await.unwrap();
        let target = SocketAddr::new(ip, send.tuple().local_port());
        let alice_socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        // Pictures on every stream, a key frame first, then a sender report
        // per stream.
        let mut seq = [0_u16; 3];
        let mut picture = 0_u16;
        let mut send_pictures = async |count: u16| {
            for n in 0..count {
                picture += 1;
                for (layer, ssrc) in ssrcs.iter().enumerate() {
                    seq[layer] += 1;
                    let tag = format!("layer{layer}");
                    alice_socket
                        .send_to(
                            &vp8(*ssrc, seq[layer], picture, n == 0, tag.as_bytes()),
                            target,
                        )
                        .await
                        .unwrap();
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            for (layer, ssrc) in ssrcs.iter().enumerate() {
                alice_socket
                    .send_to(&sender_report(*ssrc, u32::from(seq[layer])), target)
                    .await
                    .unwrap();
            }
        };
        // Which streams' tags `viewer` receives, in order, repeats merged.
        let layers_seen = async |viewer: Uuid, consumer: &Consumed| {
            let mut seen: Vec<String> = received(
                &sockets[&viewer],
                ssrc(consumer),
                std::time::Duration::from_millis(300),
            )
            .await
            .iter()
            .filter_map(|payload| {
                let tag = &payload[5..];
                std::str::from_utf8(tag).ok().map(str::to_owned)
            })
            .collect();
            seen.dedup();
            seen
        };

        // Until its streams are scored no layer is chosen; then the lowest.
        send_pictures(10).await;
        layers_seen(bob, &to_bob).await;
        layers_seen(carol, &to_carol).await;
        send_pictures(10).await;
        assert_eq!(
            layers_seen(bob, &to_bob).await,
            ["layer0"],
            "starts on the lowest"
        );
        // Forwarding, it is raised to the best at the next key frame.
        send_pictures(10).await;
        assert_eq!(
            layers_seen(bob, &to_bob).await.last().map(String::as_str),
            Some("layer2"),
            "raised to the best"
        );
        send_pictures(10).await;
        assert_eq!(layers_seen(bob, &to_bob).await, ["layer2"], "stays there");
        // Carol's choice came first and is kept.
        for _ in 0..2 {
            send_pictures(10).await;
            assert_eq!(
                layers_seen(carol, &to_carol).await,
                ["layer1"],
                "the viewer's choice is not raised"
            );
        }

        let lowest = ConsumerLayers {
            spatial_layer: 0,
            temporal_layer: None,
        };
        // Not alice's to change.
        assert_eq!(
            media
                .set_layers(to_bob.id, alice, lowest)
                .await
                .unwrap_err()
                .status(),
            StatusCode::NOT_FOUND
        );
        media.set_layers(to_bob.id, bob, lowest).await.unwrap();
        send_pictures(10).await;
        assert_eq!(
            layers_seen(bob, &to_bob).await.last().map(String::as_str),
            Some("layer0")
        );
        media
            .set_layers(
                to_bob.id,
                bob,
                ConsumerLayers {
                    spatial_layer: 2,
                    temporal_layer: None,
                },
            )
            .await
            .unwrap();
        send_pictures(10).await;
        assert_eq!(
            layers_seen(bob, &to_bob).await.last().map(String::as_str),
            Some("layer2")
        );
    }

    /// A community bigger than a router spreads over workers: members fill
    /// the first router, then one on each other worker, then the emptiest;
    /// a sender's audio reaches listeners on every router through one pipe
    /// per router, and the pipes close once nobody there consumes it.
    #[tokio::test]
    async fn spreads_over_workers() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(
            Settings::new(ip, None, 45200..=45299, 3)
                .unwrap()
                .with_router_peers(2),
        )
        .await
        .unwrap();
        let community = Uuid::now_v7();
        let alice = Uuid::now_v7();
        let send = media.plain_transport(community, alice, None).await.unwrap();
        let mut listeners = Vec::new();
        for _ in 0..6 {
            let user = Uuid::now_v7();
            let socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
            drop(
                media
                    .plain_transport(community, user, Some(socket.local_addr().unwrap()))
                    .await
                    .unwrap(),
            );
            listeners.push((user, socket));
        }
        // Alice and one listener, two, two, and the last on the emptiest.
        assert_eq!(media.placement(community).await, [3, 2, 2]);
        // Another community starts with a router of its own.
        let other = Uuid::now_v7();
        drop(
            media
                .plain_transport(other, Uuid::now_v7(), None)
                .await
                .unwrap(),
        );
        assert_eq!(media.placement(other).await, [1]);

        let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
            "codecs": [{
                "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                "channels": 2, "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 1111 }],
            "rtcp": { "cname": "alice", "reducedSize": true }
        }))
        .unwrap();
        media
            .produce(send.id(), alice, Source::Microphone, parameters)
            .await
            .unwrap();
        let pipes = || async { media.peek(community, |room| room.pipes.len()).await };
        let routed = media
            .route(community, |_, _| true, |_, _, _| true)
            .await
            .unwrap();
        assert_eq!(routed.created.len(), 6, "{routed:?}");
        // One pipe into each router alice is not on.
        assert_eq!(pipes().await, 2);

        let alice_socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        let target = SocketAddr::new(ip, send.tuple().local_port());
        let sender = tokio::spawn(async move {
            for seq in 0..50_u16 {
                alice_socket
                    .send_to(&rtp(seq, b"everyone"), target)
                    .await
                    .unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        });
        let wait = std::time::Duration::from_millis(400);
        for (user, socket) in &listeners {
            let consumer = routed
                .created
                .iter()
                .find(|created| created.listener == *user)
                .unwrap();
            let got = received(socket, ssrc(&consumer.consumer), wait).await;
            assert!(!got.is_empty(), "a listener heard nothing");
            assert!(got.iter().all(|packet| packet.ends_with(b"everyone")));
        }
        sender.await.unwrap();

        // Her microphone stopped: every consumer closes, and every pipe.
        media
            .stop(community, alice, Source::Microphone)
            .await
            .unwrap();
        let routed = media
            .route(community, |_, _| true, |_, _, _| true)
            .await
            .unwrap();
        assert_eq!(routed.closed.len(), 6, "{routed:?}");
        assert_eq!(pipes().await, 0);
    }

    /// How far one stream reaches (`MEDIA.md` §16): a screen share sent as
    /// VP8 RTP at `MUSTER_TEST_KBPS` (default 2500) to `MUSTER_TEST_VIEWERS`
    /// (default 200) viewers over plain RTP, with `MUSTER_TEST_WORKERS`
    /// (default 1) workers taking `MUSTER_TEST_ROUTER_PEERS` (default
    /// [`ROUTER_PEERS`]) members a router, for `MUSTER_TEST_SECONDS` (10).
    /// Prints each worker's CPU and what reached the viewers.
    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    #[ignore = "measurement; prints results"]
    async fn measure_spread() {
        use std::sync::{Arc, atomic::AtomicU64};
        use std::time::{Duration, Instant};
        let get = |name: &str, default: usize| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        let viewers = get("MUSTER_TEST_VIEWERS", 200);
        let workers = get("MUSTER_TEST_WORKERS", 1);
        let router_peers = get("MUSTER_TEST_ROUTER_PEERS", ROUTER_PEERS);
        let kbps = get("MUSTER_TEST_KBPS", 2500);
        let seconds = get("MUSTER_TEST_SECONDS", 10) as u64;
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(
            Settings::new(ip, None, 46000..=49999, workers)
                .unwrap()
                .with_router_peers(router_peers),
        )
        .await
        .unwrap();
        let community = Uuid::now_v7();
        let alice = Uuid::now_v7();
        let send = media.plain_transport(community, alice, None).await.unwrap();
        let mut sockets = HashMap::new();
        for _ in 0..viewers {
            let viewer = Uuid::now_v7();
            let socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
            drop(
                media
                    .plain_transport(community, viewer, Some(socket.local_addr().unwrap()))
                    .await
                    .unwrap(),
            );
            sockets.insert(viewer, socket);
        }
        let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
            "codecs": [{
                "mimeType": "video/VP8", "payloadType": 96, "clockRate": 90000,
                "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 3001 }],
            "rtcp": { "cname": "alice", "reducedSize": true }
        }))
        .unwrap();
        media
            .produce(send.id(), alice, Source::Screen, parameters)
            .await
            .unwrap();
        let routed = media
            .route(community, |_, _| true, |_, _, _| true)
            .await
            .unwrap();
        assert_eq!(routed.created.len(), viewers);
        let counts: Vec<Arc<AtomicU64>> = routed
            .created
            .iter()
            .map(|created| {
                let socket = sockets.remove(&created.listener).unwrap();
                let wanted = ssrc(&created.consumer).to_be_bytes();
                let count = Arc::new(AtomicU64::new(0));
                tokio::spawn({
                    let count = count.clone();
                    async move {
                        let mut buffer = [0_u8; 1500];
                        while let Ok(len) = socket.recv(&mut buffer).await {
                            if len >= 12 && buffer[8..12] == wanted {
                                count.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                });
                count
            })
            .collect();

        // 1200-byte packets, each a whole key frame (an SFU forwards them
        // without looking inside), in 10 ms bursts, and a sender report a
        // second.
        let sent = Arc::new(AtomicU64::new(0));
        let target = SocketAddr::new(ip, send.tuple().local_port());
        let per_second = (kbps * 1000 / 8 / 1200).max(1) as u64;
        let sender = tokio::spawn({
            let sent = sent.clone();
            async move {
                let socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
                let tag = vec![0x55_u8; 1200 - 17];
                let started = Instant::now();
                let mut tick = tokio::time::interval(Duration::from_millis(10));
                let mut seq = 0_u16;
                let mut reported = 0;
                loop {
                    tick.tick().await;
                    let due = started.elapsed().as_millis() as u64 * per_second / 1000;
                    while sent.load(Ordering::Relaxed) < due {
                        seq = seq.wrapping_add(1);
                        let packet = vp8(3001, seq, seq, true, &tag);
                        let _ = socket.send_to(&packet, target).await;
                        sent.fetch_add(1, Ordering::Relaxed);
                    }
                    if started.elapsed().as_secs() >= reported {
                        reported += 1;
                        let packets = sent.load(Ordering::Relaxed) as u32;
                        let _ = socket.send_to(&sender_report(3001, packets), target).await;
                    }
                }
            }
        });
        // Worker threads' CPU time, in clock ticks, by thread.
        let ticks = || {
            let mut by_thread = std::collections::BTreeMap::new();
            for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
                let path = task.path();
                let name = std::fs::read_to_string(path.join("comm")).unwrap_or_default();
                if !name.starts_with("mediasoup-work") {
                    continue;
                }
                let stat = std::fs::read_to_string(path.join("stat")).unwrap_or_default();
                let fields: Vec<&str> = stat
                    .rsplit_once(')')
                    .map(|(_, rest)| rest.split_whitespace().collect())
                    .unwrap_or_default();
                let used: u64 =
                    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap();
                by_thread.insert(task.file_name(), used);
            }
            by_thread
        };
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (sent_before, received_before) = (
            sent.load(Ordering::Relaxed),
            counts
                .iter()
                .map(|c| c.load(Ordering::Relaxed))
                .collect::<Vec<_>>(),
        );
        let (cpu_before, clock) = (ticks(), Instant::now());
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        let (cpu_after, elapsed) = (ticks(), clock.elapsed().as_secs_f64());
        let sent_window = sent.load(Ordering::Relaxed) - sent_before;
        let received: Vec<u64> = counts
            .iter()
            .zip(&received_before)
            .map(|(count, before)| count.load(Ordering::Relaxed) - before)
            .collect();
        sender.abort();
        // Clock ticks are 1/100 s on Linux.
        let mut cpu: Vec<f64> = cpu_after
            .iter()
            .map(|(thread, after)| {
                (after - cpu_before.get(thread).copied().unwrap_or(0)) as f64 / elapsed
            })
            .collect();
        cpu.sort_by(|a, b| b.total_cmp(a));
        let total: u64 = received.iter().sum();
        let worst = received.iter().min().copied().unwrap_or(0);
        let delivered = total as f64 / (sent_window * viewers as u64).max(1) as f64;
        let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        println!(
            "{}",
            serde_json::json!({
                "viewers": viewers,
                "workers": workers,
                "routerPeers": router_peers,
                "kbps": kbps,
                "seconds": elapsed,
                "placement": media.placement(community).await,
                "workerCpuPercent": cpu.iter().map(|c| (c * 10.0).round() / 10.0).collect::<Vec<_>>(),
                "packetsSentPerSecond": sent_window as f64 / elapsed,
                "delivered": (delivered * 10000.0).round() / 10000.0,
                "worstViewer": (worst as f64 / sent_window.max(1) as f64 * 10000.0).round() / 10000.0,
                "loadavg": load.trim(),
            })
        );
        assert!(delivered > 0.0, "nothing reached the viewers");
    }

    /// Real Opus RTP through a worker, routed: a paused consumer delivers
    /// nothing, a resumed one delivers what was sent, a listener routing
    /// never lets hear receives nothing, and closing a transport closes its
    /// consumers.
    #[tokio::test]
    async fn real_media_through_plain_transports() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(Settings::new(ip, None, 45000..=45099, 1).unwrap())
            .await
            .unwrap();
        assert_eq!(media.probe(), "ok");
        let community = Uuid::now_v7();
        let (alice, bob, bravo) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());

        let bob_socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        let bravo_socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        // The media engine keeps the transport; closing it drops the last handle.
        // The engine keeps its own handle to each transport: closing one
        // drops the last.
        drop(
            media
                .plain_transport(community, bob, Some(bob_socket.local_addr().unwrap()))
                .await
                .unwrap(),
        );
        drop(
            media
                .plain_transport(community, bravo, Some(bravo_socket.local_addr().unwrap()))
                .await
                .unwrap(),
        );
        let send = media.plain_transport(community, alice, None).await.unwrap();
        let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
            "codecs": [{
                "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                "channels": 2, "parameters": { "useinbandfec": 1 }, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 1111 }],
            "rtcp": { "cname": "", "reducedSize": true }
        }))
        .unwrap();
        let producer = media
            .produce(send.id(), alice, Source::Microphone, parameters.clone())
            .await
            .unwrap();
        // One source, one producer; and only on the member's own transport.
        assert_eq!(
            media
                .produce(send.id(), alice, Source::Microphone, parameters.clone())
                .await
                .unwrap_err()
                .status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            media
                .produce(send.id(), bob, Source::Microphone, parameters)
                .await
                .unwrap_err()
                .status(),
            StatusCode::NOT_FOUND
        );

        // Routing with nobody heard: every listener with a receiving
        // transport gets a paused consumer of alice's microphone; alice gets
        // none of her own.
        let routed = media
            .route(community, |_, _| true, |_, _, _| false)
            .await
            .unwrap();
        let consumer_of = |listener: Uuid| {
            routed
                .created
                .iter()
                .find(|created| created.listener == listener && created.sender == alice)
                .map(|created| created.consumer.clone())
        };
        let (to_bob, to_bravo) = (consumer_of(bob).unwrap(), consumer_of(bravo).unwrap());
        assert_eq!(routed.created.len(), 2, "{routed:?}");
        assert_eq!(to_bob.producer_id, producer);
        assert!(media.hearing(community, bob).await.is_empty());
        // The listener gets the sender's FEC request.
        assert_eq!(
            to_bob.rtp_parameters.codecs[0]
                .parameters()
                .get("useinbandfec"),
            Some(&1_u32.into())
        );
        // A second pass makes nothing new.
        let again = media
            .route(community, |_, _| true, |_, _, _| false)
            .await
            .unwrap();
        assert!(again.created.is_empty() && again.closed.is_empty());

        let alice_socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        let target = SocketAddr::new(ip, send.tuple().local_port());
        let wait = std::time::Duration::from_millis(300);
        for seq in 0..20_u16 {
            alice_socket
                .send_to(&rtp(seq, b"paused"), target)
                .await
                .unwrap();
        }
        assert!(
            received(&bob_socket, ssrc(&to_bob), wait).await.is_empty(),
            "paused delivered"
        );

        // Bob hears alice; bravo hears nobody.
        let hears = move |listener: Uuid, speaker: Uuid, _| listener == bob && speaker == alice;
        media.route(community, |_, _| true, hears).await.unwrap();
        assert_eq!(media.hearing(community, bob).await, vec![alice]);
        assert!(media.hearing(community, bravo).await.is_empty());
        for seq in 20..50_u16 {
            alice_socket
                .send_to(&rtp(seq, b"resumed"), target)
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        let packets = received(&bob_socket, ssrc(&to_bob), wait).await;
        assert!(packets.len() >= 25, "{} of 30 packets", packets.len());
        assert!(packets.iter().all(|payload| payload == b"resumed"));
        assert!(
            received(&bravo_socket, ssrc(&to_bravo), wait)
                .await
                .is_empty(),
            "bravo heard"
        );

        // Closing bob's receiving transport stops his media and forgets his
        // consumer, while his sending transport stays.
        drop(media.plain_transport(community, bob, None).await.unwrap());
        let bob_transport = media
            .peek(community, move |room| {
                room.peers[&bob].transports[&Direction::Recv].id()
            })
            .await;
        media.close_transport(bob_transport, bob).await.unwrap();
        // Dropping the last handle sends the worker its close request
        // without waiting for it.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        for seq in 50..60_u16 {
            alice_socket
                .send_to(&rtp(seq, b"closed"), target)
                .await
                .unwrap();
        }
        assert!(
            received(&bob_socket, ssrc(&to_bob), wait).await.is_empty(),
            "closed delivered"
        );
        assert!(media.hearing(community, bob).await.is_empty());
        assert!(media.consumers(community, bob).await.is_empty());
        // Routing him again makes nothing: he has no receiving transport.
        assert!(
            media
                .route(community, |_, _| true, hears)
                .await
                .unwrap()
                .created
                .is_empty()
        );
        assert_eq!(
            media
                .close_transport(bob_transport, bob)
                .await
                .unwrap_err()
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    /// Each ICE loss restarts the transport's one close timer rather than
    /// adding another.
    #[tokio::test]
    async fn a_new_timer_replaces_the_pending_one() {
        let rearm = Rearm::default();
        let fired = std::sync::Arc::new(AtomicUsize::new(0));
        for _ in 0..3 {
            let fired = fired.clone();
            rearm.set(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                fired.fetch_add(1, Ordering::SeqCst);
            }));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(fired.load(Ordering::SeqCst), 1);
    }

    /// ICE that never connected (ICE-lite never goes back to `New`) or
    /// was lost and not regained has stalled; a connection that came back
    /// has not.
    #[test]
    fn ice_stalls() {
        use mediasoup::types::data_structures::IceState;
        assert!(stalled(IceState::New));
        assert!(stalled(IceState::Disconnected));
        assert!(!stalled(IceState::Connected));
        assert!(!stalled(IceState::Completed));
    }

    /// A listener cut off after a failed pause, with nothing else left in
    /// the room, no longer counts as in media, and an empty room goes.
    #[test]
    fn cut_off_forgets_an_emptied_listener() {
        let (community, listener) = (Uuid::now_v7(), Uuid::now_v7());
        let mut rooms = Rooms::default();
        rooms.by_community.insert(
            community,
            Room {
                routers: Vec::new(),
                peers: HashMap::from([(listener, Peer::default())]),
                pipes: HashMap::new(),
            },
        );
        rooms.cut_off(&mut HashMap::new(), community, listener, &mut Vec::new());
        assert!(rooms.by_community.is_empty());
    }

    thread_local! {
        /// The consumer whose pause fails (`super::pause`).
        pub(super) static FAIL_PAUSE: std::cell::Cell<Option<ConsumerId>> =
            const { std::cell::Cell::new(None) };
    }

    /// A listener whose pause fails is cut off before anyone is resumed,
    /// so they never hear the old speaker while the new one is heard.
    #[tokio::test]
    async fn a_failed_pause_cuts_off_before_resuming() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(Settings::new(ip, None, 45100..=45199, 1).unwrap())
            .await
            .unwrap();
        let community = Uuid::now_v7();
        let (alice, carol, erin, bob, dave) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let bob_closed = {
            let recv = media
                .plain_transport(community, bob, Some("127.0.0.1:9".parse().unwrap()))
                .await
                .unwrap();
            let order = order.clone();
            recv.on_close(Box::new(move || order.lock().unwrap().push("bob cut off")))
        };
        drop(
            media
                .plain_transport(community, dave, Some("127.0.0.1:9".parse().unwrap()))
                .await
                .unwrap(),
        );
        for (speaker, ssrc) in [(alice, 1111), (carol, 2222), (erin, 3333)] {
            let send = media
                .plain_transport(community, speaker, None)
                .await
                .unwrap();
            let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
                "codecs": [{
                    "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                    "channels": 2, "parameters": {}, "rtcpFeedback": []
                }],
                "headerExtensions": [],
                "encodings": [{ "ssrc": ssrc }],
                "rtcp": { "cname": "", "reducedSize": true }
            }))
            .unwrap();
            media
                .produce(send.id(), speaker, Source::Microphone, parameters)
                .await
                .unwrap();
        }
        // Erin is not known yet: her consumers are made by the next pass.
        media
            .route(
                community,
                move |_, speaker| speaker != erin,
                move |_, speaker, _| speaker == alice,
            )
            .await
            .unwrap();
        let theirs_order = order.clone();
        let (_resumed, bobs) = media
            .peek(community, move |room| {
                let alices = room.peers[&alice].producers[&Source::Microphone].id();
                let carols = room.peers[&carol].producers[&Source::Microphone].id();
                FAIL_PAUSE.set(Some(room.peers[&bob].consumers[&alices].id()));
                let order = theirs_order.clone();
                let bobs: HashSet<ConsumerId> = room.peers[&bob]
                    .consumers
                    .values()
                    .map(Consumer::id)
                    .collect();
                (
                    room.peers[&dave].consumers[&carols]
                        .on_resume(move || order.lock().unwrap().push("dave hears carol")),
                    bobs,
                )
            })
            .await;
        let routed = media
            .route(
                community,
                |_, _| true,
                move |_, speaker, _| speaker == carol,
            )
            .await;
        FAIL_PAUSE.set(None);
        let failed = routed.expect_err("the failure is reported");
        let RouteFailed(routed) = failed.downcast_ref::<RouteFailed>().unwrap();
        // Bob is told of nothing made for him by the pass that cut him off,
        // and only of the consumers closed that he knew of.
        assert!(routed.cut_off.contains(&bob));
        assert!(
            routed.created.iter().all(|made| made.listener != bob),
            "bob is told of a consumer made for him"
        );
        let closed: HashSet<ConsumerId> = routed
            .closed
            .iter()
            .filter(|(listener, _)| *listener == bob)
            .map(|(_, consumer)| *consumer)
            .collect();
        assert_eq!(closed, bobs);
        assert!(
            routed
                .created
                .iter()
                .any(|made| made.listener == dave && made.sender == erin),
            "others still hear of theirs"
        );
        assert_eq!(
            *order.lock().unwrap(),
            vec!["bob cut off", "dave hears carol"]
        );
        assert!(media.hearing(community, bob).await.is_empty());
        assert_eq!(media.hearing(community, dave).await, vec![carol]);
        drop(bob_closed);
    }

    /// A pass that moves a listener from one speaker to another pauses the
    /// old consumer before resuming the new one, so they never hear both.
    #[tokio::test]
    async fn route_pauses_before_resuming() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(Settings::new(ip, None, 45100..=45199, 1).unwrap())
            .await
            .unwrap();
        let community = Uuid::now_v7();
        let (alice, carol, bob) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        drop(
            media
                .plain_transport(community, bob, Some("127.0.0.1:9".parse().unwrap()))
                .await
                .unwrap(),
        );
        for (speaker, ssrc) in [(alice, 1111), (carol, 2222)] {
            let send = media
                .plain_transport(community, speaker, None)
                .await
                .unwrap();
            let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
                "codecs": [{
                    "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                    "channels": 2, "parameters": {}, "rtcpFeedback": []
                }],
                "headerExtensions": [],
                "encodings": [{ "ssrc": ssrc }],
                "rtcp": { "cname": "", "reducedSize": true }
            }))
            .unwrap();
            media
                .produce(send.id(), speaker, Source::Microphone, parameters)
                .await
                .unwrap();
        }
        media
            .route(
                community,
                |_, _| true,
                move |_, speaker, _| speaker == alice,
            )
            .await
            .unwrap();
        assert_eq!(media.hearing(community, bob).await, vec![alice]);
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let theirs_order = order.clone();
        let _handlers: Vec<_> = media
            .peek(community, move |room| {
                let peer = &room.peers[&bob];
                [alice, carol]
                    .into_iter()
                    .flat_map(|speaker| {
                        let producer = room.peers[&speaker].producers[&Source::Microphone].id();
                        let consumer = &peer.consumers[&producer];
                        let (paused, resumed) = (theirs_order.clone(), theirs_order.clone());
                        [
                            consumer
                                .on_pause(move || paused.lock().unwrap().push(("pause", speaker))),
                            consumer.on_resume(move || {
                                resumed.lock().unwrap().push(("resume", speaker))
                            }),
                        ]
                    })
                    .collect()
            })
            .await;
        media
            .route(
                community,
                |_, _| true,
                move |_, speaker, _| speaker == carol,
            )
            .await
            .unwrap();
        assert_eq!(media.hearing(community, bob).await, vec![carol]);
        assert_eq!(
            *order.lock().unwrap(),
            vec![("pause", alice), ("resume", carol)]
        );
    }

    /// A router's worker counts it only while the router exists: a room
    /// dropped with its last member frees its workers for the next one.
    #[tokio::test]
    async fn a_removed_room_frees_its_worker_load() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(
            Settings::new(ip, None, 44000..=44099, 2)
                .unwrap()
                .with_router_peers(1),
        )
        .await
        .unwrap();
        let community = Uuid::now_v7();
        let (alice, bob) = (Uuid::now_v7(), Uuid::now_v7());
        drop(media.plain_transport(community, alice, None).await.unwrap());
        drop(media.plain_transport(community, bob, None).await.unwrap());
        assert_eq!(media.loads(), vec![1, 1]);
        assert!(media.close_member(community, alice).await);
        assert!(media.close_member(community, bob).await);
        assert_eq!(media.loads(), vec![0, 0]);
    }

    /// Only the member who sends a producer can close it.
    #[tokio::test]
    async fn close_producer_closes_only_the_members_own() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(Settings::new(ip, None, 44100..=44199, 1).unwrap())
            .await
            .unwrap();
        let community = Uuid::now_v7();
        let member = Uuid::now_v7();
        let send = media
            .plain_transport(community, member, None)
            .await
            .unwrap();
        let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
            "codecs": [{
                "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                "channels": 2, "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 2222 }],
            "rtcp": { "cname": "member", "reducedSize": true }
        }))
        .unwrap();
        let id = media
            .produce(send.id(), member, Source::Microphone, parameters)
            .await
            .unwrap();
        assert!(media.close_producer(id, Uuid::now_v7()).await.is_err());
        assert_eq!(
            media.close_producer(id, member).await.unwrap(),
            (community, Source::Microphone)
        );
    }

    /// A request whose caller stops waiting (an HTTP client gone) still
    /// finishes: nothing is left half made.
    #[tokio::test]
    async fn a_dropped_request_still_finishes() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Media::start(Settings::new(ip, None, 44200..=44299, 1).unwrap())
            .await
            .unwrap();
        let community = Uuid::now_v7();
        let alice = Uuid::now_v7();
        // Started (one poll sends the work on its way), then abandoned.
        let mut request = Box::pin(media.create_transport(community, alice, Direction::Send, None));
        assert!(futures_util::poll!(&mut request).is_pending());
        drop(request);
        let mut members = Vec::new();
        for _ in 0..100 {
            members = media.members(community).await;
            if !members.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(members, vec![alice]);
    }

    /// A returning member waits for their own close only, never for the
    /// requests queued ahead of it in the community: the hold that keeps
    /// them out is asked for when the close runs, not when it is queued.
    #[tokio::test]
    async fn close_app_asks_for_its_hold_only_when_it_runs() {
        use std::sync::atomic::AtomicBool;
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Arc::new(
            Media::start(Settings::new(ip, None, 44300..=44399, 1).unwrap())
                .await
                .unwrap(),
        );
        let (community, alice) = (Uuid::now_v7(), Uuid::now_v7());
        drop(media.plain_transport(community, alice, None).await.unwrap());
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let busy = tokio::spawn({
            let media = media.clone();
            async move {
                media
                    .on(community, move |_engine, _rooms| {
                        async move {
                            let _ = held.await;
                        }
                        .boxed()
                    })
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let asked = Arc::new(AtomicBool::new(false));
        let close = tokio::spawn({
            let (media, asked) = (media.clone(), asked.clone());
            async move {
                media
                    .close_app(community, alice, move || {
                        asked.store(true, Ordering::SeqCst);
                        Some(())
                    })
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!asked.load(Ordering::SeqCst), "asked while still queued");
        release.send(()).unwrap();
        busy.await.unwrap().unwrap();
        assert!(close.await.unwrap());
        assert!(asked.load(Ordering::SeqCst));
    }

    /// A community too busy to answer does not keep another community's
    /// producer from being found and closed.
    #[tokio::test]
    async fn a_busy_community_does_not_hide_anothers_producer() {
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let media = Arc::new(
            Media::start(Settings::new(ip, None, 44400..=44499, 1).unwrap())
                .await
                .unwrap(),
        );
        let (community, member) = (Uuid::now_v7(), Uuid::now_v7());
        let send = media
            .plain_transport(community, member, None)
            .await
            .unwrap();
        let parameters: RtpParameters = serde_json::from_value(serde_json::json!({
            "codecs": [{
                "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                "channels": 2, "parameters": {}, "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "ssrc": 3333 }],
            "rtcp": { "cname": "member", "reducedSize": true }
        }))
        .unwrap();
        let id = media
            .produce(send.id(), member, Source::Microphone, parameters)
            .await
            .unwrap();
        // Another community, asked first, whose task is stuck with a full
        // mailbox (one running, MAILBOX waiting).
        let busy = loop {
            let other = Uuid::now_v7();
            drop(media.capabilities(other).await.unwrap());
            if media.communities().await.first() == Some(&other) {
                break other;
            }
        };
        let (release, held) = tokio::sync::watch::channel(false);
        let mut stuck = Vec::new();
        for _ in 0..=MAILBOX {
            let (media, mut held) = (media.clone(), held.clone());
            stuck.push(tokio::spawn(async move {
                media
                    .on(busy, move |_engine, _rooms| {
                        async move {
                            let _ = held.wait_for(|go| *go).await;
                        }
                        .boxed()
                    })
                    .await
            }));
            tokio::task::yield_now().await;
        }
        assert_eq!(
            media.close_producer(id, member).await.unwrap(),
            (community, Source::Microphone)
        );
        release.send(true).unwrap();
        for task in stuck {
            let _ = task.await;
        }
    }

    /// A kick that lands while a transport is being created closes it: the
    /// create checks inside the community's task, and the removal that
    /// follows the kick runs there after it.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_kick_during_transport_create_closes_it() -> anyhow::Result<()> {
        let (state, media) = crate::testkit::with_voice(44700..=44749).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let (owner, community) = (seeded.owner, seeded.community);
        let armed = crate::pause::arm_in("media.transport.checked", owner);
        let creating = tokio::spawn({
            let state = state.clone();
            async move { open_transport(&state, owner, community, Direction::Send, None).await }
        });
        armed.reached.await?;
        sqlx::query("UPDATE communities SET status = 'suspended' WHERE id = $1")
            .bind(community)
            .execute(&state.db)
            .await?;
        let revoking = tokio::spawn({
            let state = state.clone();
            async move { revoke(&state).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = armed.release.send(());
        let _transport = crate::testkit::api(creating.await?)?;
        revoking.await??;
        assert!(!media.members(community).await.contains(&owner));
        Ok(())
    }

    /// A create refused by its check leaves no peer and no router behind.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_refused_create_leaves_nothing() -> anyhow::Result<()> {
        let (state, media) = crate::testkit::with_voice(44750..=44799).await?;
        let seeded = crate::testkit::seed(&state).await?;
        sqlx::query("UPDATE communities SET status = 'suspended' WHERE id = $1")
            .bind(seeded.community)
            .execute(&state.db)
            .await?;
        let refused = open_transport(
            &state,
            seeded.owner,
            seeded.community,
            Direction::Send,
            None,
        )
        .await;
        let error = refused.expect_err("refused");
        assert!(error.status().is_client_error(), "{}", error.status());
        assert!(media.members(seeded.community).await.is_empty());
        assert!(!media.has_room(seeded.community).await, "a router was made");
        Ok(())
    }

    /// A caller who may not connect is refused without waiting on the
    /// community's media task, so strangers cannot fill its mailbox.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_stranger_is_refused_without_queueing() -> anyhow::Result<()> {
        let (state, media) = crate::testkit::with_voice(44950..=44999).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let (release, until) = tokio::sync::oneshot::channel();
        media.hold(seeded.community, until).await;
        let refused = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            open_transport(
                &state,
                Uuid::now_v7(),
                seeded.community,
                Direction::Send,
                None,
            ),
        )
        .await;
        let _ = release.send(());
        let error = refused
            .expect("answered without waiting")
            .expect_err("refused");
        assert!(error.status().is_client_error(), "{}", error.status());
        Ok(())
    }

    /// A check that cannot decide keeps every member, to be checked again
    /// next time, rather than removing someone who may stay.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_failed_check_keeps_every_member() -> anyhow::Result<()> {
        let (_state, media) = crate::testkit::with_voice(45050..=45099).await?;
        let community = Uuid::now_v7();
        let (one, other) = (Uuid::now_v7(), Uuid::now_v7());
        for user in [one, other] {
            let _ = media
                .create_transport(community, user, Direction::Recv, None)
                .await;
        }
        let closed = media
            .close_members_unless(
                community,
                Arc::new(|_members| async { anyhow::bail!("database unavailable") }.boxed()),
            )
            .await?;
        assert_eq!(closed, 0);
        assert_eq!(media.members(community).await.len(), 2);
        Ok(())
    }

    /// Revoke's permission checks run outside the community's media task,
    /// which stays free for other requests meanwhile.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn revoke_checks_with_the_media_task_free() -> anyhow::Result<()> {
        let (_state, media) = crate::testkit::with_voice(45400..=45449).await?;
        let community = Uuid::now_v7();
        let refused = Uuid::now_v7();
        let _a = media
            .create_transport(community, refused, Direction::Recv, None)
            .await;
        let free = media.clone();
        let closed = media
            .close_members_unless(
                community,
                Arc::new(move |members| {
                    let free = free.clone();
                    async move {
                        // Answers only if the task is not held by this check.
                        tokio::time::timeout(
                            std::time::Duration::from_secs(1),
                            free.members(community),
                        )
                        .await?;
                        Ok(members)
                    }
                    .boxed()
                }),
            )
            .await?;
        assert_eq!(closed, 1, "the check held the media task");
        Ok(())
    }

    /// Revoke checks every member of a community from one snapshot, and
    /// closes only those who may not connect.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn revoke_decides_from_one_snapshot() -> anyhow::Result<()> {
        let (state, media) = crate::testkit::with_voice(43550..=43599).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let stranger = Uuid::now_v7();
        for user in [seeded.owner, stranger] {
            let _ = media
                .create_transport(seeded.community, user, Direction::Recv, None)
                .await;
        }
        let before = crate::permissions::decides(seeded.community);
        let closed = revoke(&state).await?;
        assert_eq!(closed, 1);
        assert_eq!(media.members(seeded.community).await, vec![seeded.owner]);
        assert_eq!(
            crate::permissions::decides(seeded.community),
            before,
            "checked member by member"
        );
        Ok(())
    }
}
