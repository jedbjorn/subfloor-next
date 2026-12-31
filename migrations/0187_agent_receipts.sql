-- What an agent did not hear about something it wrote, for its next start:
-- first only benchmark files that were not taken, now any answer that was
-- lost (src/receipt.rs).
ALTER TABLE benchmark_notes RENAME TO agent_notes;
ALTER INDEX benchmark_notes_chat RENAME TO agent_notes_chat;
-- The seat it is for. None: whoever works in the chat next.
ALTER TABLE agent_notes ADD COLUMN role text,
    ADD COLUMN created_at timestamptz NOT NULL DEFAULT clock_timestamp();
UPDATE agent_notes SET note=replace(note,'{folder}','benchmarks');
