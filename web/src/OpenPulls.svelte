<script lang="ts">
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import { api, message } from './api'
  import { Card, GitIcon, Segmented } from './lib/ui'
  import { NOT_CONNECTED, offWords, problemWords, pullState, reasons, type ProjectPulls } from './gitWork'
  import { canConnect, connect } from './gitHubLink'
  import { clock } from './prWatch'
  import { store, stored } from './storage'
  import { workspace as ws } from './workspace.svelte'

  // Every open pull request of this project or of all of them, and finished
  // work that has none. What the server knows comes at once; what GitHub says
  // replaces it when it answers.
  let { leave }: { leave?: () => void } = $props()
  type Scope = 'project' | 'all'
  const scopes: { value: Scope; label: string }[] = [{ value: 'project', label: 'This project' }, { value: 'all', label: 'All projects' }]
  const KEY = 'sf-pull-requests'
  let chosen = $state(stored<Scope>(KEY, 'project'))
  let scope = $derived<Scope>(ws.project ? chosen : 'all')
  let read = $state.raw<{ of: string; projects: ProjectPulls[] }>()
  let error = $state('')

  let of = $derived(scope === 'all' ? '' : ws.project!.id)
  $effect(() => {
    ws.anywhere('github', 'work', 'queue', 'settings')
    const key = of
    if (ws.stale) return
    const controller = new AbortController()
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(40000)])
    const query = '/pull-requests?' + (key && 'project=' + key + '&')
    async function load() {
      let next = await api<{ projects: ProjectPulls[] }>(query + 'wait=false', undefined, signal)
      if (controller.signal.aborted) return
      read = { of: key, ...next }
      error = ''
      if (!next.projects.some(p => p.reading)) return
      next = await api<{ projects: ProjectPulls[] }>(query + 'wait=true', undefined, signal)
      if (!controller.signal.aborted) read = { of: key, ...next }
    }
    load().catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  let projects = $derived(read?.of === of ? read.projects : undefined)
  let count = $derived(projects?.reduce((n, p) => n + p.pulls.length + p.more + p.work.length, 0) ?? 0)
  // With all projects, one with nothing to say stays out.
  let shown = $derived(projects?.filter(p => scope === 'project' || !p.github.repository || p.problem || p.pulls.length || p.work.length))
  let reading = $derived(!projects || projects.some(p => p.reading && p.read_at === null && !p.problem))
  const project = (id: string) => ws.data?.projects.find(p => p.id === id)

  function open(conversation: string, of: string, run?: string) {
    leave?.()
    ws.openThread(conversation, run, of)
  }
</script>

<section class="pulls" aria-label="Pull requests">
  <h3 class="row">Pull requests <span class="mono dim">{count}</span>
    {#if ws.project}<Segmented label="Pull requests of" options={scopes} bind:value={chosen} onchange={value => store(KEY, value)} class="scopes"/>{/if}</h3>
  {#if error}<p class="small dim" role="status">{error}</p>{/if}
  {#each shown ?? [] as p (p.id)}
    <div class="project" role="group" aria-label={p.name}>
      {#if scope === 'all' && p.github.repository}<h4 class="row"><FolderGit2 size={14}/> {p.name}</h4>{/if}
      {#if !p.github.repository}
        {const may = $derived(canConnect(project(p.id)))}
        <p class="row off small" title={offWords(p.github, may)}>
          <GitIcon state="off" decorative/>
          <span class="grow">{#if scope === 'all'}<strong>{p.name}</strong><br/>{/if}<span class="dim">{[NOT_CONNECTED, p.github.reason && reasons[p.github.reason]].filter(Boolean).join(' · ')}</span></span>
          {#if may}<button class="link" onclick={() => { leave?.(); connect(p.id) }}>Connect</button>{/if}
        </p>
      {:else}
        {#if p.problem}<p class="small dim" role="status">{problemWords(p.problem)}{p.read_at ? ' · List from ' + clock(p.read_at) : ''}</p>{/if}
        {#if p.work.length || p.pulls.length}
          <Card as="div" class="pull-rows">
            {#each p.work as work (work.run)}
              <button class="pull" onclick={() => open(work.conversation_id, p.id, work.run)}>
                <GitIcon state="missing" decorative/>
                <span class="grow"><span class="title">{work.title}</span><small>No pull request</small></span>
              </button>
            {/each}
            {#each p.pulls as pull (pull.number)}
              {const stands = $derived(pullState(pull))}
              <div class="row line">
                <a class="pull" href={pull.url} target="_blank" rel="noopener noreferrer">
                  <GitIcon state={stands.state} decorative/>
                  <span class="grow"><span class="title"><span class="mono">#{pull.number}</span> {pull.title ?? ''}</span>
                    <small>{stands.words}{#if pull.author && !pull.conversation_id}{' · ' + pull.author}{/if}</small></span>
                </a>
                {#if pull.conversation_id}
                  <button class="icon" title="Open chat" aria-label={'Open the chat of #' + pull.number}
                    onclick={() => open(pull.conversation_id!, p.id)}><MessagesSquare size={15}/></button>
                {/if}
              </div>
            {/each}
          </Card>
        {/if}
        {#if p.more}<a class="link small" href={'https://github.com/' + p.github.repository + '/pulls'} target="_blank" rel="noopener noreferrer">{p.more} more on GitHub</a>{/if}
      {/if}
    </div>
  {/each}
  {#if reading && !error}<p class="dim small" role="status">Reading GitHub…</p>
  {:else if projects && !count && projects.some(p => p.github.repository && !p.problem)}<p class="dim small">No open pull requests.</p>{/if}
</section>

<style>
  section { display: grid; grid-template-columns: minmax(0, 1fr); gap: 9px; margin-top: 22px }
  h3 { min-height: 30px }
  h3 > .mono { font-weight: 500; font-size: 12px }
  h3 > :global(.scopes) { margin-left: auto }
  .project { display: grid; grid-template-columns: minmax(0, 1fr); gap: 7px }
  h4 { margin: 4px 0 0; font-size: 12px; color: var(--soft); gap: 7px }
  .project :global(.pull-rows) { padding: 4px; --git-on: var(--panel) }
  .line { gap: 2px; align-items: center }
  .pull { flex: 1; min-width: 0; width: 100%; display: flex; align-items: flex-start; justify-content: flex-start; gap: 10px; padding: 8px 9px;
    border-radius: 8px; text-align: left; text-decoration: none; color: var(--soft); font-size: 13px; font-weight: 500; line-height: 1.4 }
  .pull:hover { background: var(--selection); color: var(--ink) }
  .title { display: block; overflow-wrap: anywhere }
  .title .mono { font-size: 12px; color: var(--dim); font-weight: 500 }
  .pull small { display: block; font-size: 12px; font-weight: 400; color: var(--dim); overflow-wrap: anywhere }
  .icon { flex: none; color: var(--dim) }
  .off { gap: 9px; min-height: 30px; font-weight: 400 }
  .off strong { font-weight: 560; color: var(--soft) }
  .link { justify-self: start }
</style>
