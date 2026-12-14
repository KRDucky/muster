# Media: plan for Backends 12 and 13

Status: **superseded in part.** On 2026-12-07 Ian chose mediasoup, run
in-process from the Rust crate, as Muster's one media engine for voice,
video and screen share, replacing LiveKit (Weft decision "Media engine:
mediasoup with Rust control for voice, video and screen share"; benchmark
write-up in §8–§9). The LiveKit design below (§4–§7, decisions
M1–M5 of 2026-12-06) shipped in PRs #72–#80 and is kept as history; what
carries over is the audience logic (channels, `voice.speak`, whispers,
broadcasts, nets, moderation), one router per community as M1's one room
per community, and server-decided routing. How it runs now: §10 and
`ARCHITECTURE.md` (Media engine).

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

### Results so far (2026-12-07, loopback)

Setup: LiveKit server 1.9.11 and Muster on one 2-vCPU Xeon VM (2.3 GHz),
PostgreSQL 16, participants run by LiveKit's CLI (`lk` 2.19.3) publishing a
64 kbps Opus tone. Listeners subscribe to nothing themselves; Muster routes
everything. Measured by `voice_measure_routing` (below), from the HTTP call
to the moment the listener's client reports the track subscribed, i.e.
Muster's routing plus LiveKit's subscription, without network delay.

| Measurement | p50 | p95 | max |
| --- | --- | --- | --- |
| Join and publish → own channel hears (connect, webhook, route) | 114–165 ms (one sample per run) | | |
| Key down → whisper target receiving (100 rounds, 300 ms holds) | 36 ms | 177 ms | 180 ms |
| Key up → own channel receiving again (100 rounds, 300 ms holds) | 174 ms | 178 ms | 338 ms |
| Key down (15 rounds, 1 s holds) | 35 ms | 96 ms | 875 ms |
| Key up (15 rounds, 1 s holds) | 36 ms | 38 ms | 55 ms |
| Key down (15 rounds, 3 s holds) | 35 ms | 52 ms | 57 ms |
| Key up (15 rounds, 3 s holds) | 35 ms | 38 ms | 38 ms |

- **Muster's own part is about 3 ms** per routing pass (timed separately:
  each `UpdateSubscriptions` call takes about 1 ms on loopback).
- **Re-subscribing within about 300 ms of an unsubscribe costs about
  175 ms**, which is LiveKit's: with holds of a second or more both
  directions settle at about 35 ms. Quick taps under a third of a second
  would clip about the first 175 ms. This is the case M2's alternative
  (standing tracks per target, muted and unmuted by the client) avoids; it
  needs the desktop client to measure, so it is measured there.
- **No leaks:** across all runs, the listener who was never a target never
  received the commander's track, not even briefly.
- **Resources:** LiveKit used about 62 MB of memory and 1 % CPU with four
  participants and one audio publisher.
- **Load** (`lk perf load-test`, audio only, every subscriber receiving
  every publisher, clients on the same 2-vCPU VM as the server):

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
  is a subscription change: about 35 ms, and about 175 ms on a quick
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

**How to rerun** (the LiveKit runs above used the LiveKit version of
`voice_measure_routing`, removed with LiveKit; see git history before
Backend 13): the mediasoup version is in §10.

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

## 8. Engine benchmark (2026-12-07, mediamouse)

Status: **draft for Ian.** §5 showed LiveKit switches by subscription
change, slower than engines that switch per packet. This section tests every
realistic engine on the same scenario and ranks them. It proposes M6 below;
M1–M5 stand until Ian decides.

### Method

One scenario for every engine (`harness.py` in the bench). A commander sends
a continuous 440 Hz Opus tone in 20 ms packets. Three listeners: staff (the
commander's own Command channel), alpha (the whisper target) and bravo (never
a target). Each round:

- key down routes the commander to alpha only;
- a hold of 300 ms or 1 s, plus a random 0–40 ms so key events do not
  phase-lock to the packet cycle;
- key up routes the commander back to Command.

What is recorded:

- **Press:** time from key down to the first packet at alpha.
- **Release:** time from key up to the first packet at staff.
- **Cut-off:** time from the key event to the last packet at the audience
  that should have stopped. For engines that switch on the server this is a
  privacy number.
- **Bravo packets:** must be 0.

All times are taken at packet arrival, before any jitter buffer or decoding.
An engine that switches per packet waits for the next 20 ms packet, so its
floor is a p50 of about 10 ms and a p95 of about 20 ms.

The test host was mediamouse (Ryzen 9 9900X, 64 GB). Unless a row says
otherwise, every engine ran on loopback. The host's production load (load
average 39–81) is recorded beside each run. The finalists were rerun on a
quiet host (load 13–17).

### Results: switching (p50 / p95 ms; bravo 0 and no failed round in every run)

| Engine | Switching method | Press | Release | Cut-off p95 | Load |
| --- | --- | --- | --- | --- | --- |
| mediasoup, Rust control (crate 0.35, worker from mediasoup-sys 0.26), **quiet** | server pauses and resumes each listener's consumer | 9.4 / 19.3 | 10.3 / 21.7 | 0–0.4 | 15 |
| Mumble 1.5.517, **quiet** | client marks each packet with a whisper target; server checks the permission per packet | 10.9 / 19.9 | 11.7 / 20.3 | 0 | 14 |
| Own SFU on str0m 0.26 (Rust), **quiet** | server gate per listener, checked on every forwarded packet | 13.1 / 21.9 | 12.3 / 22.3 | 1.9–2.6 | 15 |
| Own SFU on Pion v4.2.29 (Go) | same gate as str0m | 8.7 / 19.7 | 11.2 / 21.8 | 0–0.9 | 39 |
| mediasoup 3.34.0, Node control | same as Rust control | 13.1 / 23.3 | 11.0 / 21.6 | 0.8 | 45 |
| Medooze 1.156.2, mute | server mutes and unmutes each listener's outgoing track | 12.6 / 23.4 | 13.4 / 24.5 | 0.7–0.9 | 79 |
| Medooze 1.156.2, attach | server attaches and detaches each listener's outgoing track | 13.2 / 28.8 | 16.5 / 30.7 | 2.1–3.3 | 60 |
| Janus 1.1.2 VideoRoom | server pauses and starts each subscriber | 13.9 / 25.6 | 12.8 / 28.4 | 1.0–1.2 | 47 |
| LiveKit 1.9.11 with the PR #81 patch, standing tracks | client switches which track carries audio | 26.1 / 35.8 | 29.0 / 39.5 | **80** | 44 |
| LiveKit 1.9.11 with the PR #81 patch, resubscribe | server unsubscribes and resubscribes | 38.3 / 65.3 | 39.1 / 55.6 | 0.6–1.6 | 42 |

