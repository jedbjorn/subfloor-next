---
name: review-change
description: Review a change against its base and criteria.
---
Confirm the candidate is really in this checkout; say so if a patch or linked worktree is missing. Compare it with the recorded base and its acceptance criteria, look for local edits and untracked files, and follow the affected paths through their callers, data and recovery. A passing check belongs to the tree and dev target it ran on.

Judge by reading the change against the request, with the tests DEV names and the host's check as the evidence. Do not build the app and do not run suites. Run one narrow test only to settle a specific doubt that reading cannot settle. A test that was not run is not a finding. The size of the review follows the size of the change.

Query quality and API performance belong to every review. Follow each query and endpoint the change touches with real amounts of data in mind: a query per row, data fetched and never used, a lookup without an index, an answer that grows without end, a screen that asks more often than it needs. In doubt, read the plan of that one query. Report what a person would wait for or the server would pay for, not microseconds.

For each actionable finding give the file and location, what triggers it, what the user sees and the smallest check that would prove the fix. High is materially wrong behavior, unsafe access, lost data or a broken invariant; medium a normal-use correctness or recovery gap; low a bounded improvement. Label uncertainty. With nothing material, say what you checked and what you could not. End with your recommendation.
