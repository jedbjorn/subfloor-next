import { allRoles, type Output } from './api.ts'
import { teamSizes } from './team.ts'

interface WorkspaceLinks {
  help: ReadonlyMap<string, string>
  project?: string
  plan: { docs: { id: string }[]; features: { id: string }[]; streams: { id: string }[] }
}

const uuid = /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/

function readingLink(path: string, params: URLSearchParams, { project, plan }: WorkspaceLinks) {
  const query = '?' + params
  if ((path !== query && path !== '/' + query) || new Set(params.keys()).size !== params.size) return
  const tab = params.get('tab')
  if (tab !== 'docs' && tab !== 'roadmap' && tab !== 'chats') return
  const library = tab === 'docs' && params.get('outputs') === '1'
  const key = tab === 'chats' || library ? 'output' : tab === 'docs' ? 'doc' : 'feature'
  const id = params.get(key)
  if (!id) return

  // The address bar retains chat and filter state across tabs. Validate
  // those fields, then rebuild the destination without private context.
  const draft = key !== 'output' && allRoles.find(role => role === params.get('draft'))
  for (const [name, value] of params) {
    if (name === 'tab' || name === key || (library && name === 'outputs')) continue
    if (name === 'project' && value === project) continue
    if (name === 'conversation' && !params.has('draft') && uuid.test(value)) continue
    if (name === 'stream' && (value === 'unassigned' || plan.streams.some(s => s.id === value))) continue
    if (name === 'draft' && draft) continue
    if (name === 'lane' && draft && draft !== 'ADM' && /^[1-9]$/.test(value) && Number(value) <= teamSizes.large[draft]) continue
    // My outputs clears the draft role but can retain its selected feature.
    if (name === 'context' && (params.has('draft') || library) && plan.features.some(f => f.id === value)) continue
    return
  }
  if (key === 'output') return { outputId: id }
  const records = key === 'doc' ? plan.docs : plan.features
  if (project && uuid.test(project) && uuid.test(id) && records.some(record => record.id === id)) {
    return { reading: '/?tab=' + tab + '&' + key + '=' + id + '&project=' + project }
  }
}

export function resolveLink(raw: string, outputs: Output[], origin: string, workspace?: WorkspaceLinks) {
  let url: URL
  try {
    url = new URL(raw, origin)
  } catch {
    return
  }
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) return
  if (url.origin !== origin) {
    if (/^(?:https?:)?\/\//i.test(raw)) return { external: url.href }
    return
  }
  const local = raw.startsWith(origin + '/') ? raw.slice(origin.length) : raw
  const docs = workspace?.help.get(local)
  if (docs) return { external: docs }
  const route = workspace && url.pathname === '/' ? readingLink(local, url.searchParams, workspace) : undefined
  if (route?.reading) return { reading: route.reading }
  let path: string
  try {
    path = decodeURIComponent(url.pathname)
  } catch {
    return
  }
  const staged = path.match(/^\/\.subfloor-outputs\/(?:[a-fA-F0-9-]{36}\/)?([^/]+)$/)?.[1]
  const output = outputs.find(o => route?.outputId === o.id || path === o.url || path === '/' + o.name || staged === o.name)
  if (output) return { output }
}
