# Running a Muster discovery indexer

A discovery indexer is a public directory of Muster servers. Server owners
submit their address, the indexer checks the server's public manifest
(`/.well-known/muster`) and lists it, and people search the list from the
Muster client (Discover → Indexers). The indexer only tells clients where a
server is: they then connect to that server directly. Indexers don't talk to
each other. Each one is independent, and clients can use several at once.

This directory runs one on a single small VPS: PostgreSQL, `muster-indexer`
and Caddy, which gets and renews the HTTPS certificate on its own. The
smallest droplet or Linode (1 vCPU, 1 GB RAM) is enough.

## 1. The machine

- A VPS with Docker and the Compose plugin. DigitalOcean's "Docker" image and
  Linode's "Docker" Marketplace app come with both; on plain Ubuntu or Debian,
  install them with `curl -fsSL https://get.docker.com | sh`.
- A DNS name for it, e.g. `index.example.org`: an `A` record (and `AAAA` for
  IPv6) pointing at the VPS. Set this up first, because Caddy asks Let's Encrypt
  for the certificate on its first start.
- Inbound TCP 22, 80 and 443 and UDP 443 open (the cloud firewall, and `ufw` if
  you use it). Outbound HTTPS must be allowed, because the indexer fetches the
  servers it lists.
- Nothing else sensitive on the machine or its private network. The indexer
  fetches addresses that strangers submit. It only connects to public
  addresses over HTTPS, so it can't be pointed at private services. Even so,
  don't run it next to things that trust their network (for example, don't
  reuse the VPS for a database).

## 2. Install

Copy this directory to the VPS. It's attached to each release as
`muster-indexer-deploy-<version>.tar.gz`, or you can copy it from the repository's
`deploy/indexer/`. Then:

```sh
cd muster-indexer
cp .env.example .env
nano .env                       # domain, e-mail, contact, a long Postgres password
docker compose up -d
docker compose ps               # all three "running"; indexer "healthy" after ~20 s
```

Check it from anywhere:

```sh
curl https://index.example.org/api/capabilities
# {"software":"muster-indexer","version":"…","apiVersions":["v1"],"features":["directory","directory.communities"],"contact":"mailto:…"}
```

If Caddy can't get a certificate, `docker compose logs caddy` says why. The
usual causes are DNS not pointing at the VPS yet, or port 80 being closed.

## 3. List a server

The server's owner turns on public listing first (Muster admin → Instance →
"Public listing", or `PUT /api/v1/admin/instance` with `publicListing: true`).
Their server must be reachable over HTTPS at a public address. A server whose
operator lists this indexer in `MUSTER_DISCOVERY_INDEXERS` submits itself (and
keeps its entry fresh); otherwise anyone can submit it:

```sh
curl -X POST https://index.example.org/api/v1/directory/instances \
  -H 'Content-Type: application/json' -d '{"url":"https://muster.example.org"}'
```

`201` means it's listed now. The indexer checks every entry again every 6
hours, hides entries it couldn't verify for 3 days, and deletes them after
30 days. A server leaves at once when its owner turns public listing off and
someone submits it again.

## 4. Use it from the client

In Muster, open Discover → Indexers, add `https://index.example.org`, and turn
it on. The Directory tab then lists every server it knows, and the
recruiting communities on them. Share the address with the people you want
to use it.

## Running it

```sh
docker compose logs -f indexer            # what it is doing
docker compose exec indexer muster-indexer block spam.example "reason"
docker compose exec indexer muster-indexer unblock spam.example
docker compose exec indexer muster-indexer blocked
docker compose exec indexer muster-indexer remove https://muster.example.org
```

Upgrade by setting `MUSTER_VERSION` in `.env` (or keep `latest`), then
`docker compose pull && docker compose up -d`. The indexer applies its own
database migrations at start.

Back up with
`docker compose exec -T postgres pg_dump -U muster_indexer muster_indexer > indexer.sql`.
The directory rebuilds itself from resubmissions anyway, so the only thing
you would really lose is your block list.
