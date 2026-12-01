CREATE TABLE users (
    id uuid PRIMARY KEY,
    username text NOT NULL UNIQUE
        CHECK (username COLLATE "C" ~ '^[a-z0-9_]{3,32}$'),
    display_name text NOT NULL
        CHECK (char_length(btrim(display_name)) BETWEEN 1 AND 80),
    email text CHECK (email IS NULL OR char_length(email) BETWEEN 3 AND 254),
    bio text NOT NULL DEFAULT '' CHECK (char_length(bio) <= 2000),
    status text NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'suspended', 'disabled')),
    is_instance_admin boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX users_email_unique
    ON users (lower(email)) WHERE email IS NOT NULL;
