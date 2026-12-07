# Media: plan for Backends 12 and 13

Status: **approved plan** (decisions M1–M5 settled by Ian on 2026-12-06; see
§7). Nothing here is built yet. The rest follows from those decisions and
from the media boundary in `ARCHITECTURE.md`.

## 1. What has to work

From the Weft cards (Backend 12, Backend 13) and the client's `MediaService`
(`app/src/services/media.ts`):

- **Plain rooms**: voice channels people join, leave and switch between, with
  push-to-talk or voice activation, mute, deafen, per-person volume.
- **Tactical voice**, decided and enforced by the server, never by the client:
  - whisper to a person, a room, a group of rooms or a role, on a held key
    (`beginTransmit(target)` / `endTransmit()`);
  - commander broadcast to every room of a channel group;
  - command staff sitting in a Command room and talking into squad rooms
    without leaving it, and squads hearing them;
  - **radio nets** for ArmA, Star Citizen and other milsim games: named nets
    that members monitor and transmit on, independent of the room they sit in.
  - The proof of concept must show the core of this: *a listener in one room
    hears targeted transmissions from another room without joining it.*
- **Video and screen share** in rooms; private calls peer-to-peer with TURN
  fallback; optional OBS ingest (MediaMTX).
- **Streaming modes**: peer-to-peer/LiveKit by default; an instance owner with
  the hardware and bandwidth can turn on server-based streaming, setting up
  the services it needs (coturn and so on) themselves.
- Opus profiles from 24 to 256 kbps (the server caps the maximum), 48 kHz.

## 2. Boundary (already decided)

The Muster server never touches audio or video packets. It is the control
plane: it decides who may join, speak, whisper or broadcast (through
`permissions`), issues short-lived scoped tokens, **drives the media server's
server-side subscriptions so restricted audio only reaches authorized
listeners**, and hands the client a descriptor `{ provider, url, token,
expiresAt, turn }`. Client-side selective subscription is never authorization.

## 3. Candidates

| | LiveKit (primary) | Mumble (comparison) |
| --- | --- | --- |
| License | Apache-2.0 server | BSD-3-Clause |
| Transport | WebRTC SFU; UDP, TCP and built-in TURN | Own protocol: TLS control, UDP voice (OCB-AES), TCP fallback |
| Video, screen share | Yes, simulcast | No (voice only) |
| Whisper and broadcast | Not built in; built from server-driven subscriptions (below) | Built in: client-registered voice targets (users, channels, groups), shouts, channel links |
| Listening without joining | Server subscribes a participant to tracks of others | Built in: channel listeners (1.4+) |
| Server control | Room service API: tokens with `canSubscribe`, `UpdateSubscriptions` (an admin can subscribe a participant even without `canSubscribe`), `UpdateParticipant` | ICE/gRPC admin interfaces; ACLs and groups mirrored from Muster |
| Client | Browser and Rust SDKs fit the Tauri client | Needs a Mumble protocol stack in the client, separate from video |

Sources: LiveKit room service API and token grants
(docs.livekit.io/reference/other/roomservice-api,
docs.livekit.io/frontends/authentication/tokens), LiveKit server README
(Apache-2.0), Mumble protocol voice targets
(mumble-protocol.readthedocs.io/en/latest/voice_data.html), Mumble 1.4
channel listeners (mumble.info blog).

**Reading:** Mumble has tactical voice natively but no video, so choosing it
means running two media systems. LiveKit covers voice, video and screen share
in one system, and its server API is enough to build tactical voice *if*
switching who hears a speaker is fast enough on a held key. That is the
question the proof of concept must answer with numbers.

## 4. Proposed design on LiveKit

### Rooms

**M1 (decided): one LiveKit room per community**, not one per Muster voice
channel.

- *Per community:* every connected member is one participant in the
  community's LiveKit room. Muster voice channels, nets and whispers are all
  *routing*: who is subscribed to whose audio. Moving between voice channels
  is a server-side subscription change with no reconnect, and listening across
  channels (command into squads, nets) is the same mechanism. Large
  communities need sharding by channel group later.
- *Per voice channel:* simplest mapping, but hearing another channel means
  joining a second room (a second connection per extra channel), which makes
  nets and whispers awkward and slow.

### Server-enforced routing

- Tokens grant `canPublish` (sources the member may use) and
  **`canSubscribe: false`**, so a client cannot subscribe to anything itself.
- Muster holds `roomAdmin` credentials and calls `UpdateSubscriptions` to
  subscribe each participant to exactly the tracks they may hear: everyone in
  their voice channel, the nets they monitor, and whisper and broadcast
  transmissions aimed at them.
