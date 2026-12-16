-- The voice quality limit (presets as in `voice::quality`). Existing
-- communities start at `broadcast`, the limit the app applied against a live
-- server until now; new ones default to `standard`. A channel's own limit is
-- NULL when it uses the community's.
ALTER TABLE communities ADD COLUMN voice_quality text NOT NULL DEFAULT 'broadcast'
    CHECK (voice_quality IN ('low', 'standard', 'high', 'broadcast', 'studio'));
ALTER TABLE communities ALTER COLUMN voice_quality SET DEFAULT 'standard';

ALTER TABLE channels ADD COLUMN voice_quality text
    CHECK (voice_quality IS NULL OR voice_quality IN ('low', 'standard', 'high', 'broadcast', 'studio'));
