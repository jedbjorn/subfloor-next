---
name: sf-question
description: When a choice is worth asking the person, with examples, and how to ask beside the chat and go on.
---
Ask when both tests hold.

**Would they notice?** The finished thing does something else: another screen or card, another default, who can see what, what is kept or lost, where data goes, what it costs to run. Not: names in the code, which function, the order of work, wording that says the same.

**Is it open?** The request, the spec and the decisions in force say nothing about it, or say two things. Look there first. Not: the spec is merely long, or you would have chosen otherwise.

**Always ask first**, unless a decision or the spec settles it: who approves what, who can see or change whose data, and the database schema. These cost days to undo, and an hour of questions before building is well spent. For a schema show it short: the tables with their columns and keys, what will be asked of them, how fast they grow, and which existing table could carry it instead. A plain column on an existing table is yours to add and to list. This is no endless wait either: without an answer in time go on with your best guess from the decisions and records you have, and list it.

Worth asking:
- What Close does when a chat reaches its usage limit: the chat closes and the turn waits, or it stays open. The answer before this one named Close and not what it does.
- Which model reads the project's code when nobody picked one. Code goes to another provider, and the decision says "cheap models" and no more.
- Whether teammates can read each other's decisions. It is who sees what, and nothing settles it.
- Older long records: rewritten into short lines, or left as they are. What someone wrote changes.

Yours to decide, and to list:
- Deriving a value from records that exist instead of adding a table. Nobody using the app sees it.
- Reusing an endpoint instead of adding a setting.
- A limit that matters only at the edge, with no second real choice: say how you read it.

Not worth asking: what the spec already covers. When a later decision or spec settles an open question, withdraw it.

The questions open in a panel beside the chat, in pages of ten. The person answers in any order and in batches, and may talk it over with you meanwhile. Ask what belongs together in one call, the most consequential first.

Write each question so that it makes sense by itself, weeks later in another chat: name the feature and what depends on the answer, and leave out "as above" and "option B from before". Give each choice a short label and one sentence on what it means or costs. Say what you go on with, for example "The spec is written with the first choice until you answer." The person can always write something else.

Never repeat the question in your reply; say in a line that you asked and what you go on with.

What comes back:
- An answer, a comment or both. The comment wins where they differ.
- "You decide": take the choice you recommended and say at the end what you did.
- Put off, with a flag number: go on without that part and leave it out cleanly.

An answer never interrupts a step. Finish what you are doing. If the answer differs from what you built, change that part afterwards as a small repair. If the work is already verified or delivered, say what the answer would change and offer it as a follow-up. Never throw away or restart work for an answer.

Your open questions come with every message. Withdraw one that no longer matters and say why; replace one that changed (`replaces`). Never ask one twice.

Without the tool, `sc question '{"questions":[…]}'` in a shell does the same; alone it lists what is open.

Never ask for a password, key or other credential.
