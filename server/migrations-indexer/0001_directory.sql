-- Discovery indexer schema. Lives in the indexer's own database, never in an
-- instance database.

CREATE TABLE directory_entries (
    id uuid PRIMARY KEY,
    -- Canonical origin, e.g. https://muster.example.org[:port]; the identity
    -- clients connect to.
    origin text NOT NULL UNIQUE CHECK (char_length(origin) BETWEEN 8 AND 255),
    host text NOT NULL CHECK (char_length(host) BETWEEN 1 AND 255),
    -- Self-asserted by the instance; not unique (names and ids can be copied).
    instance_id uuid NOT NULL,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    description text NOT NULL CHECK (char_length(description) <= 500),
    language text NOT NULL CHECK (char_length(language) BETWEEN 2 AND 6),
    tags text[] NOT NULL CHECK (cardinality(tags) <= 10),
    registration text NOT NULL CHECK (registration IN ('closed', 'invite', 'application', 'open')),
    member_count bigint CHECK (member_count >= 0),
    software_version text NOT NULL CHECK (char_length(software_version) BETWEEN 1 AND 32),
    first_seen_at timestamptz NOT NULL DEFAULT now(),
    -- Last successful manifest fetch; listings hide entries not verified recently.
    verified_at timestamptz NOT NULL,
    next_check_at timestamptz NOT NULL,
    failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0),
    last_error text CHECK (char_length(last_error) <= 200)
);

CREATE INDEX directory_entries_listing ON directory_entries (lower(name), id);
CREATE INDEX directory_entries_due ON directory_entries (next_check_at);
CREATE INDEX directory_entries_host ON directory_entries (host);

-- Operator blocklist: a host and all of its subdomains.
CREATE TABLE blocked_hosts (
    host text PRIMARY KEY CHECK (host = lower(host) AND char_length(host) BETWEEN 1 AND 255),
    reason text NOT NULL DEFAULT '' CHECK (char_length(reason) <= 200),
    created_at timestamptz NOT NULL DEFAULT now()
);
