import { api, type Run, type State } from './api'

type Activity = Pick<Run, 'id' | 'conversation_id' | 'input_open' | 'progress' | 'live_message'> & {
  active_unit?: number | null
}

// The server runs one lead. Only patch its transient text, including copies
// on the board and in chat previews. A boundary or missing turn needs state.
export async function readActivity(data: State, signal: AbortSignal): Promise<State | null> {
  const active = [...data.runs, ...data.sprints, ...data.mini_sprints]
    .find(r => r.status === 'running' || r.job_followup?.status === 'running')
  // An Ask in a different chat has a preview but no board card.
  const thread = data.conversations.find(t => t.status === 'running')
  const run = active?.job_followup ?? active
  const id = run?.id ?? thread?.running_id
  if (!id) return thread ? null : data
  if (run?.cancel_requested) return null
  const update = await api<Activity>('/runs/' + id + '/activity', undefined, signal)
  if (update.id !== id || update.conversation_id !== (active?.conversation_id ?? thread?.id) ||
      (run && update.input_open !== run.input_open) ||
      (update.active_unit ?? null) !== (active?.delivery?.active_unit ?? null)) return null

  const { progress, live_message } = update
  const preview = [...(update.input_open && live_message || progress)].slice(0, 240).join('')
  function apply(row: Run): Run {
    if (row.id === update.id) return { ...row, progress, live_message }
    if (row.job_followup?.id === update.id) {
      return { ...row, job_followup: { ...row.job_followup, progress, live_message } }
    }
    return row
  }
  return {
    ...data,
    runs: data.runs.map(apply),
    sprints: data.sprints.map(apply),
    mini_sprints: data.mini_sprints.map(apply),
    conversations: data.conversations.map(t => t.id === update.conversation_id && t.status === 'running'
      ? { ...t, preview } : t),
  }
}
