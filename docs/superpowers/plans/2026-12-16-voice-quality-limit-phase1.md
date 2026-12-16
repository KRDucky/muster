# Voice quality limit, phase 1: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Owners set a voice quality limit for the community, and each voice or stream channel can override it, both capped by the operator's ceiling. The app shows the real limit, measures the member's connection, and recommends a preset automatically. Then a test release goes out.

**Architecture:**
- Presets are a fixed table, the same on server and app: `low` 24, `standard` 64, `high` 96, `broadcast` 128 (all mono) and `studio` 256 (stereo).
- `communities.voice_quality` (NOT NULL) and `channels.voice_quality` (NULL means inherit) store preset ids. The operator's ceiling is a config value, published in `/api/capabilities`.
- The effective limit is one pure function on each side.
- The bandwidth test is a pair of authenticated endpoints: a timed upload and a ping. The app's recommendation is a pure function.

**Tech Stack:** Rust/axum/sqlx/Postgres; React/TS, TanStack Query, zustand, Vitest.

**Spec:** docs/superpowers/specs/2026-12-16-voice-quality-limit-design.md (phase 1 and its addendum).

## Global Constraints

- **Preset ids and values (both sides):** `low` 24 mono, `standard` 64 mono, `high` 96 mono, `broadcast` 128 mono, `studio` 256 stereo. Copy them from `VOICE_PROFILES` (`app/src/services/media.ts`).
- **Defaults:** new communities `standard`. Existing communities `broadcast` (Ian: "existing communities start at today's level"). Channels: null, meaning "Use community setting".
- **The override** exists only on `voice` and `stream` channels. Any other type gets a 400 on `voiceQuality`.
- **Ceiling:** `MUSTER_MAX_AUDIO_KBPS`, default 256, valid 24 to 510. Published as `limits.maxAudioKbps`.
- **Effective limit:**
  - `kbps` = min(the channel's preset, or the community's when the channel inherits; the ceiling).
  - `stereo` = the preset is `studio` and the ceiling is at least 256.
- **Recommendation:**
  - Start from the highest preset with kbps ≤ upload_kbps / 4.
  - Drop one preset if the round trip is over 300 ms.
  - Never below `low`, and never above the effective limit. Stereo only if the limit allows it.
- **Phase 1 enforces nothing:** no refusal of microphones, no measuring.
- **UI copy** never mentions codecs or Opus by name, except the existing "48 kHz" line, which goes.
- **Rules from CLAUDE.md:**
  - Commits use `--no-gpg-sign` and end with the Co-Authored-By line.
  - Server DB tests run only against muster_voice_test (testdb.sh).
  - App gates: typecheck, vitest, build.

## Review Focus

1. **A ceiling between presets** (e.g. 160): the app shows "up to 160 kbps", recommends `broadcast`, and offers nothing above it. Never `studio` and never stereo.
2. **An old app's channel PUT without `voiceQuality`** keeps the channel's setting. It must not reset it to inherit.
3. **The bandwidth test on a slow link** (about 1 Mbps) finishes in about 5 seconds, not after a full upload. The test stops sending chunks once 5 s have passed.
4. **Switching back to "Automatic"** after a manual pick uses the stored test result for that server, with no re-test needed. A server never tested shows "Test connection" and still works with the default.
5. **A member of two communities on one server**, with different limits: Preferences shows the active community's limit, not the other one's.

---

### Task 1: Server: presets, migration, community setting

**Files:**
- Create: `server/migrations/0063_voice_quality.sql`, `server/src/voice/quality.rs`
- Modify: `server/src/voice/mod.rs` (`pub(crate) mod quality;`), `server/src/communities/mod.rs` (`Community`, `community_columns!`, `CommunityInput`, `update`)
- Test: `server/tests/http.rs` (`community_voice_quality`); unit tests in `quality.rs`

**Interfaces, produces:**
- `quality::Preset` enum with `pub(crate) fn parse(&str) -> Option<Preset>`, `id(self) -> &'static str`, `kbps(self) -> u32` and `stereo(self) -> bool`.
- `quality::PRESET_IDS: [&str; 5]`.
- `Community` JSON gains `voiceQuality: "standard"`, and the like.
- `PUT /communities/{id}` accepts an optional `voiceQuality`. Absent keeps the current value.

- [ ] **Write `community_voice_quality`** (http, DB):
  - A new community has `voiceQuality == "standard"`.
  - The owner's PUT `{name, tag, description, voiceQuality: "studio"}` returns and persists `"studio"`.
  - A PUT without `voiceQuality` keeps `"studio"`.
  - `voiceQuality: "ultra"` gives 400 `validation_failed`, with `fields.voiceQuality` set.
  - A member without `community.manage` gets 403.
  - Unit test `presets_match_the_app`: `parse("studio").kbps() == 256 && stereo()`, `parse("low").kbps() == 24`, and `parse("x").is_none()`.
