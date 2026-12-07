-- Voice (Backend 12, docs/backend/MEDIA.md): being heard in a voice channel
-- needs voice.speak there (channel-scoped, so overrides can take it away).
-- Members have it by default, as in new communities.
UPDATE community_roles SET permissions = array_append(permissions, 'voice.speak')
WHERE is_default AND NOT ('voice.speak' = ANY (permissions));