The 15 rounds × 1 s runs agree with these within a few ms; all runs are in
`results.jsonl`.

- Every engine that switches per packet sits at the floor. Below about 3 ms
  the differences are noise, so latency on its own does not separate them.
- str0m's 2 ms cut-off belongs to the bench's minimal SFU code, not to str0m.
- LiveKit standing tracks switch on the client. The 80 ms cut-off is audio
  recorded before the key press still draining to the old audience. That is
  harmless for privacy, but the routing is then trusted to the client.
- LiveKit is out (Ian, 2026-12-07): it switches more slowly and does not
  enforce routing on the server without a forked server.

**Could not be driven per listener from the server:**

- **Jitsi Videobridge 2.3**, driven directly over colibri2 without Jicofo or
  XMPP. A listener's set of accepted media can only grow, force-mute silences
  the speaker for everyone, and the only per-listener filter is a message from
  the client. Measured: bravo heard everything.
- **Galene 1.2.2.** Each client chooses which streams it receives, and
  server-side actions apply to a user for everyone. Read from the source, not
  run, because group switching by reconnecting is not a fair substitute.

### Results: real network

Listeners ran on a desktop reached over Tailscale: a direct path over the
internet, desktop on Wi‑Fi, minimum RTT 40 ms. The server stayed on
mediamouse. Remote arrival times were mapped onto the server's clock with the
offset from a minimum-RTT UDP ping. The offset drifted by 0.5–2.3 ms within a
run, so these numbers are good to about ±2 ms.

| Engine | Press | Release | Cut-off p95 |
| --- | --- | --- | --- |
| mediasoup, Rust control | 32.4 / 42.5 | 33.6 / 42.6 | 21–22 |
| Mumble 1.5.517 | 34.1 / 43.7 | 35.4 / 43.7 | 23 |
| str0m | 33.9 / 45.7 | 34.7 / 44.9 | 22–24 |

Each result is the one-way delay (about 20 ms) plus the packet floor; no
engine adds anything of its own. The cut-off here is packets already in
flight when the server stopped sending, not a leak. The three are tied.

### Results: packet loss

Listeners ran in a VM on the same host. Incoming UDP was dropped at random
inside the VM. Values are press p95 / max in ms; bravo was 0 and no round
failed.

| Loss | mediasoup, Rust control | str0m |
| --- | --- | --- |
| 0 % | 21.3 / 25 | 20.9 / 28 |
| 2 % | 21.4 / 42 | 22.1 / 40 |
| 5 % | 24.2 / 43 | 22.6 / 43 |
| 10 % | 25.8 / 50 | 37.3 / 42 (host load 28) |

- A lost packet delays the switch by one packet, so the tail grows and the
  median does not.
- Neither engine recovered lost audio in these setups. Recovery would come
  from Opus in-band FEC and the client's jitter buffer, which this bench does
  not measure. That belongs to the desktop client.
- Mumble was left out: the test client (pymumble) sends voice through
  Mumble's TCP tunnel, so dropping UDP would not affect it. Mumble's loss
  behaviour needs a real Mumble client.

### Results: load (audio only, every listener receives every speaker; 30 s window)

| Engine | 10 speakers × 40 listeners: CPU % (1 core = 100) / RSS MB | 1 × 100 | Notes |
| --- | --- | --- | --- |
| str0m (own SFU) | 22 / 25 | 30 / 25 | 99 % of packets delivered at 1 × 100 |
| mediasoup, Node control | 25 / 248 | 11 / 137 | |
| mediasoup, Rust control | 27 / 178 | 11 / 75 | |
| Mumble | 31 / 18 | 15 / 25 | clients used 232 % CPU |
| Pion (own SFU) | 38 / 322 | 18 / 528 | clients used 114 % CPU |
| Janus | 95 / 61 | 124 / 92 | some listeners got only 89–95 % of packets |
| Medooze | 118 / 1990 | 35 / 627 | plain-RTP mode needs one session per stream, probably inflated |

The clients ran on the same host as the server, at host load 29–71, so these
figures are upper bounds on each server's cost. LiveKit is not measured: its
SDK clients failed under host load, and Ian ruled it out.

### Ranking

The switching rows above are measured. The license, client and operations
columns are assessments, made from each project's code and documentation.

| # | Engine | Why |
| --- | --- | --- |
| 1 | **mediasoup, Rust control** | At the floor, with 0 cut-off. The server enforces routing per listener and the client cannot override it. Low CPU and memory. ISC license. Mature, with video (simulcast and SVC) in the same engine. Muster drives it from Rust through the `mediasoup` crate. |
| 2 | **Own SFU on str0m** | The same latency, and the smallest footprint (25 MB). Pure Rust, MIT or Apache-2.0, and str0m can also run on the client. The cost is that Muster would own an SFU: congestion control, NACK and RTX, and simulcast for video are all ours to write and maintain. |
| 3 | **Mumble** | At the floor, and very light. Whisper, channel listeners and ACLs are built in. But it has no video, so it means running two media systems. The client chooses the target and the server only checks the permission, so Muster must mirror its permissions into Mumble ACLs. The client also needs a Mumble protocol stack. BSD-3-Clause. |
| 4 | Own SFU on Pion | The fastest p50, but Go rather than Rust, and 528 MB of memory at 1 × 100. Its advantages over str0m don't matter for Muster. |
| 5 | Janus | Close to the floor, but its CPU was high under load and listeners lost packets at 1 × 100. GPL-3.0. |
| 6 | Medooze | It works, but its GitHub source repositories now return 404, the last npm release was Nov 2024, and it builds only on Node 20. Too risky to maintain. |
| 7 | LiveKit (patched) | Slower, and server-side routing needs the PR #81 fork. |
| — | Jitsi Videobridge, Galene | Cannot route per listener from the server. |

