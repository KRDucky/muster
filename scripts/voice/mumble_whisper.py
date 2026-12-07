"""Whisper switching on Mumble, measured like `voice_measure_routing`
(server/tests/http.rs; on LiveKit then, on mediasoup since Backend 13): a commander in Command whispers to Alpha
(Squad A) and releases back to Command, while Bravo (Squad B) must never
hear the whisper. Times are from the call that changes the whisper target
to the first audio from the commander at the listener.

Usage: python mumble_whisper.py [ROUNDS] [HOLD_SECONDS]

Needs a Mumble server on 127.0.0.1:64738 whose SuperUser password is
`measurepw` (`mumble-server -ini mumble.ini -supw measurepw`), and pymumble
1.6.1 (`pip install pymumble`). pymumble calls `ssl.wrap_socket`, removed in
Python 3.12: use Python 3.11 or older, or replace that call in
pymumble_py3/mumble.py with an `ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)`
whose verification is off (a local, self-signed test server)."""
import math, os, statistics, struct, sys, threading, time
import pymumble_py3 as pymumble
from pymumble_py3.constants import PYMUMBLE_CLBK_SOUNDRECEIVED

HOST, PORT = "127.0.0.1", 64738
ROUNDS = int(sys.argv[1]) if len(sys.argv) > 1 else 30
HOLD = float(sys.argv[2]) if len(sys.argv) > 2 else 0.3

def client(name, password=""):
    m = pymumble.Mumble(HOST, name, port=PORT, password=password, reconnect=False)
    m.set_receive_sound(True)
    m.start()
    m.is_ready()
    return m

# SuperUser makes the channels, once.
admin = client("SuperUser", "measurepw")
existing = {c["name"] for c in admin.channels.values()}
for name in ("Command", "Squad A", "Squad B"):
    if name not in existing:
        admin.channels.new_channel(0, name, temporary=False)
time.sleep(1)
commander = client("commander")
staff, alpha, bravo = client("staff"), client("alpha"), client("bravo")
time.sleep(1)
chan = {c["name"]: c for c in commander.channels.values()}
for who, where in ((commander, "Command"), (staff, "Command"), (alpha, "Squad A"), (bravo, "Squad B")):
    who.channels[chan[where]["channel_id"]].move_in()
time.sleep(1)

# Who heard the commander, and when.
heard = {"staff": [], "alpha": [], "bravo": []}
for name, who in (("staff", staff), ("alpha", alpha), ("bravo", bravo)):
    who.callbacks.set_callback(
        PYMUMBLE_CLBK_SOUNDRECEIVED,
        lambda user, chunk, name=name: heard[name].append(time.monotonic())
        if user["name"] == "commander" else None,
    )

# The commander talks all the time: 10 ms of a 440 Hz tone, every 10 ms.
running = True
def talk():
    frame = b"".join(struct.pack("<h", int(8000 * math.sin(2 * math.pi * 440 * i / 48000))) for i in range(480))
    while running:
        commander.sound_output.add_sound(frame)
        time.sleep(0.01)
threading.Thread(target=talk, daemon=True).start()
time.sleep(1)

alpha_session = next(u["session"] for u in commander.users.values() if u["name"] == "alpha")
def first_after(name, t):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        later = [x for x in heard[name] if x >= t]
        if later:
            return later[0]
        time.sleep(0.001)
    print(f"{name} never heard; heard counts:", {k: len(v) for k, v in heard.items()}, flush=True)
    os._exit(1)

press, release = [], []
for _ in range(ROUNDS):
    t0 = time.monotonic()
    commander.sound_output.set_whisper(alpha_session, channel=False)
    press.append((first_after("alpha", t0) - t0) * 1000)
    time.sleep(HOLD)
    t1 = time.monotonic()
    commander.sound_output.remove_whisper()
    release.append((first_after("staff", t1) - t1) * 1000)
    time.sleep(HOLD)
running = False

def report(name, xs):
    xs = sorted(xs)
    p = lambda q: xs[round((len(xs) - 1) * q)]
    print(f"{name}: n={len(xs)} p50={p(0.5):.0f} ms p95={p(0.95):.0f} ms max={xs[-1]:.0f} ms")
report("key down → whisper target receiving", press)
report("key up → own channel receiving again", release)
print("bravo heard the commander:", len(heard["bravo"]), "times")
sys.stdout.flush()
os._exit(0)
