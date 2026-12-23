-- What the agent did in each turn (HU #32). The status and the text of a turn are those of its
-- message; a reply from before this version has no turn.
CREATE TABLE turns (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    started_at TEXT NOT NULL,
    -- The last time something of it was saved.
    updated_at TEXT NOT NULL,
    -- NULL while it runs, and until the next start if the app dies.
    ended_at TEXT
);
CREATE INDEX turns_conversation_id ON turns(conversation_id);

-- `content` is JSON in the format that `version` says: services/saved_turns.rs.
CREATE TABLE turn_items (
    message_id TEXT NOT NULL REFERENCES turns(message_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    kind TEXT NOT NULL,
    -- Of an action; NULL for the rest.
    state TEXT,
    version INTEGER NOT NULL,
    content TEXT NOT NULL,
    PRIMARY KEY (message_id, position)
);

-- What the turn asked and nobody has answered.
CREATE TABLE turn_requests (
    message_id TEXT NOT NULL REFERENCES turns(message_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    kind TEXT NOT NULL,
    version INTEGER NOT NULL,
    content TEXT NOT NULL,
    PRIMARY KEY (message_id, position)
);