Opus controls (bitrate, FEC, DTX, stereo) are set by the sender's encoder.
Every engine above forwards Opus without transcoding, so none of them limits
those controls. Mumble additionally caps bandwidth on the server.

### Recommendation (proposed M6)

**Use mediasoup with Rust control for voice, video and screen share.** Step 7
(§9) confirmed it for video.

- **Muster's role:** Muster runs the mediasoup workers as a separate
  `muster-media` process and drives it per listener. Because the media
  process is separate, the §2 boundary holds: the Muster server itself still
  never touches packets.
- **What it replaces:** LiveKit (M5) and the PR #81 patch.
- **Native client:** the Tauri client needs WebRTC (libwebrtc bindings, or
  str0m on the client). The leanest native audio path is SRTP straight into a
  mediasoup plain transport. That path has not been measured, and it would
  have no ICE or TURN.
- **Operations:** a community owner deploys Muster, the media process and a
  UDP port range. Building the mediasoup crate compiles its C++ worker, so
  the build needs a C++ toolchain.
- **Fallback:** str0m, if Muster would rather own all of its media code in
  Rust.
- **Mumble:** it adds nothing a per-packet SFU lacks, and it would mean
  running a second system for video.

### Still open

- VP9 SVC (no frames through any engine in this Chromium build) and
  1440p60 / 4K30 game streams (§9).
- Capacity with the clients on other machines.
- Mumble under loss with a real Mumble client.
- Audio quality by ear against Discord and TeamSpeak 6, with Ian.

## 9. Video and screen-share benchmark (2026-12-07, mediamouse)

### Method

- **Engines:** mediasoup 3.x through the Rust crate (0.35), LiveKit 1.9.11
  (patched) and Janus 1.1.2 VideoRoom. A direct peer-to-peer call is the
  baseline. The own SFUs (Pion, str0m) were not run: they forward no video
  today and have neither simulcast layer selection nor bandwidth estimation.
  Adding those is exactly the work mediasoup and LiveKit already contain.
- **Client:** headless Chromium 159 through Playwright 1.65, one page per
  participant, with each engine's own JS client (mediasoup-client 3.26,
  livekit-client 2.26, plain `RTCPeerConnection` for Janus).
- **Sources:** two 6 s 1080p30 y4m loops, "screen" (text and UI) and "game"
  (high motion). A 38-block binary timestamp strip is drawn into every frame
  at send time.
- **Latency:** glass to glass, read from the strip in
  `requestVideoFrameCallback`. On one host there is one clock; for viewers
  in the LAN VM the clock offset is measured per page (about −1.7 ms,
  0.6 ms RTT) and subtracted.
- **Defaults:** VP8 simulcast (3 layers, top 3.5 Mbit/s), 60 s windows after
  a 30 s warm-up, bravo (never allowed) present in every run.
- One JSON line per run in `video-results.jsonl`.

### Results: join, switch, enforcement (n = 30, ms)

| Engine | Join p50 / p95 | Switch p50 / p95 | Old frames after switch | Bravo |
| --- | --- | --- | --- | --- |
| mediasoup | 832 / 1858 | 291 / 491 | 0 | 0 bytes, 0 frames |
| LiveKit | 537 / 952 | 455 / 779 | 0 | 0 bytes, 0 frames |
| Janus | 809 / 1262 | 502 / 3397 | 0 | 0 bytes, 0 frames |

Join includes different work per engine: mediasoup's transport DTLS happens
on the first consume, Janus opens a new PeerConnection, LiveKit's subscriber
connection already exists. Over the LAN VM: mediasoup 838 / 1824, LiveKit
461 / 885. Bravo received nothing in any scenario.

### Results: steady 1080p30 (60 s, 2 viewers)

| Engine, codec | Screen fps, latency p50/p95 | Game fps, latency p50/p95 | Server CPU, RSS |
| --- | --- | --- | --- |
| Peer to peer, VP8 single | 29, 48/65 | 30, 29/46 (Chrome sent 360p) | — |
| mediasoup VP8 simulcast | 26.5, 78/129 ¹ | 27, 41/44 | 1.1 %, 40 MB |
| mediasoup AV1 SVC (L3T3_KEY) | 29.5, 88–122/139–172 | 23.4, 38/56 | 0.8 %, 39 MB |
| mediasoup H.264 simulcast | 29.5, 34/51–66 | 30, 25/41 (held 540p) | 0.7 %, 39 MB |
| LiveKit VP8 simulcast | 27, 82/102 ¹ | 25.7, 31/48 | 2.6 %, 265 MB |
| LiveKit AV1 SVC | 29.4, 58/75 | 23.2, 30/46 | 1.4 %, 122 MB |
| Janus VP8 simulcast | 28.3, 60/79 | 24.1, 28/45 | 2.6 %, 31 MB |
| Janus AV1 SVC | 29.4, 55/89 | 29.8, 52/69 | 1.8 %, 28 MB |

¹ About 18 freezes (5–6 s in all) per minute, in 300 ms gaps exactly every
6 s: the loop point of the screen clip, where the whole picture changes at
once. mediasoup and LiveKit pace that burst out to the viewer; Janus
forwards it immediately and showed no freezes. It is an artefact of the
test clip (a real screen share does this on a window switch, not every
6 s), and it does not occur with AV1 or H.264.

### Results: constrained viewer (one viewer in the VM, `netem rate`; screen, VP8 simulcast)

| Engine | 1.5 Mbit/s | 800 kbit/s | Limit lifted |
| --- | --- | --- | --- |
| mediasoup | Moved to 480 wide in 9.5 s; 21.5 fps, 3 s frozen | 480 wide; 27.5 fps, 0.2 s frozen | Back to 1080p in 1.4 s |
| LiveKit | 960 wide after 18.7 s; 7.8 fps, 10 s frozen | 480 wide after 8.5 s; 7.8 fps, 17 s frozen | 1080p only after 28.6 s |
| Janus | No adaptation: 0.2 fps | 0 fps | Recovered |

The two unconstrained viewers were unaffected on every engine. Janus
VideoRoom does not choose a lower layer for a slow subscriber by itself;
Muster would have to build that.

### Results: loss on one viewer (fps on that viewer; the others unaffected)

