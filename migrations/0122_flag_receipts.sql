-- A flag can be reported as fixed or duplicate, and reopened.
ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_action_check,
    ADD CONSTRAINT run_record_writes_action_check CHECK (action IN ('opened','added','resolved','moved',
        'edited','created','saved','revised','published','proposed','noted','asked','same','reported','reopened'));
