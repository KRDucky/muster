-- Voice moderation (Backend 13, docs/backend/MEDIA.md): a moderator with
-- voice.moderate can server-mute, deafen, move and disconnect members.
-- Mute and deafen belong to the member in this community, as in Discord:
-- they outlast leaving and rejoining voice, and go with the membership.
CREATE TABLE voice_moderation (
    community_id uuid NOT NULL,
    user_id uuid NOT NULL,
    muted boolean NOT NULL DEFAULT false,
    deafened boolean NOT NULL DEFAULT false,
    PRIMARY KEY (community_id, user_id),
    FOREIGN KEY (community_id, user_id) REFERENCES community_members (community_id, user_id)
        ON DELETE CASCADE
);
