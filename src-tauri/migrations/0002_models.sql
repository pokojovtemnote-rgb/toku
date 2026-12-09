CREATE TABLE IF NOT EXISTS models (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    architecture TEXT NOT NULL,
    quantization TEXT,
    size_bytes INTEGER NOT NULL,
    path TEXT NOT NULL UNIQUE,
    split_paths TEXT NOT NULL,
    mmproj_path TEXT,
    source TEXT NOT NULL,
    source_repo TEXT,
    status TEXT NOT NULL,
    metadata TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
