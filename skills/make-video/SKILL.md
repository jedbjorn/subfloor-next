---
name: make-video
description: Edit supplied footage or a verified dev recording into a short MP4 or WebM, review the cut and return a clickable video in Build.
---
In a writable assignment, choose the moment the viewer should see. Use authorized local footage, a recording of the verified dev build or a clearly identified illustration. Follow the selected channel.json privacy rules and compatible brand kit. Preserve the editable cut and source references in the agreed workspace. Keep sensitive footage, transcripts and credentials out of the patch and outputs.

In a standard local Codex workspace run `sc media check`. Add `--plugins ROOT` only for an operator-selected ai-plugins checkout or its plugins/arch-linux folder. With trusted, available video-pipeline tools, use tools/title_card.py for branded cards or tools/cutlist.py resolve and render for transcript-based cuts. Read the local usage first. For a simple trim, use installed FFmpeg. Prefer H.264 with AAC in MP4 or VP9 with Opus in WebM according to the playback target. Respect read-only turns. Avoid installs, uploads and external posting.

Review the cut including joins, captions, audio, screens, metadata and redactions. Play the final file and test seeking. Report checks and any missing playback or tool support. Create the assigned .subfloor-outputs directory for this turn. Use `sc media video CUT.mp4 --output OUT/demo.mp4` with that directory as OUT, or stage the reviewed file directly. The helper checks file type and size only. Keep the directory flat with at most 24 files, 32 MiB each and 64 MiB total.

Return [Watch demo](demo.mp4) using the staged name. State where to revise the cut. Published videos expire after 24 hours, so mention Download when a lasting copy matters.