| Engine | 2 % | 5 % | 10 % |
| --- | --- | --- | --- |
| mediasoup | 25 | 22.9 | 20.4 (moved to 960 wide) |
| LiveKit | 17.5 | 15.7 | 8.9 (13 s frozen) |
| Janus | 2.2 ² | 21.5 | 10.3 (13 s frozen) |

² Unexplained: worse than 5 %, with 11 PLIs. Otherwise recovery was by
NACK/RTX on all three (0–3 PLIs per phase).

### Results: codecs (screen share, end to end)

| Codec | mediasoup | LiveKit | Janus |
| --- | --- | --- | --- |
| VP8 simulcast | yes | yes | yes |
| H.264 simulcast | yes | yes, capped at 720p | yes |
| AV1 (L3T3_KEY SVC) | yes | yes | yes |
| AV1 simulcast | yes | sent as one SVC stream | sent as one layer |
| VP9 simulcast | yes | fell back to VP8 ³ | sent as one L3T1 stream |
| VP9 SVC (L3T3, L2T3) | no frames | fell back to VP8 ³ | no frames |

Even peer to peer, this Chromium sent L1T2 when asked for VP9 L3T3_KEY, so
the VP9 SVC failure is probably the browser build, not the engines.
³ Possibly the bench's LiveKit glue rather than LiveKit.

### Results: load (VP8; 30 s window; all clients on mediamouse)

| Shape | mediasoup CPU, RSS | LiveKit CPU, RSS | Janus CPU, RSS | Delivered fps p50 |
| --- | --- | --- | --- | --- |
| 1 × 1 | 0.8 %, 40 MB | 1.7 %, 115 MB | 1.8 %, 28 MB | 26.5–27.8 |
| 1 × 10 | 3.2 %, 44 MB | 5.0 %, 174 MB | 11.1 %, 38 MB | 27.1–27.8 |
| 1 × 25 | 7.6 %, 49 MB | 11.7 %, 306 MB | 33 %, 61 MB | 20–24 ⁴ |
| 1 × 50 | 12.1 %, 58 MB | 16.8 %, 438 MB | 44.5 %, 87 MB | 8–9.5 ⁴ |
| 5 × 10 | 13.8 %, 68 MB | 24 %, 532 MB | 35 %, 85 MB | 8–17 ⁴ |
| 20 cameras 360p, all to all (380 tracks) | 28 %, 70 MB | 42 %, 483 MB | 77 %, 113 MB | 9–10 ⁴ |

⁴ **The clients were the limit,** not the servers: the headless Chromes used
11–18 cores (client CPU 1130–1800 %) and the host load reached about 60, and
fps fell the same way on all three engines. Server CPU and RSS are
comparable across engines; delivered fps at 25+ viewers is not.

### Ranking (video and screen share)

| # | Engine | Why |
| --- | --- | --- |
| 1 | **mediasoup, Rust control** | Best adaptation by far (a slow viewer moved down in 9.5 s and back in 1.4 s) and best under loss. Fastest switch. Lowest server CPU and memory under load. AV1, H.264 and VP8 all work. The Rust crate lacked nothing needed; it only needed the empty CNAME filled as Node mediasoup does. Slowest join p95 (1.9 s), because transport setup happens on first consume. |
| 2 | LiveKit (patched) | Fastest join, works, but adaptation is slow (19 s, with long freezes), weaker under loss, 5–8 × the memory, and server-side routing still needs the PR #81 fork. |
| 3 | Janus VideoRoom | Lowest latency on steady screen and no pacing freezes, but no per-subscriber adaptation (a 1.5 Mbit viewer got 0.2 fps), a 3.4 s switch p95, and the highest CPU under load. GPL-3.0. |

### One engine or a split

**One engine: mediasoup with Rust control, for both audio and video.** It
was first for audio and is first for video. A split would add a second media
system without buying anything: no other engine beats it on more than join
time. What Muster still has to write is the policy on top: which layer a
viewer may get (mediasoup already picks by bandwidth), keyframe requests on
join, and the channel permissions that decide who consumes what. Simulcast,
SVC and bandwidth estimation come with the engine. The desktop client needs
libwebrtc (or str0m) either way; mediasoup's protocol is plain SDP-less
parameters, which a Rust client can drive without mediasoup-client.

The bench and its raw results live in `voice-bench/` on mediamouse. They move
to `scripts/voice/bench/` once PR #81 is merged or superseded.

## 10. Routing on mediasoup (Backend 13)

### Why mediasoup (re-checked against stock LiveKit, 2026-12-08)

The choice was re-tested against **stock LiveKit 1.13.11, with no fork**,
on an idle desktop (Ryzen 5 9600X) and over a real link (listeners on a
second host over Tailscale, about 40 ms round trip). The full write-up and
the bench are in the voice-bench tree (`DECISION-BENCH.md`). The result:
mediasoup stays, until LiveKit solves the problems below.

**Routing.** Stock LiveKit can enforce Muster's routing in one way only:
*rooms as audiences*. Each channel and net is a room, each listener has an
inbox room for whispers, tokens decide who may join, publish and subscribe
where, and the speaker keys a standing publish-only connection per target.
The server then enforces deafen, server mute and removal on its own (5-15 ms
over the real link). The other ways fail:

