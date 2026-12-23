import { ApiError } from './api'

export type Entry = {
  kind: 'stream' | 'feature' | 'document' | 'decision' | 'task' | 'flag' | 'skill'
  next?: { number: number; title: string | null; revision?: number }
  source_id: number; id: string | null; title: string; status: string
  doc_kind?: 'doc' | 'spec'; frozen?: boolean; retired?: boolean; seq?: number
  stream_id?: number | null; feature_id?: number | null; linked_feature_id?: number | null; document_id?: number | null
  superseded_by?: number | null; supersedes?: number | null; parent_id?: number | null
  blockers?: number[]; priority?: string; text?: string
  // field:change, for each way a v1 value was changed to fit Next
  changes?: string[]
  // What a newer export did with it. None: nothing changed in v1.
  outcome?: 'new' | 'updated' | 'kept'
}

export type Report = {
  state: 'preview' | 'imported' | 'undone'; id: string | null; token?: string
  imported_at: string | null; undone_at: string | null; activate: boolean; can_undo: boolean
  project: { id: string; name: string; path: string }
  source: { name: string; sha256: string }; file_sha256: string; bytes: number
  skipped: Record<string, number>
  // Set once a newer export of the same v1 project came in, or in its preview.
  topup?: { new: number; updated: number; kept: number; unchanged: number; missing: number; removed?: number; removed_flags?: number; undo: boolean; at?: string }
  flagged?: string[]
  flagged_skills?: { source_id: number; title: string; kinds: string[] }[]
  counts: {
    streams: number; features: number; blockers: number; documents: number
    frozen: number; retired: number; drafts: number; decisions: number; superseded: number
    flags: number; open_flags: number; tasks: number; unfinished_tasks: number; checklists: number
    flag_documents?: number; skills?: number; crowded_features?: number; extra_documents?: number; changed?: number
  }
  items: Entry[]
}

// Catch accidental selections (including renamed backups and unrelated JSON)
// locally. Only the server validates the data, links, ownership and clean target.
const fields = {
  streams: 'id name purpose standing status',
  features: 'id stream_id title summary status sort_order',
  blockers: 'feature_id blocker_id',
  documents: 'id feature_id kind seq title body frozen frozen_date retired retired_date superseded_by',
  decisions: 'id feature_id document_id decision rationale priority decision_date supersedes',
  flags: 'id feature_id title body priority resolved created_date resolved_date resolution_notes parent_id',
  tasks: 'id feature_id document_id seq title description status completed_date resolution_notes',
}

// The importer and exporter use the same codes. Content is never changed
// silently: each change is listed on the record it touched.
const changeLabels: Record<string, string> = {
  empty: 'was empty, so it has a numbered name',
  shortened: 'was over 240 bytes: shortened, full text at the top',
  spaces: 'had line breaks, now spaces',
  renamed: 'repeated another stream’s name, so its v1 number was added',
  replaced: 'had NUL or invalid UTF-8 bytes, now �',
  as_text: 'was a number or binary value, now text',
  reset: 'was not a whole number, now 0',
  relinked: 'differs from its document’s feature',
  moved: 'too long for one record: full text in a linked doc',
  split: 'over 1 MiB: split into numbered docs',
  respelled: 'spelled the way Next names skills',
}
const fieldLabels: Record<string, string> = {
  body: 'Text', decision: 'Text', feature_id: 'Feature', seq: 'Sequence', sort_order: 'Sort order',
  tasks: 'Task list', resolution_notes: 'Resolution notes',
}
export function describeChange(code: string) {
  const [field, change] = code.split(':')
  const name = fieldLabels[field] ?? field.charAt(0).toUpperCase() + field.slice(1).replaceAll('_', ' ')
  return name + ' ' + (changeLabels[change] ?? 'changed')
}

function row(value: unknown, keys: string[]) {
  return !!value && typeof value === 'object' && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key)) &&
    Object.values(value).every(field => field === null || typeof field !== 'object')
}

export async function readKnowledge(file: File) {
  if (file.size > 16 * 1024 * 1024) throw new Error('Choose a knowledge file of 16 MiB or less.')
  const bytes = await file.arrayBuffer().catch(() => { throw new Error('Couldn’t read this file. Select it again.') })
  try {
    const data = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes))
    // Both optional: written only when the exporter changed something or
    // found skills of the project's own.
    const optional = ['conversions', 'skills'].filter(key => data && Object.hasOwn(data, key))
    const changes = data?.conversions ?? []
    const skills = data?.skills ?? []
    if (data?.format === 'subfloor-v1-knowledge' && data.version === 1 &&
        Object.keys(data).length === Object.keys(fields).length + 4 + optional.length &&
        Array.isArray(skills) && skills.length <= 10_000 && skills.every((s: unknown) => row(s, ['id','name','description','body'])) &&
        Array.isArray(changes) && changes.length <= 100_000 && changes.every((c: unknown) => row(c, ['kind','id','field','change'])) &&
        row(data.source, ['name','sha256']) && row(data.skipped, [
          'deleted_streams','deleted_decisions','deleted_flags','system_flags','skills',
          'links_to_deleted_streams','links_to_deleted_decisions','links_to_excluded_flags',
        ]) && Object.entries(fields).every(([key, names]) => {
          const keys = names.split(' ')
          return Array.isArray(data[key]) && data[key].length <= 10_000 &&
            data[key].every((item: unknown) => row(item, keys))
        })) {
      const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
      return { bytes, sha256: Array.from(digest, b => b.toString(16).padStart(2, '0')).join('') }
    }
  } catch {
    // Parsing errors can contain private text.
  }
  throw new Error('Invalid v1 export. Choose reviewed JSON. Nothing was sent.')
}

// Use the exact bytes reviewed, even if the file on disk has since changed.
// A redirect must never forward the export or its confirmation to another host.
export type Knowledge = Awaited<ReturnType<typeof readKnowledge>>
export async function transfer(project: string, signal: AbortSignal, file: Knowledge, activate: boolean, token?: string): Promise<Report> {
  const operation = token ? 'import' : 'preview'
  const response = await fetch('/api/projects/' + project + '/legacy/' + operation + '?activate=' + activate, {
    method: 'POST', signal, mode: 'same-origin', redirect: 'error',
    headers: { 'Content-Type': 'application/json', ...(token && { 'X-Legacy-Preview': token }) },
    body: file.bytes,
  })
  const data = await response.json().catch(() => null)
  if (!response.ok) throw new ApiError(response.status, data?.error ?? 'Subfloor returned ' + response.status + '.')
  if (data?.project?.id !== project || data.bytes !== file.bytes.byteLength || data.file_sha256 !== file.sha256 ||
      data.state === 'preview' && data.activate !== activate ||
      !(data.state === 'imported' && data.id || !token && data.state === 'preview' && data.token)) {
    throw new Error('Unexpected import response. Refresh to check the receipt.')
  }
  return data
}
