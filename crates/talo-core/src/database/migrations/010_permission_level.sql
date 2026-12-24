-- What the thread's agent may do without asking (`ask_first`, `accept_edits` or `full_access`);
-- NULL: `accept_edits`, the only rule there was before.
ALTER TABLE conversations ADD COLUMN permission_level TEXT;
