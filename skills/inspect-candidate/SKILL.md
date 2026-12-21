---
name: inspect-candidate
description: Trace an isolated worktree change from its base through the saved patch and dev verification result.
---
Establish the repository, conversation worktree, recorded base and current HEAD before comparing files. In an isolated candidate a detached HEAD is expected. Check staged changes, unstaged changes and untracked source. Separate generated evidence and build products from files intended for delivery. Avoid changing the index or the user's checkout during inspection.

Distinguish a missing worktree from a clean one. Identify the last saved patch when available. Describe any mismatch between the reviewed tree and tested tree, dev environment or saved check. Treat a remote target awaiting its runner as unverified. Report the specific open question that prevents integration, if any.
