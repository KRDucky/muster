-- An invite always gets someone in (Ian, 2026-12-13): a server is one
-- community's home, so its invite is how people join. `closed` would only
-- refuse invites; servers that were closed become invite only, which still
-- refuses everyone without one.
UPDATE instance_settings SET registration_policy = 'invite' WHERE registration_policy = 'closed';
ALTER TABLE instance_settings
    ALTER COLUMN registration_policy SET DEFAULT 'invite',
    DROP CONSTRAINT instance_settings_registration_policy_check,
    ADD CONSTRAINT instance_settings_registration_policy_check
        CHECK (registration_policy IN ('open', 'invite', 'application'));
