# Deploying the Muster server: TLS and reverse proxies

The Muster server speaks plain HTTP. In production, put it behind a reverse
proxy that terminates TLS, and tell Muster which proxy to believe about client
addresses. Without that, every request appears to come from the proxy: rate
limits treat all users as one client, and session device lists show the
proxy's address.

## Checklist

1. **Bind Muster to loopback or a private network**, never a public interface:
   `MUSTER_BIND=127.0.0.1:8781` (the default).
2. **Terminate TLS at the proxy** with a certificate from a public CA (Caddy
   does this automatically; with nginx use certbot or similar). Redirect HTTP to
   HTTPS. Session tokens are bearer tokens: anyone who sees one can use it, so
   never serve Muster over plain HTTP outside localhost.
3. **Set `MUSTER_TRUSTED_PROXIES`** to the proxy's address as Muster sees it:
   `127.0.0.1,::1` when the proxy runs on the same host, or the container
   network's range (for example `172.18.0.0/16`) when both run in Docker. List
   addresses or CIDR ranges, comma-separated. Muster refuses `0.0.0.0/0` and
   `::/0`.
4. **Have the proxy set `X-Forwarded-For`.** Muster reads it right to left and
   takes the first address that is not a trusted proxy. Entries a client puts
   in the header itself are never used, so appending is safe.
5. **Send HSTS** (`Strict-Transport-Security`) once HTTPS works.
6. **Allow WebSocket upgrades** on `/api/`. Realtime events (Backend 05) use
   `GET /api/v1/realtime`. The server pings every 30 seconds, so any proxy
   idle timeout of a minute or more keeps connections open.
