---
name: test-audit
description: Find tests that repeat each other, cost more time than they are worth, or miss what matters, and say how to get the same safety from less. Only when the person asks for it.
---
Ask of every test: what would break for a person if it were gone, and which other test would notice?

Tests pile up. Each change adds some and nobody takes any away. Look at the whole set, not at the last change.

Measure first: how long the full run takes, which tests take most of it, and where that time goes. Starting servers, browsers and databases, fixed waits and doing the same setup again usually cost more than the checking itself. Use times the project already has before you run anything, and run the slow ones once. Check that the full run really runs everything, and that a test started by its name is the one that runs.

Then look for:

- the same behaviour checked in several places, or one path walked again and again with small differences;
- tests of how the code is written instead of what it does, so that they break with every change and catch nothing;
- tests of things that are gone, or that can no longer fail;
- a whole server or browser where a small test shows the same;
- fixed waits, tests that fail now and then, and tests that must run alone for no good reason;
- what matters most to the people who use this and has no test at all.

Never call a test useless because it always passes. Read what it protects, and why it was added. Tests for access, private data, lost work, money and upgrades stay unless another one shows exactly the same.

A finding counts with its proof: the tests by name, their time, and which test still catches the problem afterwards. Give each a remedy: merge, make smaller, make faster, delete or add.

Change nothing. End with a short report, biggest saving first: the time now and the time afterwards (say what is measured and what is an estimate), what goes and what covers it, what is missing. Open one flag with the whole list, so that it can be done as one piece of work, and a separate flag for each gap that matters.
