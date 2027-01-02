ALTER TABLE role_messages ADD COLUMN answers_escalation uuid REFERENCES role_messages(id) ON DELETE SET NULL;
CREATE UNIQUE INDEX role_messages_escalation_answer ON role_messages(answers_escalation)
    WHERE answers_escalation IS NOT NULL;
