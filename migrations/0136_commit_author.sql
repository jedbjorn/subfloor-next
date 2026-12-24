-- Who made a commit, as Name <address>, so it can be made again exactly.
-- Empty: a commit from before, by Subfloor Next at its old address.
ALTER TABLE branch_commits ADD COLUMN author text;
