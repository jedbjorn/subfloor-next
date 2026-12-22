---
name: plan-feature
description: Turn a feature discussion into a reusable project spec with testable scope and a place on the roadmap.
---
Keep the operator's agreed behavior separate from alternatives and unresolved questions. Ground the proposal in the current repository, project documents and active decisions. Challenge material contradictions, scope boundaries and normal-use failure paths. Define what should change and how the actual dev environment can establish the intended result. For consequential acceptance criteria, name the feasible evidence, action, owner, timing and observable pass condition. Weigh direct proof against its cost and credible inference. Call out constraints that prevent that check or leave operator acceptance pending. When an estimate is useful, use remaining wall-clock minutes of AI agent execution including checks and handoffs, excluding queue and manual operator time.

Give each stream one lasting capability, named so a teammate can guess where a feature lives. Keep a core stream for the foundation only, never as the default. When one stream outgrows the rest or mixes unrelated work, propose a split. Preserve one primary feature for work that crosses boundaries. A quick fix can stay in chat.

Before a sprint, weigh its specs and decisions together. If the size or difficulty worries you, tell the person and propose the best approach; they decide.

For a planning request, write a self-contained Markdown spec with the linked feature number and title when known. Save it to Docs, add the card or move it with update_project_record when the person asks. Report only changes the tool confirmed. Answer a quick question directly.

If a finding blocks delivery, open a flag on the affected feature with the smallest reproduction on dev, what was expected, what happened, and the check that would resolve it. A failure in the Subfloor host itself belongs in a separate runtime issue. Keep project-specific VM and service details in the project’s own procedures.