- [ ] **Run:** `testdb.sh cargo test --test http community_voice_quality -- --ignored`. **Expected:** FAIL, because there is no `voiceQuality`.
- [ ] **Migration 0063:**
  - `ALTER TABLE communities ADD COLUMN voice_quality text NOT NULL DEFAULT 'broadcast' CHECK (voice_quality IN (…5 ids))`, then `ALTER … SET DEFAULT 'standard'`. Existing rows are written with `broadcast` and new rows get `standard`.
  - `ALTER TABLE channels ADD COLUMN voice_quality text CHECK (voice_quality IS NULL OR voice_quality IN (…))`.
  - The community code: `voice_quality` in `community_columns!` and `Community`, and `CommunityInput.voice_quality: Option<String>`, validated with `Preset::parse`. `update` uses `coalesce($5, voice_quality)` and records it in the existing audit entry.
- [ ] **Run** the test and the other community http tests (`--test http communit -- --ignored --test-threads=1`). **Expected:** PASS.
- [ ] **Commit.**

### Task 2: Server: channel override, ceiling, effective limit, capabilities, join

**Files:**
- Modify:
  - `server/src/config.rs`: `max_audio_kbps: u32` from `MUSTER_MAX_AUDIO_KBPS`, default 256. Out of the 24–510 range fails startup with a clear error.
  - `AppState` gets the ceiling.
  - `server/src/capabilities.rs`: `limits: { maxAudioKbps }`.
  - `server/src/communities/channels.rs`: `Channel.voice_quality: Option<String>` in `channel_columns!`. `ChannelDetails.voice_quality` uses `crate::api::double_option`: absent keeps, null inherits.
  - `server/src/voice/quality.rs`: `effective`.
  - `server/src/voice/states.rs`: the join response gains `audio`.
- Test: `server/tests/http.rs` (`channel_voice_quality`, `capabilities_publish_the_audio_ceiling`); the voice join test that covers joining, wherever the existing voice-enabled harness test lives; unit tests in `quality.rs`.

**Interfaces, produces:**
- `quality::Limit { kbps: u32, stereo: bool }`, serialized `{ maxKbps, stereo }`.
- `quality::effective(community: Preset, channel: Option<Preset>, ceiling_kbps: u32) -> Limit`.
- The channel JSON carries `voiceQuality: string | null`.
- Capabilities carries `limits.maxAudioKbps`.
- The join response (`VoiceState`) carries `audio: { maxKbps, stereo }`, filled in only by `join`. Elsewhere it is skipped: `#[sqlx(skip)]` and `skip_serializing_if = "Option::is_none"`.

- [ ] **Write the tests:**
  - Unit test `effective_limit`:
    - `(Broadcast, None, 256)` → `{128, false}`
    - `(Studio, None, 256)` → `{256, true}`
    - `(Studio, None, 160)` → `{160, false}`
    - `(Standard, Some(Studio), 256)` → `{256, true}`
    - `(Studio, Some(Low), 256)` → `{24, false}`
  - `channel_voice_quality`:
    - A PUT on a voice channel with `voiceQuality: "low"` returns `"low"`.
    - A PUT without the field keeps `"low"`.
    - A PUT with `null` returns null.
    - On a text channel, `"low"` gives 400 with `fields.voiceQuality`.
    - A new stream channel has null.
  - `capabilities_publish_the_audio_ceiling`: `limits.maxAudioKbps == 256` with the default config.
  - In the voice join test: the join response has `audio == {maxKbps: 64, stereo: false}` for a new community.
- [ ] **Run them.** **Expected:** FAIL.
- [ ] **Implement:**
  - `join_channel` reads the community's and channel's presets in its existing transaction, or with one query, and sets `audio`.
  - The ceiling comes from `AppState`.
- [ ] **Run** the new tests, plus `--test http channel` and the voice tests. **Expected:** PASS. Clippy `-D warnings` clean.
- [ ] **Commit.**

### Task 3: Server: bandwidth test endpoints

