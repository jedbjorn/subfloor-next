-- A clean-up of a list of decisions leaves a receipt for each change, as the
-- engine's actions do (src/decisions/store/clean_up.rs). Four of its changes
-- are no action of the engine's.
ALTER TABLE entry_receipts
    DROP CONSTRAINT entry_receipts_action_check,
    ADD CONSTRAINT entry_receipts_action_check CHECK (action IN
        ('reworded','combined','replaced','repeat','widened','placed','related','distilled','left','mark',
         'retired','preference','moved','mark_lifted'));
