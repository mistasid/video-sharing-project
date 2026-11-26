ALTER TABLE videos ADD COLUMN progress_percent SMALLINT NOT NULL DEFAULT 0;
ALTER TABLE videos ADD COLUMN stage TEXT NOT NULL DEFAULT 'queued';
-- stage values: queued | downloading | probing | thumbnail | encoding_mp4 | encoding_hls | uploading | ready | failed
ALTER TABLE videos ADD COLUMN current_fps REAL;
ALTER TABLE videos ADD COLUMN speed_bytes_per_sec BIGINT;
ALTER TABLE videos ADD COLUMN source_url TEXT;
