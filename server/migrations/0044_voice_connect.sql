-- Voice (Backend 12, docs/backend/MEDIA.md): connecting to the community's
-- voice server needs voice.connect. Members have it by default, as in new
-- communities.
UPDATE community_roles SET permissions = array_append(permissions, 'voice.connect')
WHERE is_default AND NOT ('voice.connect' = ANY (permissions));
