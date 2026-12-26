-- The agent whose terminal is the thread, as `config.toml` or the app names it; NULL: a chat, as every
-- older one.
ALTER TABLE conversations ADD COLUMN terminal_agent TEXT;
-- The code its process ended with, or -1 if the user stopped it; NULL: it runs, or it stopped with the app.
ALTER TABLE conversations ADD COLUMN terminal_end INTEGER;
