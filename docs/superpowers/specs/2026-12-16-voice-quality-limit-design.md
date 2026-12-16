# Voice quality limit: design

Agreed with Ian on 2026-12-16 ("both with inherit default", then approach "B", then "existing communities start at today's level (push a release for testing) and then flesh it out server side and client side").

## Why

Ian asked to compare voice codecs and let the owner choose one. The comparison showed this setting isn't useful, so the request became a quality limit:

- Opus is the only codec browsers really support for voice, and it beats the alternatives at every bitrate.
- Speex is not in any browser's voice support.
- G.722, PCMU and PCMA sound worse at 64 kbps or more and have no loss recovery.

What an owner really controls is **how good voice sounds versus how much bandwidth it costs**. So owners set a voice quality limit for the community, and each voice or stream channel can override it. The limit protects the operator's bandwidth, so the server must enforce it, not just advise it.

## Today

- Muster negotiates Opus only, with in-band FEC (`server/src/media/mod.rs`, the router codec list).
- Members pick a quality preset in Preferences (`VOICE_PROFILES` in `app/src/services/media.ts`):

  | Preset | Bitrate | Channels |
  |---|---|---|
  | `low` | 24 kbps | mono |
  | `standard` | 64 kbps | mono |
  | `high` | 96 kbps | mono |
  | `broadcast` | 128 kbps | mono |
  | `studio` | 256 kbps | stereo |

  The dialog disables presets above `capabilities.limits.maxAudioKbps`.
- The server has no such limit. Live mode hard-codes `maxAudioKbps: 128` in `app/src/services/http/serverAccess.ts`, and `GET /api/capabilities` has no `limits`.
- The server already runs a periodic voice check for each community (`server/src/voice/rooms.rs` `check`, under `reconcile_bounded`).

## Goals

- **Community setting**, "Voice quality limit": one of the five presets. Changed by whoever may manage the community.
  - New communities default to `standard` (64 kbps mono).
  - **Existing communities start at today's level (Ian):** `broadcast` (128 kbps mono), the limit the app applies against a live server today. Nobody's voice gets worse on upgrade.
- **Channel setting** on voice and stream channels: "Use community setting" (the default, stored as null) or any preset. Changed by whoever may manage the channel.
- **Instance ceiling**, set by the server operator: `MUSTER_MAX_AUDIO_KBPS`, default 256, so every preset is allowed. It is reported as `limits.maxAudioKbps` in `GET /api/capabilities`.
- **Effective limit** of a channel = min(the channel's preset, or the community's when the channel inherits; the instance ceiling). Stereo is allowed only when the effective preset is `studio`.
- **Client:** on joining, the app learns the channel's effective limit. It sends at the member's chosen preset, or the highest preset within the limit if the chosen one is above it. Preferences keeps showing presets above the limit as disabled.
- **Enforcement (approach B):**
  1. **When a member starts talking:** the server refuses a microphone stream that declares a bitrate above the limit, declares none, or asks for stereo where it isn't allowed. The error code is `above_voice_limit`.
  2. **During the regular voice check:** the server reads each microphone stream's measured rate. A stream above the limit plus a tolerance, for about 10 seconds, is stopped, and the member is told why.
- **Lowering a limit while people talk:** members in that channel are told the new limit, and their apps switch down. Enforcement allows the same 10-second grace period, so nobody is cut off for being slow to adapt.

## Phases (Ian)

