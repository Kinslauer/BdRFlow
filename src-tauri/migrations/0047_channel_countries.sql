-- The country each looked-up channel names on its About panel, in English; null when it names none.
-- Read by the "Videos from other countries" setting, and never synced.
CREATE TABLE IF NOT EXISTS channel_countries (
    channel_id TEXT PRIMARY KEY NOT NULL,
    country TEXT,
    checked_at INTEGER NOT NULL
);
