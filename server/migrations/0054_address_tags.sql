-- Address tags: a keyed hash of each sign-in address, so administrators can
-- match accounts and act on an address without ever seeing it. The key is
-- made by the server on first use and never leaves it.
CREATE TABLE address_tag_key (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    key bytea NOT NULL CHECK (octet_length(key) = 32)
);

-- The exact address, and its /24 (IPv4) or /64 (IPv6) network. Eight bytes
-- each; removed with the session by the hourly cleanup.
ALTER TABLE user_sessions
    ADD COLUMN address_tag bytea CHECK (octet_length(address_tag) = 8),
    ADD COLUMN network_tag bytea CHECK (octet_length(network_tag) = 8);

CREATE INDEX user_sessions_address_tag_idx ON user_sessions (address_tag)
    WHERE address_tag IS NOT NULL;
CREATE INDEX user_sessions_network_tag_idx ON user_sessions (network_tag)
    WHERE network_tag IS NOT NULL;

-- IPv4 or IPv6 as the tags see it: an IPv4-mapped IPv6 address is IPv4.
CREATE FUNCTION address_family(address inet) RETURNS integer
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
    RETURN CASE WHEN family(address) = 6 AND address <<= '::ffff:0.0.0.0/96'::inet
                THEN 4 ELSE family(address) END;
