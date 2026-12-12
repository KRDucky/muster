-- An invite link now creates an active member without approval, so the
-- default (everyone) role no longer makes invites; owners grant it to roles
-- they trust.
UPDATE community_roles
SET permissions = array_remove(permissions, 'members.invite')
WHERE is_default;