- server-side `UpdateSubscriptions` for clients that may not subscribe is
  still refused on 1.13.11 (it needs the PR #81 fork);
- publisher track permissions switched with multi-second tails (p95 2 s);
- `ForwardParticipant` and `MoveParticipant` are Cloud-only.

**Why mediasoup won:**

| | mediasoup | stock LiveKit |
| --- | --- | --- |
| whisper delivered, real link, p50/p95 | 38 / 71 ms | 60 / 77 ms (rooms) |
| whisper to 25 people | one uplink, server fans out | 25 client connections: ~5 s to set up, 1.5-2 cores on the speaker |
| viewer on an 800 kbit/s link | 28.6 fps, no freezes | 10 fps, 9 s frozen (send-side BWE; default is worse) |
| viewer with 10 % loss | 16.7 fps | 7-11 fps |
| join to first frame, p50 | 218 ms | ~300 ms |
| server CPU / memory | about half / about a fifth | |

Steady video without network trouble is the same on both. LiveKit has VP9,
which Muster's router does not offer.

**What the choice costs, and Muster now owns.** LiveKit's advantage is what
it ships: Egress (track and room recording worked), Ingress (an RTMP stream
was in the room 0.55 s after the push), built-in TURN, and a Rust SDK. On
mediasoup:

- **TURN:** coturn in the compose stack, with credentials from Muster
  (tested: relay-only viewers join and play);
- **recording:** a plain transport into ffmpeg or GStreamer;
- **OBS ingest:** MediaMTX (WHIP and RTMP from OBS) into a plain transport;
- **the native client:** there is no mediasoup Rust client. The Tauri
  client starts with `mediasoup-client` in its web view; Linux's web view
  (WebKitGTK) has the weakest WebRTC, so that is checked first;
- **more than one host:** routers can be piped between hosts, but Muster
  would build that. One host is enough for a community server.

Revisit when LiveKit's open-source server can route per listener on the
server (subscriptions for clients that may not subscribe, or
`ForwardParticipant`) and matches mediasoup's congestion handling.

**The process boundary (§2).** §8 proposed a separate `muster-media`
process so the Muster server never touches packets; the build runs the
workers in-process, as the migration plan specified. Whether §2 is a rule
(then the workers move to their own process, driven over a local channel)
or a preference (then §2 is amended) is Ian's decision, still open.

Muster owns the media path, so routing needs no external server, token or
webhook. The workers run inside the Muster server process (the crate starts
them as threads), not as the separate `muster-media` process §8 proposed,
so the §2 boundary no longer holds as written: the server process now
carries packets, on the workers' own threads.

- **Transports.** Each member has at most one sending and one receiving
  WebRTC transport per community, made through the media API
  (`API.md`, Media). Having one is being connected to the community's
  voice.
- **Consumers, paused.** Every listener gets a consumer, made by the
  server, paused, and announced with `media.consumer.created`, of each
  microphone in a channel they can view, so a press there is only a
  resume. Anyone else's (a whisper or net from a channel they cannot see)
  is made the first time it reaches them and kept; that first press costs
  one consume more. A consumer that never ran is closed when its speaker
  leaves the listener's sight. So a consumer tells a listener of nobody
  `voice.joined` would not (Graphify on #86). `voice::sync` works out the audiences exactly
  as before (§4) and `media::Media::route` applies them: it pauses every
  consumer that should not run, then resumes every one that should, so a
  switch never lets anyone hear an old and a new audience at once. A
  listener whose pause fails has its receiving transport closed (fail
  closed), and the pass reports the failure.
- **Removal.** `voice::rooms::run` checks every member with media every
  15 seconds, and at once after a kick, ban, leave, suspension or deletion,
  and closes the transports of whoever may not connect.
- **Re-routing** happens on every join, leave, move, transmit, moderation
  action and permission change as before, and when a transport or
  microphone appears or goes.

**Measured** (`voice_measure_routing`, real Opus RTP through a mediasoup
worker over plain RTP, Muster and PostgreSQL 16 on one host, the same
Command, Squad A and Squad B scenario as §5, 20 rounds of 300 ms holds,
the speaker sending a packet every 20 ms):

| | p50 | p95 | max |
| --- | --- | --- | --- |
| Key down → whisper target receiving | 17 ms | 18 ms | 19 ms |
| Key up → own channel receiving again | 17 ms | 36 ms | 37 ms |
| Key up → whisper target's last packet | 0 ms | 18 ms | 20 ms |

Producing to first packet in the speaker's own channel took 43 ms. Bravo
(never a target) received no packet at all, and the Command channel
received none during any whisper; the test fails on either. With one
packet every 20 ms, a switch can only be seen at the next packet, so
these are within one packet of Mumble's per-packet routing (§5). This is
the evidence Backend 12 waited for.

**How to rerun:** with `DATABASE_URL` set,
`MUSTER_TEST_ROUNDS=100 MUSTER_TEST_HOLD_MS=300 cargo test --test http voice_measure_routing -- --ignored --nocapture`.
It needs no other server; CI runs it with the ignored tests.

## 11. Tuning video (Backend 13, step 4c, 2026-12-08, mediamouse)

Step 4 asked for three things from §9 to be looked at before video is called
done: join to first frame (p95 1.9 s), screen-share freezes on whole-picture
changes, and AV1 screen latency. The §9 bench was rerun with its mediasoup
server rebuilt on the crate Muster uses (0.36), the transport starting at
Muster's 1 Mbit/s, VP8 simulcast or AV1 SVC (L3T3_KEY), 1080p30 "screen"
source, 30 joins per row, host load 1–3 (one row 12).

**Join.** Two things made up the time:

- **Connecting the receiving transport.** mediasoup-client connects a
  transport (ICE and DTLS) on its first consume. §9 timed a viewer whose
  transport had never been used, which is where the 1.9 s p95 came from:
  with the transport already connected, the same join was 484 / 577 ms
  (p50 / p95) against 625 / 1714 ms. In Muster a member's receiving
  transport is connected by the microphones they get when joining voice,
  well before they open a stream. **Clients must keep it that way:**
  create and connect the receiving transport when joining voice, not when
  the first video is opened.
- **The first key frame.** A viewer's first picture is a key frame, and at
  1080p that frame is large: Chrome's send pacer on the publisher held it
  for about 300 ms (the first frame's own latency was 317 ms, against 64 ms
  once it flows). The starting bitrate changed nothing (1, 3 and
  10 Mbit/s: 484–551 ms p50).

**Fix (this step):** a camera or screen consumer starts on its lowest layer
and is raised to the best the first time it forwards, unless its viewer
chose layers by then (`media::LOWEST_LAYERS`). The small key frame arrives
at once; mediasoup keeps forwarding the low layer until the higher one's key
frame is there, so the raise costs no gap. Viewers still held 1920×1080
for the whole of a 30 s steady window.

| Join, transport connected (ms) | Starting on the best | Starting on the lowest |
| --- | --- | --- |
| VP8 simulcast, p50 / p95 | 530 / 624 | **272 / 325** |
| AV1 SVC, p50 / p95 | 842 / 932 | **244 / 264** |
| First frame's own latency, p50 (VP8 / AV1) | 321 / 648 | 63 / 31 |

**Freezes on a whole-picture change** (§9 footnote 1) are not made by
mediasoup. At every loop of the clip Chrome's encoder sent "huge" frames
(`hugeFramesSent`) and its own pacer held the top layer's packets for
170–360 ms on average in that second, while its upstream estimate stayed
at 6–7 Mbit/s. Janus, with the same layer targets, scalability modes and
estimate, got no huge frames and a 90 ms worst second; why the encoder
behaves differently there was not found. Server settings do not reach it.
**AV1 has none of it** (no freezes, pacer worst second 38 ms), and H.264
had none in §9. Clients should prefer **AV1, then H.264, then VP8** for
screens; VP8 stays the fallback. A real screen changes the whole picture
on a window switch, so this is one hitch of about 300 ms there, not one
every 6 s.

**AV1 screen latency** was 68–85 ms p50 (p95 86–103 ms) with no freezes,
not the 88–122 ms of §9; nothing needed changing.

**Not covered:** a real network (all on one host), AV1 layer switching from
a real browser beyond the join above, the desktop client.

Evidence: `voice-bench/logs/*-4c-*.log` and `4c-*.json` in
`/mnt/tank/claude-vms/artifacts/voice-bench/` on mediamouse; the bench
changes (`warm=1`, `startLayer=`, `START_LOW=1`, pacer statistics) are
in `voice-bench/video` and `4c-bench-changes.patch` there.

## 12. OBS ingest over WHIP (Backend 13, step 5, 2026-12-09)

**What it does.** A member streams from OBS (or any WHIP client, RFC 9725)
as their **screen share** in the voice channel they are in (Ian, 2026-12-09:
screen share first, stream channels with OBS as one input later). The
stream is routed, limited and taken down exactly like a screen shared from
the app: the others in the channel receive it, `voice.share` is needed
there and checked on every routing pass (its sound, like any screen
sound, follows the same right as the microphone in that channel:
`voice.speak` in a voice channel, `stream.live` on a stage), and leaving
voice ends it. The
server forwards what OBS sends and never re-encodes.

**Opt-in.** The instance owner turns it on with
`MUSTER_MEDIA_OBS_INGEST=true` (off by default); `/api/capabilities` then
lists `media.whip`. A stream costs the server what a screen share does.

**Setting up OBS.** In Muster, make a stream key for the community
(`POST /api/v1/media/communities/{id}/ingest`, API.md). In OBS: Settings ›
Stream › Service **WHIP**, Server the returned `url`, Bearer Token the
`streamKey`. Join a voice channel, then Start Streaming. A new key replaces
the old one and ends a stream sent with it.

**How the offer becomes producers** (`server/src/media/whip.rs`):
mediasoup speaks RTP parameters, not SDP, so the server reads the offer
itself and refuses rather than guesses:

- one audio and one video section at most, bundled on one transport,
  sending; the audio becomes the screen's sound, the video the screen;
- the client's first codec the router takes: Opus; VP8, H.264 or AV1, with
  RTX when offered. H.264 is matched by profile as mediasoup does, so the
  router now also lists **baseline (42001f), main (4d001f) and high
  (64001f)** after constrained baseline: FFmpeg declares baseline, and
  encoders may declare main or high. Browsers still send constrained
  baseline, listed first;
- simulcast by `rid` (`a=simulcast:send`, needing the `rtp-stream-id`
  header extension) or by SSRC (`a=ssrc-group:SIM`), up to four streams,
  lowest first: by `max-width`/`max-height` when every rid has one,
  otherwise in the client's order (browsers list the smallest first).
  **H.264 simulcast keeps only the largest stream** (the largest not
  offered paused, `~rid`, unless all are; by `rid`, the answer
  names only it, so the client stops sending the others): mediasoup
  (mediasoup-sys 0.27) cannot switch an H.264 consumer to another spatial
  layer once it has forwarded one, while VP8 switches. Measured with
  Chromium over WHIP: an H.264 HLS outlet stayed on the layer it started
  on for the whole run, a VP8 one went 0 → 1 → 2. Simulcast is therefore
  VP8, and `produce` refuses H.264 with more than one encoding;
- the DTLS role the client asks for: `actpass` or `active` makes the server
  the DTLS server, `passive` (FFmpeg) makes it the client;
- the answer is ICE-lite with every candidate (no trickle; `PATCH` is
  `405`), `201` with `Location` for `DELETE`.

**When a stream ends:** its `DELETE`; a new stream or a new key from the
same member; removing the key; losing `voice.share` or leaving voice (on
the next routing pass); losing `voice.connect`; and a client that vanishes
without `DELETE`, when its DTLS session closes or, failing that, when ICE
consent lapses after 30 seconds. It cannot start while the member shares a
screen from the app (`409`), and a screen from the app cannot start while
it runs.

**Tests.**

- Unit (`media::whip`): two real offers, FFmpeg 8.1's (one stream by SSRC,
  RTX, baseline H.264, DTLS `passive`) and Chromium 159's (three `rid`
  simulcast streams), become the expected producers on a real router and
  answers; sized rids sort lowest first; 19 kinds of unreadable or
  unusable offer are refused; replacing, ending and conflicting with an
  app share leave nothing behind.
