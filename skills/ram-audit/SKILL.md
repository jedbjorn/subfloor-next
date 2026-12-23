---
name: ram-audit
description: Run a throwaway copy of the app and find memory that grows and never comes back. Only when the person asks for it.
---
Ask what could go wrong: what does this app's memory look like after weeks of real use?

Work on a throwaway copy that you start yourself, with made-up data. Never measure on production.

Pick what people do most and what runs by itself. Let the copy warm up, repeat the same work many times, let it settle, measure, and do that again until the shape is clear. Growth that levels off is a cache or a pool. Growth that never levels off is a leak. Watch every process, and the page in the browser when the app has one. Follow a leak to its place in the code, and show that the growth stops without it.

Look also for what has no limit: caches, queues, open connections, listeners, timers, large inputs read whole.

A finding counts with its numbers: what you repeated, how often, and the memory after each round. Open a flag for each, titled by what grows and when. A suspicion belongs in the report only.

Fix nothing. End with a short report: what leaks, what has no limit, what stayed flat and what you could not measure. Remove the copy.