1. **Settings, then a test release.**
   - The migration (existing communities at `broadcast`), both settings in the API and the UI, and the instance ceiling.
   - The real limit in capabilities, with a channel's effective limit served to the app. The app's 128 kbps placeholder goes.
   - Preferences shows the real limit.
   - Then cut a release so Ian can test the settings.
   - **Addendum (Ian): a bandwidth test, as OBS's auto-configuration does.** The app measures the member's connection to the server and picks the best quality preset for it. The member can still pick another. Details are Claude's calls:
     - **The test.**
       - A new server endpoint takes a timed upload: the app sends data for about 5 seconds. Uploads matter because voice sending is upload-bound.
       - The server answers with the bytes it received and the time taken. A few small requests measure round-trip delay.
       - The endpoint is rate-limited per account, for example one test a minute, and caps each upload at a few MB, so it can't be used to soak the server's bandwidth.
     - **The pick.**
       - The best preset is the highest one whose bitrate is at most a quarter of the measured upload, leaving room for video, screen sharing and everything else on the connection.
       - A round-trip delay over about 300 ms drops one preset, because a lower bitrate is more forgiving on a poor link.
       - The pick is then capped by the channel's effective limit.
     - **When it runs.**
       - Once per server, the first time the member opens voice settings or joins voice on that server. The result is kept on the device, per server.
       - Preferences has a "Test connection" button, and shows the result: "Upload 12.4 Mbps · 38 ms · recommended: High quality".
     - **Auto or chosen.** The preset select gains an "Automatic (recommended: …)" option, which is the default. Picking a preset by hand turns automatic off. Choosing "Automatic" again turns it back on.
     - **Packet loss and jitter** can't be measured over HTTP. They join the test in phase 2, through the live voice connection, so the recommendation can account for lossy links.
2. **The full limit, server side and app side.**
   - Both server checks: refusal when a member starts talking, and measured enforcement with a cooldown.
   - Live notices when the limit changes.
   - The app's live voice send path, which joins with the limit, sends at the right preset and switches down. It derives the preset at join time from the join's `audio`: Automatic is `recommendProfile(that server's stored test, audio)`, a chosen preset is `allowedProfile(profile, audio)`. The stored `audio.profile` is only what Preferences last showed, for whichever community was active then (final review, finding 3). That path is part of the "full voice/audio" roadmap item, so phase 2 runs alongside it, and its own design follows from that brainstorm.

## Rules settled after the builder check (Claude's calls)

- **The limit follows the member's current channel.** It is re-read at every voice check. Before a member joins a channel (the 30-second join grace), the community's setting applies. Moving into a channel with a lower limit counts as a lowered limit, with the same grace.
- **Stereo is re-checked at every voice check.** After the grace period, a stereo stream in a channel that doesn't allow stereo is stopped, and the app restarts it in mono.
- **Cooldown:** after the server stops a microphone for going over the limit, it refuses a restart by that member for 30 seconds, with a message saying why. The official app never trips the limit, so honest members never see this.
- **Refusing a stream that declares no bitrate** starts in phase 2, together with the app's send path, so existing clients don't break in phase 1.

## Non-goals and anti-goals

- No codec choice in the UI. Opus only, and the UI never mentions codecs.
- Not limited by this setting: screen-share audio and OBS (WHIP) ingest audio. They are stream media with their own limits.
- No paywall. Every preset is open to everyone, within the limits.
- **Anti-goal:** an honest member cut off by a short burst or a rounding difference. The tolerance and the 10-second window exist for that.

## Approaches

- **A. Check only what the app says it will send.** Cheap, but a modified app could state a low quality and send more. Rejected: it doesn't protect the bandwidth.
- **B. A, plus measuring what's actually sent in the existing voice check (chosen by Ian).**
- **Codec picker (the original ask).** Every option besides Opus either sounds worse or doesn't work in browsers, so it was dropped.

## Calls left to the builder (marked as Claude's calls)

- **Storage:**
  - `communities.voice_quality` text, NOT NULL, default `'standard'`.
  - `channels.voice_quality` text, NULL meaning inherit.
  - Both have a CHECK limiting them to the five ids.
- **API:**
  - The existing community and channel update endpoints accept `voiceQuality`. On a channel, `null` means inherit.
  - Channel responses carry their own `voiceQuality`.
  - The voice join response carries the effective `audio: { maxKbps, stereo }`.
  - A change is pushed to the channel's members over the existing voice events.
- **Tolerance:** measured above `maxKbps × 1.25 + 8 kbps` in consecutive checks spanning ≥ 10 s. The exact numbers are tuned against the check's real interval.
- **Measurement placement:** runs inside the existing per-community check, keeping the rule that a media task never waits on a routing task.
- **Permissions:** the existing ones for managing the community and managing channels.
- **UI:** a select in community settings and one in voice/stream channel settings, following the existing settings rows. Ian decides looks from mockups if he wants to see them.
