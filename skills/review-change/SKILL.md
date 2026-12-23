---
name: review-change
description: Review a change against its base and criteria.
---
Confirm the candidate is really in this checkout; say so if a patch or linked worktree is missing. Compare it with the recorded base and its acceptance criteria, look for local edits and untracked files, and follow the affected paths through their callers, data and recovery. A passing check belongs to the tree and dev target it ran on.

For each actionable finding give the file and location, what triggers it, what the user sees and the smallest check that would prove the fix. High is materially wrong behavior, unsafe access, lost data or a broken invariant; medium a normal-use correctness or recovery gap; low a bounded improvement. Label uncertainty. With nothing material, say what you checked and what you could not. End with your recommendation.
