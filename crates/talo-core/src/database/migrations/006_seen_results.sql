-- Up to which message the thread was seen: a later reply that completed or failed is a new result.
-- What came before this column counts as seen.
ALTER TABLE conversations ADD COLUMN seen_sequence INTEGER NOT NULL DEFAULT 0;
UPDATE conversations SET seen_sequence = COALESCE(
    (SELECT MAX(sequence) FROM messages WHERE conversation_id = conversations.id), 0
);
