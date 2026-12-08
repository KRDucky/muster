-- Video and screen share in voice channels (Backend 13, docs/backend/MEDIA.md):
-- a camera needs voice.video and a screen share voice.share, both
-- channel-scoped. Members have them by default, as in new communities.
UPDATE community_roles SET permissions = array_append(permissions, 'voice.video')
WHERE is_default AND NOT ('voice.video' = ANY (permissions));
UPDATE community_roles SET permissions = array_append(permissions, 'voice.share')
WHERE is_default AND NOT ('voice.share' = ANY (permissions));
