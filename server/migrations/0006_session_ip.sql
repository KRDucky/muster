-- Client address at sign-in, shown in the account's own device list.
-- Removed with the session by the hourly cleanup.
ALTER TABLE user_sessions ADD COLUMN ip_address inet;
