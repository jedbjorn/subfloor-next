---
name: make-presentation
description: Create or revise an offline HTML slide deck from a brief or project evidence and return a clickable presentation in Build.
---
In a writable assignment, identify the audience and decision. Turn the brief into an outline, distinguishing observed results, illustrations and plans. Reuse the selected presentations.json and brand/brand.json if available. Preserve editable source in the agreed workspace. Check rights and privacy for fonts, imagery, clips, metadata and speaker notes. Keep private material out of the patch and published copy.

In a standard local Codex workspace, run `sc media check`. Add `--plugins ROOT` only for an operator-selected ai-plugins checkout or its plugins/arch-linux folder. With trusted presentation-pipeline tools, let TOOLS be its tools folder and DECK the workspace folder containing deck.json. Run `python3 -B TOOLS/deck.py check`, `python3 -B TOOLS/deck.py build DECK` and `python3 -B TOOLS/check.py all DECK/dist --out DECK/review`. For a simpler deck, author standalone HTML with inline styles and navigation and no remote resources. Respect read-only turns and report missing capabilities.

Create the assigned .subfloor-outputs directory for this turn. For a trusted built deck run `sc media pack-deck DECK/dist --output OUT/slides.html`, replacing OUT with that directory. The viewer allows inline scripts and embedded media. External links and the separate presenter window are unavailable. Check the packed copy in a sandboxed browser at audience sizes. Test entry, keys, controls, diagrams, legibility and clip playback offline. Report actual checks and gaps.

Keep the pipeline’s `Family-OFL.txt` beside each font in `assets/fonts/`. For DM Mono, Instrument Sans, Instrument Serif and Manrope, the packer includes each available, recognized notice once per embedded family. Search the downloaded HTML source for `data-sc-font-notice` to read it. Review changed notices before packing. Check for missing notices and include any needed text for custom fonts yourself.

Return [Open slides](slides.html) using the staged name. Keep the staging folder flat with up to 24 files, 32 MiB each and 64 MiB total. The deck including clips expires after seven days. Identify where to revise it. Retain requested PDF or ZIP exports separately in an authorized location.