- PostgreSQL (`whip_ingest_is_a_screen_share`): keys, every refusal
  (`401`, `415`, `400`, `409`, `403`), the viewer receiving both sources,
  `DELETE`, losing `voice.share`, key rotation and removal.
- **Real client end to end** (`whip_client_reaches_viewers`, run locally;
  CI has no WHIP client): headless Chromium 159 as a WHIP client
  (`voice-bench/video/whip_client.mjs`) streamed an animated 1280×720
  canvas as H.264 and a tone as Opus into the server; a member in the same
  channel received, in 3 s:

  | Client | Video packets | Audio packets | H.264 NAL types | Ended |
  | --- | --- | --- | --- | --- |
  | Simulcast q/h/f (320×180, 640×360, 1280×720) | 210 | 143 | 1, 5, 7, 8 | at `DELETE` |
  | One stream (it settled at 640×360) | 121 | 150 | 1, 5, 7, 8 | at `DELETE` |
  | Simulcast, closed without `DELETE` | 88 | 152 | 1, 5, 7, 8 | 29.6 s later (ICE consent) |

**FFmpeg 8.1 from Linux distributions cannot connect, and Muster cannot fix
that.** Ubuntu's and Debian's FFmpeg use GnuTLS, and FFmpeg 8.1's GnuTLS
code makes its DTLS certificate on P-224 (`GNUTLS_SEC_PARAM_MEDIUM`).
mediasoup's OpenSSL 3.5 does not accept P-224, so the handshake fails
(`wrong curve`). Reproduced without Muster: `gnutls-serv` with such a key
and `openssl s_client -dtls1_2` fail the same way, and succeed once the
client allows P-224. FFmpeg's master branch uses P-256. FFmpeg built with
OpenSSL is not affected (not run here: building it was not permitted in
this session).