- Each speaker publishes **one microphone track**. Talking in the room, a
  whisper and a net transmission differ only in who Muster subscribes to it
  while the key is held, so `beginTransmit(target)` is one API call to
  Muster, which checks `voice.speak` / `voice.whisper` / `voice.broadcast` /
  net permissions and updates subscriptions; `endTransmit()` restores them.
- Whisper privacy: while whispering, the speaker's own room is unsubscribed
  from them, so a whisper is not also heard in the room.
- **M2 (decided): measure both and keep the faster.** The alternative to
  resubscribing on each key press is to publish one track per active
  target class (room, whisper, broadcast, net) and keep subscriptions
  standing, muting and unmuting tracks instead of resubscribing. More tracks,
  no subscription churn on the key press.

### Permissions (new, channel-scoped)

`voice.connect`, `voice.speak`, `voice.whisper`, `voice.broadcast`,
`voice.video`, `voice.share`, `voice.moderate` (server-mute, deafen, move,
disconnect from voice; done, migration 0048), and per net: `net.monitor`,
`net.transmit`. New communities' Admin preset holds them all and the
Moderator preset `voice.moderate`; existing communities' roles are not
changed (owners grant them), as with every permission added so far.

### Radio nets

**M3 (decided): nets are a new channel type**, not tags on voice channels.
A net channel has no members "in" it; people monitor it (hear it) and
transmit on it (with a key), from wherever they sit. Being a channel gives
nets the existing permission overrides, categories and groups for free.

### Streaming and screen share

**M4 (decided).** The server forwards a streamer to the viewers for every
stream and screen share in a community; only 1:1 DM calls are peer-to-peer.
Tiers:

1. *Default:* room video and screen share go through LiveKit (it is already a
   server-forwarding SFU); private 1:1 calls are peer-to-peer with TURN
   fallback.
2. *Large-audience streaming (opt-in by the instance owner):* large-audience
   streams (one sharer to many viewers) via LiveKit egress/ingress or
   MediaMTX (also the OBS ingest path), which the owner deploys and sizes
   themselves, with their own coturn for restrictive networks.

### Endpoints (sketch)

- `POST /api/v1/voice/connect` `{ communityId }` → descriptor.
- `POST /api/v1/voice/channels/{id}/join`, `/leave`.
- `POST /api/v1/voice/transmit` `{ target }`, `DELETE …/transmit`.
- `PUT /api/v1/voice/nets/{id}/monitor`.
- Voice state over the realtime socket: who is where, who is speaking where.
- LiveKit webhooks (signed) to Muster to keep presence honest when a client
  drops.

### Audio quality and platform audio (Ian, 2026-12-06)

Requirement: audio quality and stability must exceed Discord's, on Linux and
Windows. What that means for each side:

- **Server.** LiveKit forwards Opus packets without transcoding, so the
  server adds no quality loss; its part is stability: routing that never
  drops a listener (`routing`), TURN for restrictive networks, and
  forwarding of redundant audio (RED) and Opus in-band FEC, which protect
  against packet loss. Muster may cap bitrates but never lowers quality on
  its own.
- **Client (desktop, owned by Claude after the backend).** Quality is decided
  by the encoder and the audio path:
  - Opus at 48 kHz, fullband, with the existing profiles (24–256 kbps,
    stereo for music), FEC and RED on, DTX off for music, an adaptive
    jitter buffer.
  - Native audio, not the webview's WebRTC: WebKitGTK's WebRTC support
    varies by version and distribution build, so voice runs in the Tauri
    core with LiveKit's Rust SDK and Muster's own audio input and output.
  - Linux: PipeWire natively, with PulseAudio and JACK clients supported.
    Windows: WASAPI (shared mode, and exclusive mode for the lowest
    latency). Echo cancellation, noise suppression and automatic gain are
    switchable per profile, off for music.
- **Measured, not assumed.** The proof of concept (§5) compares against
  Discord as well as TeamSpeak 6 and Mumble: objective quality with ViSQOL
  at each profile and loss rate, mouth-to-ear latency, and recovery from
  network changes.

## 5. Proof of concept (Backend 12)

Built against a real `livekit-server` (single binary, Apache-2.0), with
headless test clients driven from the Rust test suite.

Measured, with the method recorded:

1. **Routing switch latency:** time from `beginTransmit` to the first audio
   frame at the target, and from `endTransmit` to silence. Target: well under
   the ~150 ms where push-to-talk starts to clip words. Both M2 variants.
