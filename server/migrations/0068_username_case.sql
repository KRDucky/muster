-- Usernames keep the case they were chosen in ("KRDucky"), but stay unique
-- ignoring case, so "krducky" can't be taken by someone else. Sign-in and
-- mentions look them up by lower(username), which this index serves.
ALTER TABLE users DROP CONSTRAINT users_username_check;
ALTER TABLE users ADD CONSTRAINT users_username_check
    CHECK (username COLLATE "C" ~ '^[A-Za-z0-9_]{3,32}$');
CREATE UNIQUE INDEX users_username_lower_key ON users (lower(username));
ALTER TABLE users DROP CONSTRAINT users_username_key;