**Files:**
- Create: `server/src/voice/bandwidth.rs`
- Modify: the voice routes (`server/src/voice/states.rs` router, or the voice module's router)
- Test: `server/tests/http.rs` (`bandwidth_test`)

**Interfaces, produces:**
- `POST /api/v1/voice/bandwidth-test` takes a raw body of at most 256 KiB (`DefaultBodyLimit`) and returns `{ bytes: number, micros: number }`.
  - `micros` is the time the server spent receiving the body: read it as a stream, timing from the first chunk to the end.
  - The limit is 40 per user per 60 s, via `Limiter`. Over it: 429 `rate_limited`.
- `GET /api/v1/voice/bandwidth-test` returns 204. The limit is 60 per user per 60 s.
- Both need a session (401 without one). Neither needs the media engine.

- [ ] **Write `bandwidth_test`:**
  - POST 100 000 bytes → 200, `bytes == 100000`, `micros >= 0`.
  - POST 300 000 bytes → 413.
  - GET → 204.
  - Without a session → 401.
  - The 41st POST within a minute → 429 `rate_limited`.
- [ ] **Run.** **Expected:** FAIL (404).
- [ ] **Implement, then run. Expected:** PASS.
- [ ] **Commit.**

### Task 4: App: data, services, mocks, pure rules

**Files:**
- Create: `app/src/lib/voiceQuality.ts` and `app/src/lib/voiceQuality.test.ts`
- Modify:
  - `app/src/types/models.ts`: `Community.voiceQuality: VoiceProfileId`; `Channel.voiceQuality?: VoiceProfileId | null`.
  - `app/src/services/types.ts`:
    - `ChannelPatch.voiceQuality?: VoiceProfileId | null`
    - `CommunityService.setVoiceQuality(communityId: Id, preset: VoiceProfileId): Promise<Community>`
    - `ServerConnectionService.testConnection(serverId: Id): Promise<ConnectionTest>`
    - `ConnectionTest = { uploadKbps: number; rttMs: number; testedAt: string }`
  - `app/src/services/http/communities.ts`:
    - The community and channel mapping. A missing `voiceQuality` maps to `broadcast` for communities and to null for channels.
    - `updateChannel` sends `voiceQuality` only when the patch has it. The server keeps the value when it is absent.
    - `setVoiceQuality` GETs the community, then PUTs `{name, tag, description, voiceQuality}`.
  - `app/src/services/http/serverAccess.ts`:
    - `limits.maxAudioKbps` comes from `doc.limits?.maxAudioKbps ?? 128`.
    - `testConnection` measures:
      1. Three GET pings. The RTT is the median.
      2. Then 64 KiB POST chunks, sent one after another, until 5 s have passed or 64 chunks are sent.
      3. `uploadKbps` = sum of bytes × 8 / sum of the server's `micros` × 1000.
  - `app/src/types/capabilities.ts`: `InstanceCapabilities.limits?: { maxAudioKbps: number }`.
  - The mocks (`app/src/mocks/mockServices.ts` and data):
    - Communities default to `broadcast`.
    - The mock `testConnection` returns `{ uploadKbps: 20000, rttMs: 40 }`.
- Test: `voiceQuality.test.ts`; the relevant `services/http/*.test.ts` (communities, serverAccess); `app/src/mocks/mockCommunities.test.ts`.

**Interfaces, produces:**
- `effectiveLimit(community: VoiceProfileId, channel: VoiceProfileId | null | undefined, ceilingKbps: number): { kbps: number; stereo: boolean }`
- `recommendProfile(test: { uploadKbps: number; rttMs: number }, limit: { kbps: number; stereo: boolean }): VoiceProfileId`
- `allowedProfile(profile: VoiceProfileId, limit): VoiceProfileId`: the profile itself, or the highest allowed preset if it is above the limit.

- [ ] **Write the tests:**
  - `effectiveLimit` gets the same five cases as Task 2's unit test.
  - `recommendProfile`:
    - `{20000, 40}` with `{256, true}` → `studio`
    - `{400, 40}` with `{256, true}` → `high` (100 kbps budget)
    - `{400, 350}` with `{256, true}` → `standard` (one lower for delay)
    - `{50, 40}` → `low`
    - `{20000, 40}` with `{160, false}` → `broadcast`
    - `{20000, 40}` with `{256, false}` → `broadcast`
  - `allowedProfile('studio', {128, false}) === 'broadcast'`.
  - In the http tests:
    - A capabilities document with `limits.maxAudioKbps: 96` maps to 96. Without `limits`, it maps to 128.
    - The channel PUT body has no `voiceQuality` key when the patch lacks it.
    - `setVoiceQuality` sends name, tag, description and voiceQuality.
    - `testConnection` against a fake API, with fixed `micros`, computes the expected kbps and the median RTT.
- [ ] **Run** `npx vitest run src/lib/voiceQuality.test.ts src/services/http src/mocks`. **Expected:** FAIL.
- [ ] **Implement.** Fix every fixture the typecheck flags. **Run** typecheck and vitest. **Expected:** PASS.
- [ ] **Commit.**

### Task 5: App UI: community and channel settings, Preferences

**Files:**
- Modify:
  - `app/src/features/administration/AdministrationPanel.tsx`: a "Voice" `Section` on the Community tab, after Icon.
  - `app/src/features/communities/StructureDialogs.tsx` (`ChannelSettingsDialog`): voice and stream channels only.
  - `app/src/features/settings/PreferencesDialog.tsx`: the voice tab.
  - `app/src/stores/settingsStore.ts`: `audio.auto: boolean`, default true, and `connectionTests: Record<serverId, ConnectionTest>`, persisted. Keep existing persisted settings valid: a missing `auto` means true.
- Test: `AdministrationPanel.test.tsx`, `DocumentChannelView`-style dialog test for channel settings (the existing StructureDialogs test file), `PreferencesDialog` test (create one beside it if none exists).

**Interfaces, consumes:** Task 4's services and `voiceQuality.ts` functions.

**UI, following the existing `Setting`/`Section` rows; no new components:**

- **Community tab, Voice section:**
  - Select **"Voice quality limit"**, with options like "Standard · 64 kbps mono", one per preset.
  - Presets above the server ceiling are disabled, with "(above this server's ceiling)".
  - Note: "Members can pick any quality up to this. Voice and stream channels can set their own."
  - Only members with `community.manage` can change it. Others see the value read-only.
- **Channel settings (voice and stream only):**
  - Select **"Voice quality limit"**. The first option is "Use community setting (Standard · 64 kbps)"; then the presets.
  - It saves with the dialog's existing Save, sending `voiceQuality` only if changed.
- **Preferences → Voice:**
  - The select's first option is **"Automatic (recommended: High quality)"**. Then the presets. Ones above the active community's effective limit (community preset with ceiling, no channel) are disabled, with "(above limit)".
  - Help line: "This community allows up to {kbps} kbps{stereo ? ' stereo' : ''}. Every quality is free."
  - Below: **"Test connection"** button and the result: "Upload 12.4 Mbps · 38 ms · recommended: High quality", or "Not tested yet".
  - Picking a preset sets `auto: false`. Picking Automatic sets `auto: true`.
  - On first opening the voice tab for a server with no stored test, the test runs once on its own.
  - While a test runs, the button shows "Testing…" and is disabled.
  - A failed test shows "Couldn't test the connection: {problem}", and the previous result stays.

- [ ] **Write the tests:**
  - **Community tab:**
    - A manager changes the limit to Studio, and `setVoiceQuality(community, 'studio')` is called.
    - A non-manager sees a disabled select.
    - With a 160 ceiling, Studio is disabled.
  - **Channel settings:**
    - A voice channel shows the select with "Use community setting (…)".
    - Choosing Low and saving sends `{…, voiceQuality: 'low'}`.
    - A text channel shows no select.
  - **Preferences:**
    - With no stored test, opening the voice tab calls `testConnection` once, then shows "recommended: Studio stereo" (mock 20000/40, limit 256 stereo).
    - Picking "Standard" sets `auto` to false. Picking Automatic sets it back.
    - With a stored test, `testConnection` isn't called on open.
    - A failing `testConnection` shows the error and keeps the old result.
  - **Run.** **Expected:** FAIL.
- [ ] **Implement, then run the app gates** (typecheck, vitest, build). **Expected:** PASS.
- [ ] **Commit.**

### Task 6: Final checks, review, PR, merge, test release

- [ ] **Server:** the full suite with `--include-ignored --test-threads=1`, and clippy `-D warnings`. **App:** typecheck, vitest, build.
- [ ] **Postgres review (Postgres skill):**
  - Run 0063 in a rolled-back transaction on the dev DB, and check that existing rows read `broadcast` and a new insert reads `standard`.
  - Confirm `join_channel`'s preset read uses primary keys.
- [ ] **Docs:** add `MUSTER_MAX_AUDIO_KBPS` wherever the server's other `MUSTER_*` variables are documented (README or docs). Change the spec's ceiling line if the name differs.
- [ ] **Review and PR:** a fresh Opus review of the branch, one fix pass, then the PR. Merge when Graphify leaves only minor quibbles.
- [ ] **Test release** (Ian asked for it): tag the merge commit `v0.3.1` and push the tag, which triggers `.github/workflows/release.yml`. Copy the release-notes style of `v0.3.0` (`gh release view v0.3.0`). Confirm the workflow finished and the release is published.
