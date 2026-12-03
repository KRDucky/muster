-- Instance identity and public listing (Backend 04).
-- Each setting has a database CHECK as a backstop to API validation.

ALTER TABLE instance_settings
    ADD COLUMN name text NOT NULL DEFAULT 'Muster'
        CHECK (char_length(btrim(name)) BETWEEN 1 AND 80),
    ADD COLUMN description text NOT NULL DEFAULT ''
        CHECK (char_length(description) <= 500),
    -- Optional brand colour as lowercase #rrggbb.
    ADD COLUMN accent_color text
        CHECK (accent_color ~ '^#[0-9a-f]{6}$'),
    -- Primary language, as a BCP 47 language tag such as 'en' or 'pt-BR'.
    ADD COLUMN language text NOT NULL DEFAULT 'en'
        CHECK (language ~ '^[a-z]{2,3}(-[A-Z]{2})?$'),
    ADD COLUMN tags text[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(tags) <= 10),
    -- Off by default: nothing is published until an administrator opts in.
    ADD COLUMN public_listing boolean NOT NULL DEFAULT false,
    ADD COLUMN show_member_count boolean NOT NULL DEFAULT false;
