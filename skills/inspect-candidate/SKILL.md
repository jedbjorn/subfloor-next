---
name: inspect-candidate
description: Trace a worktree change from its base to its patch and dev verification.
---
Establish the repository, worktree, recorded base and HEAD first; a detached HEAD is normal in a candidate. Check staged, unstaged and untracked source, and keep build products and evidence apart from files meant for delivery. Leave the index and the user's checkout alone.

A missing worktree is not a clean one. Name any mismatch between the reviewed tree and the tested tree, dev environment or saved check. A remote target still waiting for its runner is unverified. End with the question that blocks integration, if there is one.
