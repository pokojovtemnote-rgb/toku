CREATE TABLE providers (
    id TEXT PRIMARY KEY NOT NULL,
    preset TEXT NOT NULL,
    name TEXT NOT NULL,
    base_url TEXT NOT NULL,
    protocol TEXT NOT NULL CHECK (protocol IN ('openai', 'anthropic')),
    enabled_models TEXT NOT NULL,
    supports_vision INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE conversations (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE messages (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant')),
    content TEXT NOT NULL,
    reasoning TEXT,
    model_label TEXT,
    provider_id TEXT,
    ttft_ms INTEGER,
    tok_per_sec REAL,
    prompt_tokens INTEGER,
    completion_tokens INTEGER,
    attachments TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE INDEX conversations_updated_at ON conversations(updated_at_ms DESC);
CREATE INDEX messages_conversation_created_at ON messages(conversation_id, created_at_ms);
