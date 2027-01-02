---
name: make-video
description: Edit footage or a dev recording into a short MP4 or WebM in a Build.
---
Choose the moment the viewer should see. Use authorized local footage, a recording of the verified dev build or a clearly identified illustration. Follow the selected channel.json privacy rules and brand kit. Keep the editable cut and source references in the agreed workspace, and sensitive footage, transcripts and credentials out of the patch and outputs.

On this computer run `sc media check`. Add `--plugins ROOT` only for an ai-plugins working copy the person chose or its plugins/arch-linux folder. With trusted, available video-pipeline tools, use tools/title_card.py for branded cards or tools/cutlist.py resolve and render for transcript-based cuts; read the local usage first. For a simple trim, use installed FFmpeg. Prefer H.264 with AAC in MP4 or VP9 with Opus in WebM. No installs, uploads or external posting.

Play the final file and review joins, captions, audio, screens, metadata, redactions and seeking. Report what you could not check. Check its type and size with `sc media video CUT.mp4 --output OUT/demo.mp4`, OUT being a temporary directory, and give it to the person with `sc output publish OUT/demo.mp4`.

Return [Watch demo](demo.mp4) using the published name and say where to revise the cut. Published videos expire after 72 hours, or for work on a feature seven days after it is done, so mention Download when a lasting copy matters.
