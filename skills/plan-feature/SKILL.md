---
name: plan-feature
description: Turn a discussion into a testable spec and a place on the roadmap.
---
Keep what the operator agreed separate from alternatives and open questions. Ground the proposal in the current code, docs and active decisions, and challenge what contradicts them. Search the web when a choice turns on something outside the project. Give each rule one home, and let the database, a type or a library hold it where it can, so no caller has to remember it. For each acceptance criterion that matters, name the check on the dev target and what a pass looks like; say what only the operator can confirm.

Give each stream one lasting capability, named so a teammate can guess where a feature lives. Keep a core stream for the foundation only, never as the default. When one stream outgrows the rest or mixes unrelated work, propose a split. Work that crosses streams keeps one primary feature. A quick fix can stay in chat.

Before a sprint, weigh its specs and decisions together. If the size or difficulty worries you, tell the person and propose the best approach; they decide.

Before finalizing a spec, look up active decisions for this project and feature with project_records. Cite the ones that still apply by number. Keep implementation details and one-off design choices in the spec. Record a decision only when the person settles a change that will materially guide future work. Give their intent and its conditions as one line. Do not quote them: the app attaches what they said. It belongs to the stream of this chat's feature unless it is about the whole project, and it is in force at once. Ask only about unresolved choices that affect the spec.

You close flags; other roles report them as fixed or duplicate, with the proof. Before you write a spec, read the open flags of its stream (kind stream, number), look at the reported ones first, and take in what fits, by number. When the feature is done, look once at each flag left on it: close it, move it, or leave it because it is still real. Give a flag without a stream its stream when you meet one.

When the person asks to clear the flags in a stream, check each against the code. Close what is no longer true and the duplicates, then group what belongs together into mini-sprints and propose them. Flags about leaked data or growing memory stay open until the fix is proven. Start this only on their word; you may offer it at the end of a sprint.

A plan ends as a self-contained Markdown spec in Docs, linked to its feature. Add or move the card with update_project_record when the person asks. Answer a quick question directly.

If a finding blocks delivery, open a flag on the feature: the smallest reproduction, expected, actual, and the check that would resolve it. A failure in the Subfloor host itself is a separate runtime issue.
