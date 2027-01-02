# Workspace reads with a year of data

The baseline was the packaged `v0.4.0-alpha.42` release. Both builds used `workspace-fixture.sql` to generate 500 cards, 400 docs, 1,000 decisions and 80 flags. The browser opened the 1,000-turn chat. Another 500 chats held 32,500 historical turns spread across 365 days.

The numbers are uncompressed API response bytes in Chromium on loopback. Cold rows show medians from three fresh pages, measured independently for bytes and time. Time runs to visible content plus two frames. Bytes include the initial settling window. The change rows include the save response and ensuing page reads. For the hidden minute, time is the sum of completed API request durations during 20 flag edits. The script emulates the visibility signal without browser timer throttling.

| Action | Before bytes | After bytes | Before ms | After ms |
| --- | ---: | ---: | ---: | ---: |
| Cold Chat | 8,013,669 | 1,937,087 | 795 | 630 |
| Cold Roadmap | 6,159,592 | 389,565 | 432 | 315 |
| Cold Decisions | 4,288,731 | 556,680 | 879 | 574 |
| Cold Settings | 4,289,643 | 6,629 | 431 | 297 |
| One changed flag | 513,353 | 29,681 | 129 | 63 |
| One card move | 3,422,501 | 2,353 | 262 | 232 |
| Hidden for one minute | 10,266,382 | 0 | 948 | 0 |
| Shown again | 3,774,202 | 31,211 | 32 | 116 |

The hidden tab went from 20 state and 20 plan reads to zero. On return the tab read state once and fetched the changed flag list. The baseline had applied those 20 edits in the background. The card move went from three plan reads to zero.

Run `node scripts/measure/workspace.mjs DAEMON WEB-DIRECTORY` once per build. Use the daemon and web directory from the same build. For the release baseline those paths are `bin/subfloord` and `web/dist/0.4.0-alpha.42` inside the unpacked release. For the development build they are `target/debug/subfloord` and `web/dist/0.4.0-alpha.43`. The script starts and removes its own PostgreSQL database and daemon. Chromium defaults to `/usr/bin/chromium`. Set `CHROMIUM` to use another local executable.
