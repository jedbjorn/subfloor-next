-- A research model that could not be reached, told apart from Jev
-- (`unavailable`) as the reason a long record was left as it is.
ALTER TYPE entry_reason ADD VALUE 'writer_unavailable' AFTER 'unavailable';
