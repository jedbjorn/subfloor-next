# v1 project knowledge transfer

Next supports a fresh start from a completed backup of the v1 shell database. The operator pauses the legacy project's work, arranges a consistent backup on the original machine, and keeps the backup private for recovery. The export utility reads only the explicitly supplied file. Its portable JSON output is a separate, reviewable copy of project knowledge.

```
./scripts/subfloor-v1-export --from V1_REPO v1-backup.db --output knowledge.json
./scripts/subfloor-v1-export BACKUP
./scripts/subfloor-v1-export BACKUP --source-name "Legacy project" --output knowledge.json
```

With `--from`, the exporter resolves the database v1 itself would use for that checkout (`.super-coder/instance.json` and `$XDG_STATE_HOME/subfloor/instances/ID/shell_db.db` with its relocation receipt, or the older `.super-coder/shell_db.db`), refuses an ambiguous pair or an unfinished relocation, and copies it to the new private `BACKUP` with SQLite's backup API, as v1's `db_backup.py` does. A live database is opened read-only; a dormant one (no `-wal`) is read immutably so nothing is created beside it. The copy is switched to a rollback journal so later inspection leaves no sidecars. The source name defaults to the v1 folder name.

The first command validates the backup and prints counts. The second creates a new file with mode `0600`. Existing destinations, including symlinks, are refused. The source name defaults to the backup's filename and can be overridden with a plain label. Its SHA-256 is calculated from the complete backup bytes, so the import can identify a backup independently of the checkout path or filename. The normalized file has its own identity in Next. Review the text and edit the exported copy as needed before selecting it in Admin. Keep rendered Markdown, raw SQL, the original database and other private artifacts in the archive.

## Source evidence

The schema and queries were examined from the tracked v1 revision `43a9c9f3` under `.super-coder/`. The source for this analysis was public tracked code obtained with `git show`. The fixture uses synthetic records only.

| Tracked file or migration | Evidence |
| --- | --- |
| `schema.sql` | One roadmap row per feature, canonical Markdown in `documents.body`, document sequence within feature and kind, `frozen` flag, flags, tasks, decisions, streams in `projects` and `feature_blockers`. |
| `migrations/0012_spec_tasks.sql`, `0017_feature_blockers.sql` | Base task and dependency tables of the earliest compatible shape. |
| `migrations/0018_roadmap_project.sql` | `roadmap.project_id` adds the nullable work-stream relationship. |
| `migrations/0047_decisions_feature_link.sql` | `shell_decisions.feature_id` and `document_id` are independently nullable. A document link refines the feature link and may imply it. |
| `scripts/mem.py` (`cmd_decision`, `--parent` help), `api/server.py` (decision reads) | `parent_decision_id` is the predecessor that a decision supersedes. A nondeleted decision is current when it has no nondeleted child. The API can expose several children through the history, although its display names the latest successor. |
| `migrations/0064_spec_tasks_cancelled.sql` | `cancelled` preserves overtaken or re-scoped work, with `resolution_notes`. |
| `migrations/0210_runtime_advisory_flags.sql` | System-managed advisory rows share the flags table. `management_state='system'` identifies runtime state to exclude. Source keys, generations, digests and evidence payloads belong to that runtime. |
| `migrations/0268_document_retirement.sql`, `scripts/document_retirement.py` | Retirement is metadata. `retired`, `retired_date` and `superseded_by` capture withdrawal and succession. A successor may itself be retired later. Freeze and retirement coexist. A generic document can also be frozen via the document freeze endpoint. |
| `scripts/skill.py` (`annotate_catalogue`, `_put_spec`), `scripts/snapshot.py` (`dump_local_skills`) | A local skill's origin is computed using the engine's seeded names and tombstones. The SQL `skills` table has no stable origin field. `common=0` is insufficient because engine skills can also be opt-in. |
| `scripts/db_backup.py` (`backup_database`) | The legacy backup routine uses SQLite's backup API. The resulting standalone destination may retain the source's WAL-mode header. |

## Field mapping

The portable format uses the identifier `subfloor-v1-knowledge`, version `1`. Source keys are numeric. Next keeps the source record IDs and links in its import receipt and maps imported records to project-local UUIDs.

| v1 source | Portable content and destination |
| --- | --- |
| `projects` | Streams from nondeleted rows, including inactive and paused streams. Use the title as the display name. Keep purpose, standing and source status for review. |
| `roadmap` | Feature title, summary, work-stream link, planning horizon and original sort order. The horizons are brainstorm, in progress, next, near term, long term, shipped and retired. Legacy owning shell is excluded. |
| `feature_blockers` | Explicit directed feature-to-blocker edges. |
| `documents` | Original title, kind, feature link, sequence, canonical Markdown, frozen and retired states, corresponding dates, and successor document ID. General documents have a null feature ID. Blank titles receive a source-ID label and null bodies become empty Markdown bodies. Frozen body text is preserved. Render targets are omitted. |
| `shell_decisions` | Nondeleted rulings, rationale, priority (`M`/`m`), date, predecessor, linked feature and linked document. Superseded records stay historical. Current rulings require review and can be imported as proposals or explicitly enabled as current decisions. Source shell authors are excluded. |
| `flags` | Nondeleted human flags with feature and parent links, description, priority, open or resolved state, dates and resolution notes. Blank titles receive a source-ID label. Flags remain project knowledge. |
| `spec_tasks` | Task records with feature and document links, sequence, title, description, pending/in-progress/done/cancelled status, completion date and resolution notes. Next uses linked checklist documents for this work. |
| `skills` | Count of excluded records, including built-in, custom and deleted skills. Separately review project-specific procedures before adding them manually to Next. |

