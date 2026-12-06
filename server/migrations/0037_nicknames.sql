-- Community nicknames (Weft decision "Backend 09: Discord import, deletion
-- grace period, nicknames"): a member's name in one community, set by them
-- or by someone with nicknames.manage who outranks them.
ALTER TABLE community_members ADD COLUMN nickname text
    CHECK (char_length(nickname) BETWEEN 1 AND 32);