2. **Leak test:** a listener without permission never receives a whisper,
   broadcast or net frame, including during switches and reconnects.
3. Opus fidelity at each profile, end-to-end latency, behaviour under 1–10 %
   packet loss, and CPU and memory per 10/50/100 participants.
4. **Mumble comparison:** the same whisper scenario on Murmur with voice
   targets, same measurements.
5. **TeamSpeak 6 benchmark:** needs you, since TS6 is closed and the useful
   comparison is how it *sounds and feels*. I'll prepare a scripted test you
   can run with friends on both.

What this sandbox cannot do honestly: real-network latency and loss across
the internet (only loopback and simulated loss here) and subjective audio
quality. Those numbers come from a run on your hardware.

### Stock LiveKit cannot route Muster's clients (found 2026-12-07)

Muster's client tokens have `canSubscribe: false`, so that clients cannot
choose what they hear, and Muster subscribes them through RoomService
`UpdateSubscriptions`. LiveKit documents that an admin may do that "even if
they do not have canSubscribe permission", but **v1.9.11 drops those
subscriptions**: the call answers 200 and nothing is delivered (checked with
LiveKit's Python SDK and Muster's exact grants; the same client with
`canSubscribe: true` is subscribed at once; livekit/livekit#215). Publisher
side track permissions block Muster's subscriptions too, so they cannot
stand in.

The first round of results below missed this: its participants were run
by LiveKit's `lk` CLI, which signs its own tokens with every permission,
`canSubscribe` included.

**Decision (Ian, 2026-12-07):** Muster carries a small patch to LiveKit,
`deploy/livekit/` (Apache-2.0, offered upstream), under which RoomService
subscriptions do not need `canSubscribe` while a participant's own requests
still do, a client cannot take over a subscription Muster withdrew, and
revoking `canSubscribe` keeps Muster's subscriptions. **Muster's voice needs
that build**; with stock LiveKit nobody hears anyone. The measurement now
runs clients that join with the token `POST /voice/connect` issues them, so
it fails on stock LiveKit and passes on the patched build.

### Results (2026-12-07, loopback, patched LiveKit, Muster's own tokens)

Setup: LiveKit server 1.9.11 with `deploy/livekit`'s patch and Muster on one
2-vCPU Xeon VM (2.3 GHz), PostgreSQL 16. Each participant is
`scripts/voice/participant.py` (LiveKit's Python SDK 1.3.0) joining with the
token Muster issued it, the speaker publishing a 440 Hz tone. Listeners
cannot subscribe themselves; Muster routes everything. Measured by
`voice_measure_routing` (below), from the HTTP call to the first (or last)
decoded audio frame at the listener: Muster's routing, LiveKit's
subscription and the client's decoding, without network delay.

| Measurement | p50 | p95 | max |
| --- | --- | --- | --- |
| Join and publish → own channel hears (connect, webhook, route) | 295–329 ms (one sample per run) | | |
| Key down → whisper target receiving (100 rounds, 300 ms holds) | 53 ms | 69 ms | 193 ms |
| Key up → own channel receiving again (100 rounds, 300 ms holds) | 185 ms | 197 ms | 220 ms |
| Key down (15 rounds, 1 s holds) | 44 ms | 52 ms | 56 ms |
| Key up (15 rounds, 1 s holds) | 45 ms | 48 ms | 48 ms |
| Key down (15 rounds, 3 s holds) | 46 ms | 57 ms | 59 ms |
| Key up (15 rounds, 3 s holds) | 44 ms | 48 ms | 62 ms |

These include decoding the first frame, which the first round (which
timed the client's "subscribed" log line, about 35 ms) did not.

- **Muster's own part is about 3 ms** per routing pass (timed separately:
  each `UpdateSubscriptions` call takes about 1 ms on loopback).
- **Re-subscribing within about 300 ms of an unsubscribe costs about
  185 ms**, which is LiveKit's: with holds of a second or more both
  directions settle at about 45 ms. Quick taps under a third of a second
  would clip about the first 185 ms. This is the case M2's alternative
  (standing tracks per target, muted and unmuted by the client) avoids; it
  needs the desktop client to measure, so it is measured there.
- **No leaks:** across all runs, the listener who was never a target never
  received a single audio frame from the commander.
- **Resources:** LiveKit used about 62 MB of memory and 1 % CPU with four
  participants and one audio publisher.
- **Load** (`lk perf load-test`, audio only, every subscriber receiving
  every publisher, clients on the same 2-vCPU VM as the server; these
  clients subscribe themselves, which measures LiveKit's forwarding, not
  Muster's routing):

  | Publishers × subscribers | Tracks received | Loss | LiveKit memory | LiveKit CPU (one core) |
  | --- | --- | --- | --- | --- |
  | 5 × 10 | 50 / 50, ~99 kbps each | 0 % | 166 MB | 7–10 % |
  | 10 × 40 | 222 / 400, 3 tester errors | 0 % | 184 MB | 19–30 % |
  | 10 × 90 | (run did not finish) | | 250–260 MB | 20–40 % |

  At 10 × 40 the simulated clients, not LiveKit, ran out of machine: 50
  WebRTC clients on two vCPUs, while LiveKit itself stayed under a third of
  one core. A meaningful capacity number needs the clients on other
  machines; until then these are lower bounds on what LiveKit can carry.

- **Mumble comparison** (Mumble server 1.5.517 on the same VM, clients
  from pymumble 1.6.1 sending 10 ms frames continuously; the same Command,
  Squad A and Squad B scenario, `scripts/voice/mumble_whisper.py`):

  | | p50 | p95 | max |
  | --- | --- | --- | --- |
  | Key down → whisper target receiving (50 rounds, 300 ms holds) | 18 ms | 20 ms | 21 ms |
  | Key up → own channel receiving again (50 rounds, 300 ms holds) | 17 ms | 19 ms | 20 ms |
  | Key down (15 rounds, 1 s holds) | 18 ms | 20 ms | 20 ms |
  | Key up (15 rounds, 1 s holds) | 13 ms | 18 ms | 19 ms |

  No leaks on Mumble either. Mumble is faster because it routes per
  packet: the client marks each voice packet with its target and the
  server checks the whisper permission as it forwards, so switching costs
  nothing but the next packet. LiveKit routes by subscription, so a switch
  is a subscription change: about 45 ms, and about 185 ms on a quick
  re-tap.

**Reading so far:** both are well inside push-to-talk's budget for normal
use, and LiveKit stays the choice (M5) for voice, video and screen share in
one system. Mumble shows what switching can cost at best, about one packet;
M2's alternative (standing tracks per target, muted and unmuted by the
client, so a switch needs no subscription change) is how Muster can get
there on LiveKit, and is measured with the desktop client.

Still to measure: audio under packet loss (needs a client that records
what it receives, so with the desktop client), capacity with clients on
separate machines, and everything on a real network and by ear (Discord,
TeamSpeak 6), which needs your hardware.

**How to rerun:** start a LiveKit server built with `deploy/livekit`'s patch,
whose keys include `muster-test: voice-test-secret-0123456789abcdef` and
whose webhooks go to `http://127.0.0.1:7998/api/v1/voice/livekit/events`;
install LiveKit's Python SDK (`python3 -m venv venv && venv/bin/pip install
livekit`); then:

```sh
MUSTER_TEST_LIVEKIT_URL=ws://127.0.0.1:7880 MUSTER_TEST_PYTHON=venv/bin/python \
MUSTER_TEST_MUSTER_ADDR=127.0.0.1:7998 \
MUSTER_TEST_ROUNDS=100 MUSTER_TEST_HOLD_MS=300 \
cargo test --test http voice_measure_routing -- --ignored --nocapture
```

Against stock LiveKit it fails: the Command channel never hears the
commander.

## 6. Increments

Each a small PR, in order:

1. `media` module skeleton: config (`MUSTER_LIVEKIT_URL`, key, secret),
   descriptor endpoint, capability, health probe. No routing yet.
2. Voice permissions and presets; voice channel join/leave; voice state
   events; LiveKit webhooks.
3. Server-driven subscriptions for plain rooms (`canSubscribe: false`).
4. Whisper and broadcast via `transmit`, with the leak test.
5. Nets (M3).
6. PoC measurements and the Mumble comparison; write-up and decision
   (Backend 12 done).
7. Backend 13: moderation, video and screen share limits, private calls,
   MediaMTX ingest, large-audience streaming tier (M4).

## 7. Decisions (settled by Ian, 2026-12-06)

| # | Question | Decision |
| --- | --- | --- |
| M1 | LiveKit room per community or per voice channel | Per community |
| M2 | Routing by resubscribing one track, or standing tracks per target class | Measure both; keep the faster |
| M3 | Radio nets as a channel type or as tags | New channel type |
| M4 | Meaning of server-based streaming | The server forwards streams and screen shares to viewers; only 1:1 DM calls are peer-to-peer (TURN fallback). Large-audience egress/MediaMTX stays an owner opt-in. |
| M5 | LiveKit as primary, Mumble only as the measured comparison | Yes |
