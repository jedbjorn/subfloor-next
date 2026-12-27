import { untrack } from 'svelte'
import { SvelteSet } from 'svelte/reactivity'
import { api, message, type AgentHistory, type Thread } from './api'
import { sameAgent, type Agent } from './team'

interface Page {
  before?: string
  rows: Thread[]
  received: number
}

/** In most projects the recent index contains the whole selected history.
 * For a larger project, page only that person's selected agent. Never ask
 * the server to open an older transcript for a preview or a search. */
export function agentHistory(
  project: () => string,
  agent: () => Agent,
  recent: () => Thread[],
  directory: () => AgentHistory | undefined,
  received: () => number,
) {
  let index = $derived(recent().filter(t => sameAgent(agent(), t)))
  let recentIds = $derived(new Set(index.map(t => t.id)))
  let total = $derived(directory()?.total ?? index.length)
  let pages = $state.raw<Page[]>([])
  let before = $state<string>()
  let error = $state('')
  let loading = $state(false)
  let request: AbortController | undefined
  let key = $derived([project(), agent().role, agent().lane, directory()?.latest, total].join('/'))
  let all = $derived.by(() => {
    if (!pages.length) return index
    const unique = new Map([...pages.flatMap(p => p.rows), ...index].map(t => [t.id, t]))
    return [...unique.values()].sort((a, b) => b.updated_at.localeCompare(a.updated_at) || b.id.localeCompare(a.id))
  })

  // A receipt elsewhere changes the activity of an old chat without
  // changing either its position or the directory's latest ID and count.
  // Refresh only visible older pages, one at a time, never transcripts.
  const visible = new SvelteSet<string>()
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      const id = (entry.target as HTMLElement).dataset.chat!
      if (entry.isIntersecting && entry.target.isConnected) visible.add(id)
      else visible.delete(id)
    }
  })
  function watch(node: HTMLElement) {
    const id = node.dataset.chat!
    if (recentIds.has(id)) return
    observer.observe(node)
    return () => {
      observer.unobserve(node)
      visible.delete(id)
    }
  }
  let stale = $derived(pages.find(p => p.received !== received() &&
    p.rows.some(t => visible.has(t.id) && !recentIds.has(t.id))))
  let refreshing = $state(false)
  let failedAt = $state<number>()
  $effect(() => {
    const page = stale
    if (!page || loading || refreshing || failedAt === received()) return
    const timer = setTimeout(() => void load(page), 140)
    return () => clearTimeout(timer)
  })

  async function load(replace?: Page) {
    if (loading) return
    request?.abort()
    const controller = request = new AbortController()
    const cursor = replace ? replace.before : before
    const stamp = received()
    const { role, lane } = agent()
    const params = new URLSearchParams({ role })
    if (lane) params.set('lane', String(lane))
    if (cursor) params.set('before', cursor)
    loading = !replace
    refreshing = !!replace
    error = ''
    try {
      const rows = await api<Thread[]>('/projects/' + project() + '/history?' + params, undefined,
        AbortSignal.any([controller.signal, AbortSignal.timeout(15_000)]))
      if (request !== controller) return
      const page = { before: cursor, rows, received: stamp }
      if (replace) pages = pages.map(p => p === replace ? page : p)
      else {
        pages = [...pages, page]
        before = rows.at(-1)?.id
      }
    } catch (e) {
      if (request === controller) {
        failedAt = stamp
        error = message(e)
      }
    } finally {
      if (request === controller) loading = refreshing = false
    }
  }

  $effect(() => {
    key
    untrack(() => {
      request?.abort()
      request = undefined
      pages = []
      before = index.length >= 200 ? index.at(-2)?.id : undefined
      loading = refreshing = false
      error = ''
      failedAt = undefined
      if (index.length < total && index.length < 200) void load()
    })
    return () => { request?.abort() }
  })

  return {
    get threads() { return all },
    get total() { return total },
    get loading() { return loading },
    get error() { return error },
    get hasMore() { return all.length < total },
    more: () => load(),
    watch,
  }
}
