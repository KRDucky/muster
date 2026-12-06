-- Permission overrides on categories (Backend 09, asked for by Ian on #63):
-- they apply to every channel in the category, between the group's
-- overrides and the channel's own.
ALTER TABLE permission_overrides ADD COLUMN category_id uuid;
ALTER TABLE permission_overrides
    ADD FOREIGN KEY (community_id, category_id)
        REFERENCES channel_categories (community_id, id) ON DELETE CASCADE;
ALTER TABLE permission_overrides DROP CONSTRAINT permission_overrides_check;
ALTER TABLE permission_overrides
    ADD CONSTRAINT permission_overrides_scope_check
        CHECK (num_nonnulls(group_id, category_id, channel_id) = 1);
DROP INDEX permission_overrides_subject_key;
CREATE UNIQUE INDEX permission_overrides_subject_key
    ON permission_overrides (coalesce(group_id, category_id, channel_id), coalesce(role_id, user_id));
