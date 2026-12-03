-- Realtime and presence (Backend 05).

-- The status a user chose. Kept in the database so that "invisible" survives
-- a restart instead of showing the user online. Whether they are connected
-- is known only to the running server.
ALTER TABLE users
    ADD COLUMN presence text NOT NULL DEFAULT 'online'
        CHECK (presence IN ('online', 'idle', 'dnd', 'invisible'));

-- Tells the realtime hub at once when a session stops being valid, whatever
-- code path revoked it, so open WebSockets close immediately.
CREATE FUNCTION muster_notify_session_revoked() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        PERFORM pg_notify('muster_realtime', 'session:' || OLD.id::text);
        RETURN OLD;
    END IF;
    IF NEW.revoked_at IS NOT NULL AND OLD.revoked_at IS NULL THEN
        PERFORM pg_notify('muster_realtime', 'session:' || NEW.id::text);
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER user_sessions_realtime
    AFTER UPDATE OF revoked_at OR DELETE ON user_sessions
    FOR EACH ROW EXECUTE FUNCTION muster_notify_session_revoked();

-- Likewise when an account is suspended or disabled.
CREATE FUNCTION muster_notify_user_inactive() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status <> 'active' AND OLD.status = 'active' THEN
        PERFORM pg_notify('muster_realtime', 'user:' || NEW.id::text);
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER users_realtime
    AFTER UPDATE OF status ON users
    FOR EACH ROW EXECUTE FUNCTION muster_notify_user_inactive();
