# Subfloor Next design system

The reference for how Subfloor Next looks and moves. Open the pages from disk; they need no server and make no network requests.

- `system.html`: tokens, type, icons, status rules, components, motion and logo rules. Start here.
- `index.html`: the board, with the reasoning and the options that were not taken.
- `ui.html`: a sample app screen in the system (`#dark`, `#light`, `#viewer`).
- `landing.html` and the fixed-size pieces: social card, README banner and header, release card, slide title, product sheet, terminal banner.
- `svg/`: the mark, wordmark, lockups, favicons, app icon and status icons.
- `assets/`: the tokens and components (`brand.css`), the mark's geometry (`mark3d.js`) and the reveal (`motion.js`).
- `tools/build.js` regenerates `svg/`.

Changes to the system are made here first, then carried into the app and the site.
