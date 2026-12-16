# Muster on one VPS

This runs a Muster server on a single machine: PostgreSQL, the server itself (with the web client
and voice built in) and Caddy, which gets the HTTPS certificate. Members open
`https://<your domain>` in a browser, or connect with the desktop app.

## 1. The machine

- Debian 12 or Ubuntu 24.04, 2 GB of memory or more, Docker with the compose plugin
  (`curl -fsSL https://get.docker.com | sh`).
- A DNS **A record** for the server's name (for example `muster.example.org`) pointing at the
  machine's public IPv4 address. Caddy can't get a certificate until it resolves.
- Firewall: open SSH, web and voice, nothing else.

  ```sh
  ufw allow 22/tcp
  ufw allow 80/tcp
  ufw allow 443/tcp
  ufw allow 443/udp
  ufw allow 40000:40999/udp   # voice and video
  ufw enable
  ```

  If your provider has its own firewall (Linode Cloud Firewall, DigitalOcean Cloud Firewall), open
  the same ports there. Never open 8781: Muster listens on loopback and Caddy is the way in.

## 2. Install

Download the bundle attached to the release (`muster-vps-deploy-<version>.tar.gz`) and start it.
Publish the release on GitHub first (it starts as a draft, and a draft's files can't be
downloaded):

```sh
curl -fsSLO https://github.com/KRDucky/muster/releases/download/v0.2.0/muster-vps-deploy-0.2.0.tar.gz
tar xzf muster-vps-deploy-0.2.0.tar.gz && cd muster-vps
cp .env.example .env
nano .env                       # domain, e-mail, Postgres password, this machine's public IPv4
docker compose up -d
docker compose logs -f caddy    # wait for "certificate obtained successfully", then Ctrl-C
```

`https://<your domain>` now shows the sign-in page, and `https://<your domain>/health/ready`
answers `"status":"ready"`.

## 3. The first administrator

```sh
read -r -p "Administrator username: " u
read -r -s -p "Password (at least 15 characters): " p; echo
printf '%s\n%s\n' "$u" "$p" | docker compose exec -T muster muster-server create-admin
unset p
```

The username is 3–32 lowercase letters, digits or underscores. It works once: when an
administrator exists it refuses. Open `https://<your domain>/admin` (the server's admin
page) for registration and invites. It has its own sign-in: use the same administrator
username and password (signing in to the web client does not carry over).

## 4. Letting testers in

Registration starts **invite only**: nobody gets in without an invite, and an invite always
lets someone in. A community invite link (made in the web client) also makes them a member of
your community. On `/admin` → Registration you can change it:

- **Invite only**: send testers a community invite link, or create a server invite on `/admin`
  and send the code. They enter it when they create their account.
- **Open**: anyone who finds the address can make an account. Fine for a short test; switch back
  to invite only afterwards.
- **Application**: people ask to join and an administrator approves them.

## 5. Testers

- **Web:** open `https://<your domain>`, create an account (with the invite code if you were
  given one), sign in.
- **Windows (alpha):** download `Muster-<version>-alpha-windows-x64-setup.exe` from the release
  and run it. Windows warns about an unknown publisher because the alpha isn't signed: choose
  **More info → Run anyway**. The app starts with no server. Click **Communities** at the top
  left, then **Discover servers**, open the **Connect by address** tab, enter
  `https://<your domain>` and press **Check**. Then press **Connect and sign in**, and create an
  account or sign in.
- **Linux (alpha, x86_64):** download one of these from the release:
  - `Muster-<version>-alpha-linux-x86_64.AppImage` runs on any distribution: `chmod +x` it, then run it.
  - `Muster-<version>-alpha-linux-amd64.deb` installs on Debian and Ubuntu: `sudo apt install ./Muster-…deb`.
  - `Muster-<version>-alpha-linux-x86_64.rpm` installs on Fedora and openSUSE: `sudo dnf install ./Muster-…rpm`.
  Then connect the same way as on Windows. The app keeps your sign-in in the desktop keyring
  (GNOME Keyring or KWallet).

What works in this alpha: accounts, communities, channels and messages (send, edit, reply,
reactions, pins, search, unread counts, live updates). Other areas show "Not available on this
server yet".

## 6. Listing in an indexer (optional)

To appear in a discovery indexer, set `MUSTER_DISCOVERY_INDEXERS` in `.env` (for example
`https://index.servebeer.xyz`), run `docker compose up -d`, then tick **List this instance
publicly** on `/admin`. The server submits itself and keeps its entry fresh.

## Running it

- **Logs:** `docker compose logs -f muster`
- **Upgrade:** set `MUSTER_VERSION` in `.env` to the new release, then
  `docker compose pull && docker compose up -d`. Migrations run on start.
- **Backup:** `docker compose exec -T postgres pg_dump -U muster muster > muster.sql`, plus the
  `muster-data` volume (uploaded files).
- **Stop:** `docker compose down` (keeps the data). `down -v` deletes everything.
