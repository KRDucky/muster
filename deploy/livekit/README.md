# LiveKit for Muster

Muster's voice routing needs a LiveKit server built with
`0001-server-subscriptions-bypass-cansubscribe.patch`. **Stock LiveKit does not
work**: members connect, but nobody hears anyone.

## Why

Clients get tokens with `canSubscribe: false`, so they cannot choose what
they receive. Muster subscribes each listener to exactly what they may hear,
through RoomService `UpdateSubscriptions`. LiveKit's documentation says an
admin can do that "even if they do not have canSubscribe permission"
(livekit/livekit#215), but v1.9.11 drops those subscriptions. The patch
makes the server's subscriptions pass:

- a subscription added through RoomService (needs `roomAdmin`) does not need
  the participant's `canSubscribe`;
- a participant's own subscription requests still need it, so a client
  cannot subscribe itself to anything;
- unsubscribing clears the server's mark, so a client cannot take over a
  subscription Muster withdrew (for example when a whisper ends);
- revoking `canSubscribe` removes only the participant's own subscriptions.

It adds a test, `TestSubscribeByServer` in `pkg/rtc`. Verified against the
running server with LiveKit's Python SDK and Muster's own token grants: a
client cannot subscribe itself, Muster's subscription delivers audio, a
permission change does not interrupt it, Muster's unsubscribe stops it, and
the client cannot subscribe itself again afterwards.

## Build

```sh
docker build -t muster-livekit:v1.9.11 deploy/livekit
```

or from source:

```sh
git clone --depth 1 --branch v1.9.11 https://github.com/livekit/livekit.git
cd livekit
git apply /path/to/muster/deploy/livekit/0001-server-subscriptions-bypass-cansubscribe.patch
go build -o livekit-server ./cmd/server
```

Run it exactly as LiveKit's own image (`/livekit-server --config …`).

## Upgrading LiveKit

Re-apply the patch to the new tag, run `go test ./pkg/rtc/`, and run Muster's
`voice_measure_routing` against it (`docs/backend/MEDIA.md`). Drop the patch
once upstream LiveKit honours admin subscriptions on its own.
