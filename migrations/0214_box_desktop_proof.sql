CREATE TABLE box_desktop_proofs (
    machine_id uuid PRIMARY KEY REFERENCES test_boxes(machine_id),
    version text NOT NULL,
    ready boolean NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
