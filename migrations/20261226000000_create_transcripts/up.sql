CREATE TABLE transcripts (
    id TEXT PRIMARY KEY NOT NULL,
    created_at BIGINT NOT NULL,
    text TEXT NOT NULL
);

CREATE INDEX transcripts_created_at ON transcripts (created_at DESC);
