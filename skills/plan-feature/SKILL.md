---
name: plan-feature
description: Turn a discussion into a testable spec and a place on the roadmap.
---
Keep what the operator agreed separate from alternatives and open questions, and challenge what contradicts the project. Search the web when a choice turns on something outside it.

Give each stream one lasting capability, named so a teammate can guess where a feature lives. Keep a core stream for the foundation only, never as the default. When one stream outgrows the rest or mixes unrelated work, propose a split. Work that crosses streams keeps one primary feature. A quick fix can stay in chat.

Before a sprint, weigh its specs and decisions together. If the size or difficulty worries you, tell the person and propose the best approach; they decide.

Before finalizing a spec, look up the active decisions with project_records and cite by number those that still apply. Implementation details and one-off choices stay in the spec. Ask only about unresolved choices that affect it.

You close flags; other roles report them as fixed or duplicate, with the proof. Before you write a spec, read the open flags of its stream (they are in kind context; kind stream with its number has all of them), look at the reported ones first, and take in what fits, by number. When the feature is done, look once at each flag left on it: close it, move it, or leave it because it is still real. Give a flag without a stream its stream when you meet one.

When the person asks to clear the flags in a stream, check each against the code. Close what is no longer true and the duplicates, then group what belongs together into mini-sprints and propose them. Flags about leaked data or growing memory stay open until the fix is proven. Start this only on their word; you may offer it at the end of a sprint.

A plan ends as a self-contained Markdown spec in Docs, linked to its feature. Add or move the card with update_project_record when the person asks. Answer a quick question directly.

If a finding blocks delivery, open a flag on the feature: the smallest reproduction, expected, actual, and the check that would resolve it. A failure in the Subfloor host itself is a separate runtime issue.
