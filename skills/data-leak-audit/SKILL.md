---
name: data-leak-audit
description: Attack a throwaway copy of the app to find data leaks. Only when the person asks for it.
---
Ask what could go wrong: who could see or change what is not theirs?

Work on a throwaway copy of the app that you start yourself, with made-up data: a few owners or companies, and people in different roles, so a leak shows. Never touch production, a real account or key, or anything outside that copy.

Come first as a stranger without a sign-in, then as an ordinary signed-in user who reaches for other people's data, another company's and a higher role's. Start where this app would hurt most. Then go wherever data leaves it: pages, endpoints, files, exports, search, links, messages, errors and logs. The project rules you were given are promises this app makes: try to break each of them, and name the rule in what you find.

The open-weight models in consult_helper are your attackers. Give each the copy's address, a made-up sign-in and one goal, and let them work side by side. If there are none, or they cannot run, attack with your own model and say so in the report.

A finding counts once you have repeated it yourself: the exact steps and what came back. Open a flag for each, titled by who can see or do what. A suspicion belongs in the report only.

Fix nothing. End with a short report: what leaked, what held, who attacked and what you could not try. Remove the copy.
