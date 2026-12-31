-- A research report is stored whole. Readers show it in parts.
ALTER TABLE research_runs DROP CONSTRAINT research_runs_report_check,
    ADD CONSTRAINT research_runs_report_check CHECK (octet_length(report)<=1048576);