7. **Set `MUSTER_PUBLIC_URL`** to the address clients use, as an origin:
   `https://muster.example.org` (no path). Sign-in requests name it so they
   cannot be relayed to another server. Without it there is no key sign-in
   (the desktop client's usual way to join) and Steam cannot be turned on. `http://` is accepted only for loopback addresses, for
   development. The server makes outbound HTTPS requests to
   `steamcommunity.com` when Steam sign-in is on.
8. **Discord template import** fetches templates from `discord.com` when an
   administrator gives a `discord.new` link. Set
   `MUSTER_DISCORD_TEMPLATES=off` to stop the server contacting Discord;
   administrators can still paste a template's JSON.
9. **Requests to addresses others choose** (Discord templates, outgoing
   webhooks and the discovery indexers in `MUSTER_DISCOVERY_INDEXERS`, see
   "Listing in a discovery indexer") reach only `https://` addresses on the public internet: private,
   loopback and other reserved addresses are refused, and redirects are not
   followed. `MUSTER_OUTBOUND_ALLOW_LOCAL=true` lifts this for development,
   for example to try a template mirror or webhook receiver on your own
   machine. **Development only**: it lets members make the server request
   internal services.
10. **Voice and video** are optional; Muster carries them itself, with
   mediasoup run in-process (`MEDIA.md` §9). Set `MUSTER_MEDIA_LISTEN_IP` to
   the address RTC sockets bind (for example the host's public address, or
   `0.0.0.0` together with `MUSTER_MEDIA_ANNOUNCED_ADDRESS`, the address or
   host name clients reach, behind NAT or in a container). Open the UDP
   port range `MUSTER_MEDIA_RTC_PORTS` (default `40000-40999`; from port
   1024 up) to clients; in a container, publish the same range
   (`40000-40999:40000-40999/udp`). `MUSTER_MEDIA_WORKERS` (default 1, at
   most 64) sets how many worker threads carry media; one per spare core
   is the most that helps. **Large audiences:** one worker carries about
   800 viewers of a 2.5 Mbit/s stream, and four carry 1600 (`MEDIA.md`
   §16). A community spreads over workers once it has more than
   `MUSTER_MEDIA_ROUTER_PEERS` members in voice (default 200), so raise
   `MUSTER_MEDIA_WORKERS` to serve more. Every member in voice holds one
   or two UDP ports, so widen `MUSTER_MEDIA_RTC_PORTS` to at least twice
   the members you expect, and raise the container's open-file limit to
   match (the compose file sets 65536). `/health/ready` reports `media` without failing
   readiness. If a media worker dies the server stops (giving open requests up
   to 5 seconds, even if it was already stopping) and exits with status 1, so its
   restart policy (`restart: unless-stopped`, systemd `Restart=on-failure`)
   brings voice back. `MUSTER_MEDIA_OBS_INGEST=true` (default `false`) lets
   members stream from OBS over WHIP as their screen share (`MEDIA.md`
   §12); each stream costs what a screen share from the app does.
   **Private calls** in direct conversations go peer to peer and need no
   media engine; `MUSTER_STUN_URLS` (comma-separated `stun:` addresses)
   helps clients find their public address, and a TURN relay carries calls
   that cannot connect directly (strict NATs, firewalls; `MEDIA.md` §14).
   Run coturn with `use-auth-secret` and `static-auth-secret=<secret>`, and
   set `MUSTER_TURN_URLS` (comma-separated `turn:`/`turns:` addresses, for
   example `turn:turn.example.org:3478?transport=udp,turns:turn.example.org:5349`)
   and `MUSTER_TURN_SECRET` (the same secret, at least 16 characters);
   Muster then gives each caller a credential valid 12 hours. Accounts are
   relay-only by default, hiding their address from the other caller, so
   with TURN set most call traffic goes through your relay: size its
   bandwidth for it. **Keep the
   relay off your private networks**: in coturn, `no-multicast-peers` and
   `denied-peer-ip` for loopback and private ranges (`127.0.0.0/8`,
   `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7` and so on),
   or a caller could reach internal services through it.
   **Voice quality**: community owners pick a limit from 24 to 256 kbps.
   To cap every community on your server lower (bandwidth costs), set
   `MUSTER_MAX_AUDIO_KBPS` (24 to 510, default 256); presets above it can't
   be chosen.
   **External streams** in stream channels embed only the platforms'
   players (Twitch, YouTube without cookies, Kick). To allow your own
   Owncast, set `MUSTER_EMBED_ORIGINS` to its `https://` origin
   (comma-separated for several, scheme, host and port only). Removing an
   origin hides its streams at once.
   **HLS broadcasts** (optional) reach audiences beyond one machine:
   stream channels set to broadcast hand their live members to a MediaMTX
   you run, which serves HLS. Edit `deploy/mediamtx.yml` (set the
   publishing password), start it (`docker compose --profile hls up -d`,
   or MediaMTX 1.22 on the host with that file), and set
   `MUSTER_HLS_RTSP_URL=rtsp://muster:PASSWORD@127.0.0.1:8554` and
   `MUSTER_HLS_PUBLIC_URL` to the `https://` address viewers reach
   MediaMTX's HLS (`127.0.0.1:8888`) at, through your TLS proxy or a CDN.
   RTSP carries the password and the media unencrypted, so MediaMTX must be
   on the same machine or a private network: Muster refuses to start with a
   password to a public address, and refuses to send it to a name that leads
   to one. A broadcast's HLS address is unguessable and shown only to those
   who can view the channel, but it is a link: anyone it is passed to can
   watch until the broadcast ends (a new broadcast gets a new address). That
   keeps it cacheable by a CDN.
   MediaMTX repackages and never re-encodes, so it costs little; broadcast
   video must be H.264. Each broadcast's address is unguessable rather
   than signed: anyone given it can watch until the broadcast ends.
   Building the server compiles mediasoup's C++ worker: the
   build needs a C++ compiler and `python3` with `pip` (it fetches meson
   and ninja). No separate media server, keys or webhooks are needed.
   (Before Backend 13, voice needed a LiveKit server and the
   `MUSTER_LIVEKIT_*` settings; they are no longer read.)
   **The web client**: the image includes it and serves it
   (`MUSTER_WEB_ROOT=/usr/share/muster/web`; set it empty to serve only the
   API). For bare metal, build `app/` (`npm ci && npm run build` with
   `VITE_API_MODE=http`) and set `MUSTER_WEB_ROOT` to its `dist/`.
   Muster then serves the client on every path the API does not use, on
   the same origin as the API, so the proxy above needs no extra route and
   browsers no CORS. Paths without a file extension get `index.html`
   (client routes); `/assets/` (hashed names) are cached for a year and
   everything else revalidated, so a new build shows on the next load. The
   page carries a Content Security Policy: scripts from Muster only,
   players from the embed allowlist above. Muster refuses to start if the
   directory has no `index.html`.

Check the result after signing in: `GET /api/v1/auth/sessions` should show your
real public address as `ipAddress`, not the proxy's.

## Installing a release

Each release (`v*` tag) publishes:

- the server image `ghcr.io/krducky/muster-server`, for amd64 and arm64,
  tagged with the version (`1.2.0`), the minor version (`1.2`) and
  `latest` (pre-releases get only their own tag);
- bare-metal tarballs `muster-<version>-linux-x86_64.tar.gz` and
  `-linux-aarch64.tar.gz`, each with a `.sha256`, on the GitHub release.

Both carry `muster-server` and `muster-indexer` from the same build. Voice
and video come with them: the mediasoup worker runs inside the server
process, so there is no separate media server, keys or webhooks.

### Docker Compose

`deploy/compose.yml` runs PostgreSQL and the Muster image.

```sh
cp deploy/.env.example deploy/.env      # set the password, URL and media address
docker compose -f deploy/compose.yml up -d
read -r -p "Administrator username: " u; read -r -s -p "Password: " p; echo
printf '%s\n%s\n' "$u" "$p" | docker compose -f deploy/compose.yml exec -T muster muster-server create-admin
unset p
```

- Set `MUSTER_VERSION` in `deploy/.env` to pin a release; it defaults to
  `latest`. Upgrade with `docker compose -f deploy/compose.yml pull` and
  `up -d`; migrations run when the server starts.
- The Muster container uses the **host network**. Media takes one UDP port
  per transport from `MUSTER_MEDIA_RTC_PORTS` (default `40000-40999`), and
  publishing a range that size through Docker's port proxy costs a process
  per port. Open that UDP range in the host firewall.
- Muster listens on `127.0.0.1:8781`; put the TLS proxy on the same host
  (Caddy or nginx below). `MUSTER_TRUSTED_PROXIES` defaults to loopback.
- Set `MUSTER_MEDIA_ANNOUNCED_ADDRESS` to the public address or host name
  clients reach. Set `MUSTER_MEDIA_LISTEN_IP=` (empty) to turn voice off.
- PostgreSQL is published on `127.0.0.1:5432` only, for the server.
- Files and uploads live in the `muster-data` volume
  (`/var/lib/muster/media`); the database in `postgres-data`.
- To run your own build: `docker buildx build --load --build-context app=app -t ghcr.io/krducky/muster-server:local server`
  and `MUSTER_VERSION=local`.

### Bare metal (Linux with systemd)

**Supported:** Debian 12 and 13, Ubuntu 24.04, 26.04 and 26.10, and
Fedora 44 and 45, on x86_64 and aarch64. Every release is tested on each
of them (`deploy/test/install-matrix.sh`: install, start under systemd,
sign in, upgrade). Other distributions with systemd and glibc 2.36 or newer
will usually work but are not tested. You provide PostgreSQL (16 or newer) with a database
and user for Muster, and a TLS proxy.

```sh
sha256sum -c muster-1.2.0-linux-x86_64.tar.gz.sha256
tar xzf muster-1.2.0-linux-x86_64.tar.gz
cd muster-1.2.0-linux-x86_64
sudo ./install.sh
sudoedit /etc/muster/muster.env          # database, public URL, media address
sudo systemctl enable --now muster
sudo -u muster sh -c 'set -a; . /etc/muster/muster.env; exec muster-server create-admin'
```

`install.sh` installs both binaries to `/usr/local/bin`, the service to
`/etc/systemd/system/muster.service` (running as the `muster` system user,
sandboxed to write only `/var/lib/muster`), and `/etc/muster/muster.env`
from `muster.env.example` the first time only. Running it again from a
newer tarball upgrades the binaries and restarts a running service; your
settings and data are kept. Open UDP `MUSTER_MEDIA_RTC_PORTS` in the
firewall. The discovery indexer (`muster-indexer`) is installed but not
run; it is needed only by whoever operates a public directory
(`INTERCONNECT.md`).

## Caddy

```caddyfile
muster.example.org {
    header Strict-Transport-Security "max-age=31536000; includeSubDomains"
    reverse_proxy 127.0.0.1:8781
}
```

Caddy obtains and renews the certificate itself, proxies WebSocket upgrades,
and sets `X-Forwarded-For`. Use `MUSTER_TRUSTED_PROXIES=127.0.0.1,::1`.

## nginx

```nginx
server {
    listen 443 ssl;
    listen [::]:443 ssl;
    http2 on;
    server_name muster.example.org;

    ssl_certificate     /etc/letsencrypt/live/muster.example.org/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/muster.example.org/privkey.pem;
    add_header Strict-Transport-Security "max-age=31536000; includeSubDomains" always;

    location / {
        proxy_pass http://127.0.0.1:8781;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;

        # WebSocket upgrades for realtime events.
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_read_timeout 1h;
    }
}

server {
    listen 80;
    listen [::]:80;
    server_name muster.example.org;
    return 301 https://$host$request_uri;
}
```

`$connection_upgrade` needs this once in the `http` block:

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}
```

## Chained proxies

With several proxies (for example a CDN in front of nginx), list every one of
them in `MUSTER_TRUSTED_PROXIES`: Muster walks back through trusted hops until
it finds the first untrusted address. If the CDN publishes its ranges, trust
only those ranges, never "everything".

## Rate limits

These limits are in memory and reset when the server restarts.

| Limit | Applies to | Value |
| --- | --- | --- |
| Credential attempts per client | login and password change | 10 per minute per IPv4 address or IPv6 /64 |
| Failed credential checks per account | login, password change and two-factor codes, from any client | 20 per 15 minutes, then the account's sign-in is paused until the window ends |
| Concurrent password hashing | the whole server | 4; excess requests get `503 unavailable` |
| Tracked clients and accounts | each limit | 100,000 per window; new keys are refused while full |

There is deliberately no instance-wide login limit, so one attacker cannot
lock out every user. The per-account limit can be used to delay one person's
sign-in for at most 15 minutes. That is the accepted trade-off against
unlimited password guessing. Accounts with two-factor authentication are
protected even if their password is guessed.

## Backups

The database holds TOTP secrets in plain form (see `docs/backend/API.md`), so
treat PostgreSQL dumps as secrets: encrypt them and restrict who can read them.

The dump also holds the instance's identity (`instance_identity`, published as
`instanceId`). Restoring it keeps the same identity, which is what you want when
moving or recovering an instance. Do not restore one dump onto a second
instance that will run at the same time: both would claim the same identity.

When Interconnect is on, the dump also holds the instance's private signing key
(`instance_keys`). If a dump leaks, rotate the key as compromised
(`POST /api/v1/admin/interconnect/keys/rotate` with `{ "compromised": true }`)
and ask your peers to approve the instance again.

## One VPS with HTTPS

`deploy/vps/` (attached to each release as `muster-vps-deploy-<version>.tar.gz`)
runs PostgreSQL, Muster (with the web client and voice) and Caddy with
automatic HTTPS on one machine; its README covers the firewall, the first
administrator, letting testers in and upgrades.

## Listing in a discovery indexer

Set `MUSTER_DISCOVERY_INDEXERS` to the indexers this server should appear in,
as comma-separated `https://` origins (`https://index.servebeer.xyz`). It needs
`MUSTER_PUBLIC_URL`, the address it submits; without it the server logs a
warning and announces nothing. Empty (the default) means the server never
contacts an indexer.

