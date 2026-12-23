-- The starter a chat began with on the New chat screen (src/starters.rs).
-- Null for every other chat.
ALTER TABLE conversations ADD COLUMN starter text CHECK (starter ~ '^[a-z][a-z-]{1,40}$');
