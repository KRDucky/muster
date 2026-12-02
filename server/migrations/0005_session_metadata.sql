-- Session metadata for device and session management (Backend 02).

ALTER TABLE user_sessions
    ADD COLUMN last_used_at timestamptz,
    ADD COLUMN user_agent text
        CHECK (user_agent IS NULL OR char_length(user_agent) <= 256);

-- Existing sessions were last known to be used when they were created.
UPDATE user_sessions SET last_used_at = created_at WHERE last_used_at IS NULL;

ALTER TABLE user_sessions
    ALTER COLUMN last_used_at SET DEFAULT now(),
    ALTER COLUMN last_used_at SET NOT NULL;

-- When the password was last set; existing rows take their creation time.
ALTER TABLE user_credentials
    ADD COLUMN updated_at timestamptz;
UPDATE user_credentials SET updated_at = created_at WHERE updated_at IS NULL;
ALTER TABLE user_credentials
    ALTER COLUMN updated_at SET DEFAULT now(),
    ALTER COLUMN updated_at SET NOT NULL;