**Not covered:** OBS itself (not available on mediamouse), so OBS's own
offer is untested; a real network (all on one host). A plain-RTP test
viewer of a Chromium simulcast stream stayed on its lowest layer although
its preferred layers were raised to the top (accepted by mediasoup);
browser viewers, which estimate bandwidth, held the top layer in §11. Why
the plain viewer does not switch was not found.

Evidence: `muster-whip-*-e2e.log` in `/mnt/tank/claude-vms/artifacts/`
on mediamouse, and the client `voice-bench/whip_client.mjs` there.

## 13. Stream channels (Backend 13, step 5, 2026-12-09)

Server-based streaming (M4): a `stream` channel is joined like a voice
channel, to watch. Members with `stream.live` there (channel-scoped, not in
the default role) are its streamers: everyone in the channel hears their
microphone and receives their camera, screen and screen sound through the
SFU, as in a voice channel. Everyone else there is a viewer, heard by
nobody and allowed no camera or screen. A streamer can send from the app or
from OBS (§12): the ingest lands in whatever channel its member is in, and
needs `stream.live` in a stream channel instead of `voice.share`. Nothing
else is new: the same transports, consumers, layers, moderation and
take-down on every routing pass. Viewers count as voice states, so the
channel's member list is its audience.

Large audiences spread over workers (§16). Still to come: viewers outside
the community.

## 14. Private calls (Backend 13, step 5, 2026-12-09)

1:1 calls in direct conversations are **peer to peer** (M4): the two
clients connect to each other, and the server is never on the media path,
so a call costs the server nothing but a few signalling requests. The
server (`server/src/calls.rs`):

- rings the other participant (`call.ringing`), who accepts or declines;
- relays each client's WebRTC description and ICE candidates to the other
  (`call.signal`), as written, once the call is accepted; it never reads
  them;
- hands each participant the instance's STUN and TURN servers, with a
  TURN credential in the TURN REST API form coturn checks with a shared
  secret (`<expiry>:<account>`, `base64(HMAC-SHA1(secret, username))`),
  valid 12 hours, and only for a call they are in;
- ends a call on a hang-up, after 30 seconds unanswered, when a participant
  has had no realtime connection for two checks 15 seconds apart, when a
  new call starts in the same conversation, and when a participant may no
  longer message the other (checked at their next call request).

Calls are kept in memory, as the process is the only server. Who may call
is who may message: the two share an active community and both accounts
are active.

**Privacy.** Peer to peer shows each the other's IP address. Every account
has a relay-only setting (`calls_relay_only`, migration 0051, **on by
default**, Ian 2026-12-09): with it, and TURN on the instance, `ice-servers`
tells the client `iceTransportPolicy: "relay"`, so it offers only relay
addresses and the other participant sees the relay's. Each setting protects
its own account. It costs the instance the call's bandwidth through the
relay, and a little latency. The server does not police it: a modified
client can still offer its own address, which only exposes that client.

**Tests.** Unit: settings, the TURN credential against Python's
`hmac`/`hashlib` for the same input, ringing, missing, accepting,
replacing and ending on disconnection (with paused time). PostgreSQL
(`private_calls`): who may call, answer, signal and get credentials, the
relayed messages and every event, size limits, declines, replacement, and
a participant leaving their shared community.

**End to end** (`private_call_connects`, run locally; CI has neither a
browser nor coturn): two headless Chromium 159 peers
(`voice-bench/video/call_client.mjs`) called each other through the call
API and realtime events, with the `iceTransportPolicy: "relay"` the server
answered for both (the default setting), through coturn
4.7 (`use-auth-secret`) using the credentials Muster handed out. The call
connected over relay candidates on both sides; in 4 s the callee decoded
120 video frames and received 200 audio packets, and the hang-up reached it
as `call.ended`. With a wrong secret coturn refused the credentials
("Cannot find credentials of user") and the call never connected, so the
pass was coturn checking Muster's credentials. **Not covered:** a real
network (all on one host), the desktop client.

Evidence: `muster-private-call-e2e*.log` in `/mnt/tank/claude-vms/artifacts/`
on mediamouse, and the client `voice-bench/call_client.mjs` there.

## 15. External streams and the embed allowlist (Backend 13, step 5, 2026-12-09)

A stream channel shows two kinds of live stream: members live through the
server (§13), and **external** ones, a member's stream on Twitch, YouTube,
Kick or a self-hosted Owncast, shown through the platform's own player
(`server/src/streams.rs`). `GET /api/v1/communities/{id}/streams` lists
both for the stream channels the caller can view (the app's
`StreamingService.listLive`).

**The allowlist.** A player is embedded only from an allowed origin: the
built-in `https://player.twitch.tv`, `https://www.youtube-nocookie.com` (no
cookies until played) and `https://player.kick.com`, and the owner's own
(`MUSTER_EMBED_ORIGINS`, provider `owncast`). The server checks the address
when it is set (`https://`, no credentials, an allowed origin) and again
whenever streams are listed, so removing an origin hides its streams at
once; clients check it a third time before rendering the frame, as the app
already does. Only members with `stream.live` in the channel may set one,
and a stream is listed only while they keep it.

**Public on its platform.** An external stream is public there whatever the
channel's permissions; the channel only decides who sees it in Muster.
Every external stream says so (`publicOnProvider: true`), and clients show
it (the app does, HANDOFF.md).

**Not here yet:** realtime events for streams starting and ending (clients
poll), the platforms' viewer counts, and viewers outside the community.

## 16. Large audiences: spreading over workers (Backend 13, step 5, 2026-12-09)

