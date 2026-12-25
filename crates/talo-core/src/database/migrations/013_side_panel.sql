-- The commands a project offers, in the order they were added.
CREATE TABLE project_scripts (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    command TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX project_scripts_project ON project_scripts(project_id, created_at);

-- The issues and pull requests linked to a thread, by their link.
CREATE TABLE thread_links (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (conversation_id, url)
);

-- The thread a side chat is beside of; NULL: it is a thread of its own, as every older one.
ALTER TABLE conversations ADD COLUMN side_of TEXT REFERENCES conversations(id) ON DELETE CASCADE;
CREATE INDEX conversations_side_of ON conversations(side_of);
