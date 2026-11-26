CREATE TABLE video_subtitles (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    video_id UUID NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
    language TEXT NOT NULL,
    label TEXT NOT NULL,
    vtt_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_video_subtitles_video ON video_subtitles(video_id);

-- Singleton row (id is always TRUE) holding site-wide ad configuration.
CREATE TABLE ad_settings (
    id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    ads_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    vast_tag_url TEXT,
    anti_adblock_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    anti_adblock_message TEXT NOT NULL DEFAULT 'We noticed an ad blocker. Please consider whitelisting this site - ads keep video hosting free.',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO ad_settings (id) VALUES (TRUE);
