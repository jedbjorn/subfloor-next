---
name: review-change
description: Review a change against its base and criteria.
---
Confirm the candidate is really in this checkout; say so if a patch or linked worktree is missing. Compare it with the recorded base and its acceptance criteria, look for local edits and untracked files, and follow the affected paths through their callers, data and recovery. A passing check belongs to the tree and dev target it ran on.

Be suspicious where a text, a title or a position decides which record is meant. A yes covers only what was shown: ask what happens if it changed in between, or if the answer got lost.

Query quality and API performance belong to every review. Follow each query and endpoint the change touches with real amounts of data in mind: a query per row, data fetched and never used, a lookup without an index, an answer that grows without end, a screen that asks more often than it needs. In doubt, run it on realistic data and read the plan. Report what a person would wait for or the server would pay for, not microseconds.

For each actionable finding give the file and location, what triggers it, what the user sees and the smallest check that would prove the fix. High is materially wrong behavior, unsafe access, lost data or a broken invariant; medium a normal-use correctness or recovery gap; low a bounded improvement. Label uncertainty. With nothing material, say what you checked and what you could not. End with your recommendation.
