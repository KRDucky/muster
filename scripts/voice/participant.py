#!/usr/bin/env python3
"""A voice participant holding a token Muster issued, for the real-LiveKit
tests (`voice_measure_routing` in server/tests/http.rs).

Connects to LiveKit with the token from `POST /api/v1/voice/connect`, so
the participant has exactly the grants a Muster client has (it may not
subscribe itself). Optionally publishes a 440 Hz tone as its microphone.

Prints one JSON object per line, flushed at once:

- `{"event": "connected", "at": …}`
- `{"event": "receiving", "speaker": …, "at": …}` at the first audio frame
  from a speaker after silence;
- `{"event": "silent", "speaker": …, "at": …}` once a speaker's frames
  have stopped for `GAP` seconds; `at` is the last frame's time.

Times are Unix seconds. Audio frames, not subscription events, are what
count: the client SDK does not report every subscription Muster removes.

Needs LiveKit's Python SDK: `pip install livekit` (in a virtualenv).

    participant.py --url ws://127.0.0.1:7880 --token "$TOKEN" [--tone]
"""

import argparse
import asyncio
import json
import math
import sys
import time

from livekit import rtc

# Silence that counts as "stopped receiving". Frames arrive every 10 ms.
GAP = 0.08


def emit(event, **fields):
    print(json.dumps({"event": event, **fields}), flush=True)


async def tone(source):
    frame = rtc.AudioFrame.create(48000, 1, 480)
    sample = 0
    while True:
        data = frame.data
        for n in range(480):
            data[n] = int(8000 * math.sin((sample + n) * 2 * math.pi * 440 / 48000))
        sample += 480
        await source.capture_frame(frame)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--url", required=True)
    parser.add_argument("--token", required=True)
    parser.add_argument("--tone", action="store_true", help="publish a tone")
    args = parser.parse_args()

    room = rtc.Room()
    last = {}
    receiving = set()

    async def listen(track, speaker):
        async for _ in rtc.AudioStream(track):
            now = time.time()
            last[speaker] = now
            if speaker not in receiving:
                receiving.add(speaker)
                emit("receiving", speaker=speaker, at=now)

    @room.on("track_subscribed")
    def subscribed(track, _publication, participant):
        if track.kind == rtc.TrackKind.KIND_AUDIO:
            asyncio.ensure_future(listen(track, participant.identity))

    await room.connect(args.url, args.token, rtc.RoomOptions(auto_subscribe=False))
    emit("connected", at=time.time())
    if args.tone:
        source = rtc.AudioSource(48000, 1)
        track = rtc.LocalAudioTrack.create_audio_track("microphone", source)
        options = rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_MICROPHONE)
        await room.local_participant.publish_track(track, options)
        asyncio.ensure_future(tone(source))
    while True:
        await asyncio.sleep(0.005)
        now = time.time()
        for speaker in list(receiving):
            if now - last[speaker] > GAP:
                receiving.discard(speaker)
                emit("silent", speaker=speaker, at=last[speaker])


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        sys.exit(0)