Soft-deleted streams, decisions and flags are omitted. A live link to one of these known excluded records becomes null and increments the corresponding skipped-link count. This also applies to a flag parent that was a runtime advisory. Missing targets, invalid IDs, sequences or states, and dependency or predecessor cycles stop the export, with a message naming the record. A task or decision whose feature differs from its document's is kept and listed (see below). Branching decision history is preserved in the file. Source `parent_flag_id` is an organizational link distinct from decision supersession.

The optional stream, decision, cancellation, system-flag and document-retirement columns introduced by migrations 0018, 0047, 0064, 0210 and 0268 can default to their earlier semantics if the backup predates the corresponding migration. Missing column groups in a backup with a later migration ledger, partially present groups and missing core tables produce errors. The exporter requires a recognizable migration ledger with both task and blocker migrations and actual ordinary-table primary keys. Views and generated columns are refused.

## Bounds and review

- The exporter uses Python 3.8+ standard library SQLite (SQLite 3.33+) with `mode=ro&immutable=1`, query-only mode, and trusted schema disabled. It checks the integrity of selected ordinary tables, reads fixed projections of knowledge tables, and counts skills without extracting their content. Runtime data is excluded from all projections. An independent regular backup file without symbolic or hard links is required, and a `-wal` or `-journal` sidecar with data is rejected. Standalone backups produced by the SQLite backup API retain a WAL-mode header, so any read-only look at one (including v1's own `db_backups`) leaves an empty `-wal` and a `-shm` index; these hold no data, are never opened and are accepted. The operator must supply a completed backup since an isolated file cannot establish that its contents are the latest v1 state.
- The backup limit is 8 GiB. Maximum knowledge file size is 16 MiB, with up to 10,000 rows per knowledge table and IDs within the exact JSON integer range. v1's schema and API put no limit on text, so the exporter accepts any value v1 could store and changes only what Next cannot hold, listing each change by record and field in its summary and in the file's `conversions`. A title or name over 240 UTF-8 bytes is shortened at a word with an ellipsis, and the full title starts the record's text (`Full v1 title: …`). An empty or NULL title becomes `Legacy KIND #ID`. Line breaks and control characters in a title become spaces. A stream title repeated in another stream (v1 only keeps short names unique) gains ` (v1 #ID)`. NUL and invalid UTF-8 bytes become U+FFFD, and numbers or bytes stored in text columns become text. A sort order that is not a whole number becomes 0. Dates may be up to 1 KiB. Next's importer keeps a flag, stream purpose, feature summary or decision over 16 KiB in linked docs (`V1 flag #ID · title`, `V1 stream #ID · name`, `V1 feature #ID · title`, `V1 decision #ID`) and leaves a shortened field that names them. A document or generated checklist over 1 MiB continues in numbered parts (`title (part 2 of 3)`), with the same feature, freeze and retirement. A task whose feature differs from its document's (v1 does not compare them) goes in that document's checklist, and a decision linked to a feature and to another feature's document links to the feature it names. The preview counts changed records and shows each change on its record. Errors that still stop the export name the v1 record, field, problem and limit, never the text, and leave no file behind. Next also checks its native constraints during preview, including up to 5,000 current decisions. The operator can review and adjust the exported copy before previewing it again.
- The source file is fingerprinted and checked for changes during the read. The output is published from a private file using an exclusive, atomic link operation. Without `--output`, only counts and warnings are emitted. Errors omit source paths and row bodies.
- Text remains authored content and may contain private details, links, legacy paths or outdated instructions. Review the curated copy before selecting it in Next. Dates and source status metadata are retained for review, including frozen, retired and superseded history. The normalized data omits runtime author identities, render paths, project-shell assignments and all skill commands.
- Users, shell identity/seed/L&S records, conversations, transcripts, inboxes, background jobs, wakes, timers, sprints, telemetry, repository maps, credentials, operational settings and production/deployment data stay in the original archive. Next starts with its existing chosen dev target and saved checks. Retiring v1 or transferring its operational ownership is a separate operator action.

## Verification

`python3 tests/legacy_export.py` runs the offline synthetic export suite. The fixture has 77 DB-canonical documents, including a frozen and replaced specification, a generic frozen reference, an empty draft, active and retired roadmap features, prior decisions, open and resolved flags, tasks in all four states and deliberately excluded runtime/identity/skill sentinels. It verifies source bytes, exact Markdown, private output permissions, refusal to overwrite, no leakage of the excluded sentinels, repeatable counts, known omitted links, old compatible migration shapes, refusal of partial or corrupt schemas, views, journals, WAL sidecars and linked file paths, bounded rows and payloads, and malformed references.

A separate local verification applied the tracked `schema.sql` and additive migrations 0018, 0047, 0210 and 0268 to a disposable SQLite database, inserted the same synthetic knowledge rows, and successfully ran the exporter. The baseline already contains the 0064 task shape. A second synthetic test exercised a standalone SQLite backup made from a WAL-mode source. No v1 checkout mutation, live connection, database discovery or original project data was involved.
