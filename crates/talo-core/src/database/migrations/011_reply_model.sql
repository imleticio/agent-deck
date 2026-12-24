-- The model that wrote a reply, as its agent names it; NULL: not known, as in every older reply.
ALTER TABLE messages ADD COLUMN model_id TEXT;
