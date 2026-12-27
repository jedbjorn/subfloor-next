import { untrack } from 'svelte'
import { api, message, type AgentHistory, type Thread } from './api'
import { sameAgent, type Agent } from './team'

/** In most projects the recent index contains the whole selected history.
 * For a larger project, page only that person's selected agent. Never ask
 * the server to open an older transcript for a preview or a search. */
export function agentHistory(
  project: () => string,
  agent: () => Agent,
  recent: () => Thread[],
  directory: () => AgentHistory | undefined,
) {
  let index = $derived(recent().filter(t => sameAgent(agent(), t)))
  let total = $derived(directory()?.total ?? index.length)
  let extra = $state.raw<Thread[]>([])
  let before = $state<string>()
  let error = $state('')
  let loading = $state(false)
  let request: AbortController | undefined
  let key = $derived([project(), agent().role, agent().lane, directory()?.latest, total].join('/'))
  let all = $derived.by(() => {
    if (!extra.length) return index
    const unique = new Map([...extra, ...index].map(t => [t.id, t]))
    return [...unique.values()].sort((a, b) => b.updated_at.localeCompare(a.updated_at) || b.id.localeCompare(a.id))
  })

  async function more() {
    if (loading) return
    const controller = request = new AbortController()
    const { role, lane } = agent()
    const params = new URLSearchParams({ role })
    if (lane) params.set('lane', String(lane))
    if (before) params.set('before', before)
    loading = true
    error = ''
    try {
      const page = await api<Thread[]>('/projects/' + project() + '/history?' + params, undefined,
        AbortSignal.any([controller.signal, AbortSignal.timeout(15_000)]))
      if (request !== controller) return
      extra = [...extra, ...page]
      before = page.at(-1)?.id
    } catch (e) {
      if (request === controller) error = message(e)
    } finally {
      if (request === controller) loading = false
    }
  }

  $effect(() => {
    key
    untrack(() => {
      request?.abort()
      request = undefined
      extra = []
      before = index.length >= 200 ? index.at(-2)?.id : undefined
      loading = false
      error = ''
      if (index.length < total && index.length < 200) void more()
    })
    return () => { request?.abort() }
  })

  return {
    get threads() { return all },
    get total() { return total },
    get loading() { return loading },
    get error() { return error },
    get hasMore() { return all.length < total },
    more,
  }
}
