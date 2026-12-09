CREATE TABLE IF NOT EXISTS tool_settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_servers (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    transport TEXT NOT NULL CHECK(transport IN ('stdio', 'http')),
    command TEXT,
    args TEXT NOT NULL,
    url TEXT,
    env TEXT NOT NULL,
    headers TEXT NOT NULL,
    allowed_tools TEXT NOT NULL,
    tools TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