A mediasoup worker is one thread on one core, and a community used to have
one router on one worker, so one core carried everyone in it. Now a
community's router takes `MUSTER_MEDIA_ROUTER_PEERS` members (default 200);
the next member goes to a new router of the community on a worker it has
none on (the least busy), and once every worker has one of its routers,
members go to its emptiest. A member's transports all sit on one router. A
listener on another router than the sender receives through a pipe
(mediasoup's `pipe_producer_to_router`): one per producer per router,
whatever the number of listeners there, closed once nobody there consumes
it. Routing, permissions, layers and pausing are unchanged: a consumer on
another router behaves like one on the sender's. With one worker (the
default) nothing changes. Ian chose this first, with an HLS broadcast mode
for audiences beyond one machine later (2026-12-09).

**Measured** (`media::tests::measure_spread`, on mediamouse, 24 cores, load
12–19). One sender, a screen share as VP8 RTP at 2.5 Mbit/s (260 packets
a second), to plain-RTP viewers in the same process, over 10 s:

| Viewers | Workers | Placement | Worker CPU (% of a core) | Delivered | Worst viewer |
| --- | --- | --- | --- | --- | --- |
| 200 | 1 | 201 | 33 | 99.9 % | 99.9 % |
| 400 | 1 | 401 | 61 | 99.96 % | 99.9 % |
| 400 | 4 | 200, 200, 1 | 21, 21, 0.5 | 99.9 % | 99.9 % |
| 800 | 1 | 801 | 93 | 85 % | 85 % |
| 800 | 4 | 201, 200, 200, 200 | 34, 34, 33, 33 | 99.9 % | 99.9 % |
| 1200 | 1 | 1201 | 100 | 32 % | 32 % |
| 1200 | 4 | 301, 300, 300, 300 | 39, 38, 38, 38 | 99.9 % | 99.9 % |
| 1600 | 1 | 1601 | 100 | 30 % | 30 % |
| 1600 | 4 | 401, 400, 400, 400 | 61, 60, 59, 59 | 99.6 % | 99.6 % |

One worker runs out at about 800 viewers, and past that every viewer loses
packets. Four workers carry 1600 with room to spare. Pipes cost little:
400 viewers over two workers took 42 % of a core in all, against 61 % on one.
The default of 200 members a router keeps each worker near a third of a
core for one such stream, with headroom for the voice and cameras of the
same members. Rerun with `MUSTER_TEST_VIEWERS`, `MUSTER_TEST_WORKERS`,
`MUSTER_TEST_KBPS`, `MUSTER_TEST_ROUTER_PEERS` and `MUSTER_TEST_SECONDS`
(`cargo test --release --lib media::tests::measure_spread -- --ignored
--nocapture`, with an open-file limit above twice the viewers).

**Limits.** These are lower bounds on loopback: the viewers ran in the
server's own process, and real viewers add WebRTC's encryption (SRTP)
and congestion control. Every WebRTC transport binds its own UDP port, so
the RTC port range caps a server's members (one or two ports each); a
shared `WebRtcServer` port would lift that and is not done. One machine is
the ceiling: audiences beyond it are for the HLS mode (§17).

## 17. HLS broadcast through MediaMTX (Backend 13, step 5, 2026-12-09)

For audiences beyond one machine (§16's ceiling), a stream channel can
broadcast: each member live in it is handed to a MediaMTX the owner runs,
which serves the stream as HLS, behind a CDN if wanted. Ian chose MediaMTX
over FFmpeg inside Muster (the image stays as it is, and a proven program
does the serving) and H.264 only (HLS cannot carry VP8; repackaging costs
almost nothing where re-encoding costs about a core per 1080p stream).

**How** (`server/src/hls/`). At the end of every routing pass, Muster
works out who is live in a broadcast channel with H.264 video: their
screen, else their camera, with the screen's sound or else their
microphone when their channel hears them (nobody transmits from a stream
channel, so a whisper never reaches a broadcast); a server-muted streamer is broadcast
without sound, as their channel hears none. For each it opens an outlet on the
streamer's router (a plain transport and a consumer, outside routing),
publishes to MediaMTX with a minimal RTSP client (`ANNOUNCE`, `SETUP` over
UDP, `RECORD`, with Basic authentication from `MUSTER_HLS_RTSP_URL`), and
points the outlet at the ports MediaMTX gives. Starting runs in the
background; one that fails waits 30 s. A broadcast ends, with `TEARDOWN`,
when its streamer leaves, stops, loses `stream.live`, the channel stops
broadcasting, or MediaMTX goes away (an `OPTIONS` every 15 s). Muster asks
for a key frame every 2 s, since HLS segments start on one and browsers
send them only when asked; OBS sends its own.

**Who watches.** Each broadcast gets a new random path,
`muster/<128 bits>`, and its playlist address is the stream's `hlsUrl` in
`GET /communities/{id}/streams`, which only lists channels the caller can
view. The address is a capability rather than a signed one: MediaMTX
lets anyone read under `muster/` (`deploy/mediamtx.yml`), so a CDN can
cache it, and whoever is given the address can watch until the broadcast
ends. Per-viewer signed links (MediaMTX's HTTP or JWT authentication) would
cost a check per request and defeat caching; they are not done.

**Codec.** A broadcast channel refuses a camera or screen that is not
H.264, both from the app's `produce` and from WHIP. A browser sends H.264
when the client prefers it; OBS sends it by default.

**Checked** (`hls_broadcast`, MediaMTX 1.22.1 with `deploy/mediamtx.yml`
on mediamouse, `/mnt/tank/claude-vms/artifacts/muster-hls-e2e.log`).
FFmpeg's H.264 (640x360, 30 fps, a key frame a second, 1200-byte RTP
packets) went to Muster as a member's screen share in a broadcast
channel, with Opus as her microphone from the same port. Muster published
both to MediaMTX with its password, and MediaMTX served a low-latency HLS
playlist of H.264 and Opus (`avc1`, `opus`; "2 tracks (H264, Opus)")
with 7 segments.
Turning the channel off tore the session down, and the playlist was gone
within 3 s. With a wrong password MediaMTX refused the publisher and no
playlist appeared. Packets above MediaMTX's UDP limit (about 1450 bytes)
are dropped; WebRTC senders stay near 1200.

A broadcast whose sources change (the microphone arriving after the
screen, say) starts again under a new address; clients take the current
one from the listing.

**Not here yet:** a check with a real CDN and with browser players (HLS
of Opus in fMP4 needs a recent Safari or hls.js), and recording.