While an administrator has **public listing** on, the server submits itself to
each indexer 30 seconds after it starts and again every 24 hours, so an entry
that expired while the server was down comes back. Turning public listing on
or off submits at once: off makes the indexer remove the entry immediately
instead of after its 3-day expiry. A submission that fails is retried after an
hour. Results are logged (`muster_server::announce`); nothing else is stored.
These requests follow the same rules as item 9 of the setup above: `https://`,
public addresses, no redirects.

## Running a discovery indexer

**On a VPS:** `deploy/indexer/` (attached to each release as
`muster-indexer-deploy-<version>.tar.gz`) runs PostgreSQL, the indexer and
Caddy with automatic HTTPS on one small machine; its README walks through it.
The rest of this section is for running it some other way.

`muster-indexer` is optional and independent of any instance. Build it with the
server (`cargo build --release` produces both binaries) and give it its **own**
PostgreSQL database; it refuses to run without `MUSTER_INDEXER_DATABASE_URL`
and applies its own migrations at start.

| Variable | Default | Meaning |
| --- | --- | --- |
| `MUSTER_INDEXER_DATABASE_URL` | required | The indexer's database. Never an instance's database. |
| `MUSTER_INDEXER_BIND` | `127.0.0.1:8790` | Listen address. Put it behind a TLS proxy as above. |
| `MUSTER_TRUSTED_PROXIES` | none | As for the server; used for the submission rate limit. |
| `MUSTER_INDEXER_CONTACT` | none | Where to send abuse reports (URL or `mailto:`), shown in `/api/capabilities`. |
| `MUSTER_INDEXER_ALLOW_LOCAL` | `false` | Accept `http://` and private addresses. **Development only**: it lets anyone make the indexer request internal services. |

