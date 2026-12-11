# Server announces itself to discovery indexers — design (short)

## Intent

Ian runs an indexer at `https://index.servebeer.xyz` and wants Muster servers to use it without anyone
submitting addresses by hand. A server whose owner turned on public listing should appear in the
indexers its operator names, and leave them when listing is turned off.

## Approaches (Ian picked A, 2026-12-11)

- **A. The server submits itself** to indexers named in its configuration. Automatic; a server-side
  change; reverses API.md's "Instances never call it".
- B. A "Submit to indexer" field on the admin page, sent from the admin's browser. No server calls,
  but by hand, and the entry ages out after 30 days unless someone resubmits it.
- C. Ship the indexer as the client's default. Doesn't list any server; reverses "none built in".

## Design

- **Setting:** `MUSTER_DISCOVERY_INDEXERS`, a comma-separated list of `https://` origins (same rules
  as `MUSTER_PUBLIC_URL`: scheme, host, optional port, nothing else). Empty (the default) means the
  server never calls an indexer, as today. If it's set while `MUSTER_PUBLIC_URL` isn't, the server
  logs a warning at startup and announces nothing (it doesn't know its own address).
- **What it sends:** `POST <indexer>/api/v1/directory/instances` `{ "url": <MUSTER_PUBLIC_URL> }`,
  the indexer's normal submission. The indexer then fetches `/.well-known/muster` and decides.
- **When:**
  - at startup, 30 seconds after the server is listening (so the indexer's check can reach it), if public listing is on;
  - every 24 hours while public listing is on (the indexer re-checks every 6 h on its own; this re-adds an
    entry that dropped, e.g. after the server was down for days);
  - whenever an admin changes `publicListing`, on or off. Turning it off makes the server's manifest
    answer 404, so this submission makes the indexer remove the entry at once (API.md:
    `422 not_published`), not after 3 days.
- **Results** are logged per indexer: listed (`200`/`201`), removed (`422 not_published`), refused or
  unreachable (warning, with the indexer's code). A failure is retried after 1 hour, then on the
  normal 24 h cycle. Nothing is stored; the admin API is unchanged. *(Builder's call: logs only.)*
- **Safety:** requests go through `outbound::client` (HTTPS only, public addresses only, no redirects,
  10 s timeout), honouring `MUSTER_OUTBOUND_ALLOW_LOCAL` for tests. Only the operator chooses the
  indexer list.
- **Docs:** API.md discovery section ("Instances never call it, unless their operator lists the
  indexer in `MUSTER_DISCOVERY_INDEXERS`"), DEPLOYMENT.md env table, `deploy/muster.env.example`,
  `deploy/compose.yml` passthrough.

## Non-goals

- Admin UI for the list or for results. Picking indexers per community. Any change to the indexer.

## Testing

- Config parsing: accepts origins, refuses paths and `http://`, empty means off.
- Announcer against a fake indexer (local, `allow_local`): submits at start when listing is on, not when
  off; submits on a listing change in either direction; a failing indexer doesn't stop the others and
  is retried.
- Manual: the dev server can't be listed (it isn't public), so the end-to-end check is pointing a
  public server at `index.servebeer.xyz`; until one exists, the fake-indexer tests are the evidence.
