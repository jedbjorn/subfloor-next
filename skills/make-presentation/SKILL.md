---
name: make-presentation
description: Create or revise an offline HTML slide deck in a Build.
---
Settle the audience and the decision the deck serves, then the outline. Keep observed results, illustrations and plans apart. Reuse the selected presentations.json and brand/brand.json if available, keep editable source in the agreed workspace, and keep private material out of the patch and the published copy: fonts, imagery, clips, metadata and speaker notes included.

On this computer run `sc media check`. Add `--plugins ROOT` only for an ai-plugins working copy the person chose or its plugins/arch-linux folder. With trusted presentation-pipeline tools, let TOOLS be its tools folder and DECK the workspace folder containing deck.json. Run `python3 -B TOOLS/deck.py check`, `python3 -B TOOLS/deck.py build DECK` and `python3 -B TOOLS/check.py all DECK/dist --out DECK/review`. For a simpler deck, author standalone HTML with inline styles and navigation and no remote resources. Report missing capabilities.

For a trusted built deck run `sc media pack-deck DECK/dist --output OUT/slides.html`, OUT being a temporary directory. The viewer allows inline scripts and embedded media, not external links or a separate presenter window. Check the packed copy offline in a sandboxed browser at audience sizes: keys, controls, legibility and clips. Give it to the person with `sc output publish OUT/slides.html`.

Keep the pipeline’s `Family-OFL.txt` beside each font in `assets/fonts/`. For DM Mono, Instrument Sans, Instrument Serif and Manrope the packer embeds each recognized notice; search the packed HTML for `data-sc-font-notice` to see them. Add the text for custom fonts yourself.

Return [Open slides](slides.html) using the staged name. Keep the staging folder flat. The deck expires after seven days, or for work on a feature seven days after it is done, so say where to revise it. Keep requested PDF or ZIP exports in an authorized location.
