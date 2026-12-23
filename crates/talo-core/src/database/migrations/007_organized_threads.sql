-- When the thread was pinned and when it was settled (put away as done); NULL if it is not.
ALTER TABLE conversations ADD COLUMN pinned_at TEXT;
ALTER TABLE conversations ADD COLUMN settled_at TEXT;