The indexer fetches addresses that strangers submit, so it only ever connects
to public IP addresses over HTTPS, follows no redirects, ignores proxy
environment variables, times out after 10 seconds and reads at most 256 KiB.
Still run it where it cannot reach anything sensitive by other routes (no
cloud metadata credentials, no internal-only DNS names), and allow it outbound
HTTPS.

Abuse handling is by command, run with the same environment:

```sh
muster-indexer block spam.example "reason"   # removes spam.example and its subdomains, refuses them
muster-indexer unblock spam.example
muster-indexer blocked                       # lists blocks
muster-indexer remove https://muster.example.org   # unlists once; it may be resubmitted
```


## Modified versions

Muster is AGPL-3.0-or-later. Running an unmodified release needs nothing from
you. If you change the code and let other people use that server, section 13 of
the licence requires you to offer them your version's complete source, at no
charge:

1. Publish your source, including build and deployment changes, at an address
   your users can open (a public fork, or a downloadable archive).
2. Set `MUSTER_SOURCE_URL` to it, ideally to the exact tag or commit you run,
   for `muster-server` and for `muster-indexer` if you run one.

The clients' account menu, the admin dashboard, `/source` and
`/api/capabilities` then point there. Unset, they point to the official
repository, which is right only for unmodified releases. Changing settings
or your community's content does not modify Muster. If you
distribute your version, `TRADEMARKS.md` covers what to call it.
