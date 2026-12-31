import { api, type Run, type State } from './api'

type Activity = Pick<Run, 'id' | 'conversation_id' | 'input_open' | 'progress' | 'live_message'> & {
  active_unit?: number | null
}

type Target = { id: string, conversation: string, run?: Pick<Run, 'input_open'>, row?: Run }

// Several turns can run at once (src/scheduler.rs). Patch each one's transient
// text, including copies on the board and in chat previews. A boundary or a
// missing turn needs state.
export async function readActivity(data: State, signal: AbortSignal): Promise<State | null> {
  const targets = new Map<string, Target>()
  for (const row of [...data.runs, ...data.sprints, ...data.mini_sprints]) {
    if (row.status !== 'running' && row.job_followup?.status !== 'running') continue
    const run = row.job_followup?.status === 'running' ? row.job_followup : row
    if (run.cancel_requested) return null
    targets.set(run.id, { id: run.id, conversation: row.conversation_id, run, row })
  }
  // An Ask in a different chat has a preview but no board card.
  for (const thread of data.conversations) {
    if (thread.status !== 'running') continue
    if (!thread.running_id) return null
    if (![...targets.values()].some(t => t.conversation === thread.id))
      targets.set(thread.running_id, { id: thread.running_id, conversation: thread.id })
  }
  if (!targets.size) return data
  const updates = await Promise.all([...targets.values()].map(async target => {
    // Null when the turn ended since state was read.
    const update = await api<Activity | null>('/runs/' + target.id + '/activity', undefined, signal)
    const fresh = !!update && update.id === target.id && update.conversation_id === target.conversation &&
      (!target.run || update.input_open === target.run.input_open) &&
      (update.active_unit ?? null) === (target.row?.delivery?.active_unit ?? null)
    return fresh ? update : null
  }))
  if (updates.some(u => !u)) return null
  const byId = new Map(updates.map(u => [u!.id, u!]))
  const previews = new Map(updates.map(u => [u!.conversation_id,
    [...(u!.input_open && u!.live_message || u!.progress)].slice(0, 240).join('')]))

  function apply(row: Run): Run {
    const own = byId.get(row.id)
    if (own) return { ...row, progress: own.progress, live_message: own.live_message }
    const followup = row.job_followup && byId.get(row.job_followup.id)
    if (followup) {
      return { ...row, job_followup: { ...row.job_followup!, progress: followup.progress, live_message: followup.live_message } }
    }
    return row
  }
  return {
    ...data,
    runs: data.runs.map(apply),
    sprints: data.sprints.map(apply),
    mini_sprints: data.mini_sprints.map(apply),
    conversations: data.conversations.map(t => t.status === 'running' && previews.has(t.id)
      ? { ...t, preview: previews.get(t.id)! } : t),
  }
}
