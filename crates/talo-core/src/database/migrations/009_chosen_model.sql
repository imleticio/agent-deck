-- The model and effort the user chose for the thread; NULL: the agent's own. `last_model_id` is the
-- one that answered.
ALTER TABLE conversations ADD COLUMN chosen_provider_id TEXT;
ALTER TABLE conversations ADD COLUMN chosen_model_id TEXT;
ALTER TABLE conversations ADD COLUMN chosen_effort TEXT;
