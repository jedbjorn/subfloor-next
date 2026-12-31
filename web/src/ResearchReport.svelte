<script lang="ts">
  import { untrack } from 'svelte'
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import Trash2 from '@lucide/svelte/icons/trash-2'
  import { api, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import {
    activeResearch, counts, leadLabel, reportBody, reportStart, researchMessage, researchTitle, researchLabel, type ResearchRun,
  } from './research'
  import Dialog from './Dialog.svelte'
  import MarkdownReader from './MarkdownReader.svelte'
  import SaveToDocs from './SaveToDocs.svelte'
  import RunStatus from './RunStatus.svelte'
  import { Button, Stop } from './lib/ui'

  /** `id` is a run's UUID or number. */
  let { id, close, removed }: { id: string; close: () => void; removed?: () => void } = $props()
  let current = $state(untrack(() => id))
  let run = $state.raw<ResearchRun>()
  let error = $state('')
  let busy = $state(false)
  let failure = $state('')
  let question = $state('')
  let confirming = $state(false)
  /** The run whose long report is open to its end. */
  let whole = $state('')
  const webs: Record<string, string> = { native: 'Harness web tools', ollama: 'Ollama', brave: 'Brave', tavily: 'Tavily' }

  // Research changes refresh the workspace; reread while the run is open.
  $effect(() => {
    ws.receivedAt
    const target = current
    if (run && run.id !== target && String(run.number) !== target) run = undefined
    if (run && !activeResearch(run.status) && (run.id === target || String(run.number) === target)) return
    const controller = new AbortController()
    api<ResearchRun>('/research/' + encodeURIComponent(target), undefined, controller.signal).then(next => {
      run = next
      error = ''
    }).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function act(work: () => Promise<void>) {
    if (busy) return
    busy = true
    failure = ''
    try { await work() } catch (e) { failure = message(e) } finally { busy = false }
  }
  const cancel = () => act(async () => {
    run = await api<ResearchRun>('/research/' + run!.id + '/cancel', {})
  })
  const remove = () => act(async () => {
    await api('/research/' + run!.id, {}, undefined, 'DELETE')
    removed?.()
    close()
  })
  const follow = (e: SubmitEvent) => {
    e.preventDefault()
    const text = question.trim()
    if (!text || !run) return
    void act(async () => {
      const next = await api<ResearchRun>('/research', { question: text, follow_up: run!.number, request_id: crypto.randomUUID() })
      question = ''
      run = next
      current = next.id
    })
  }
  const safe = (url: string) => /^https?:\/\//i.test(url)
  const host = (url: string) => { try { return new URL(url).host } catch { return '' } }
</script>

<Dialog title={run ? researchTitle(run) : 'Research'} {close} large footer={run?.status === 'complete' && run.report ? followUp : undefined}>
  {#if run}
    {const open = $derived(activeResearch(run.status))}
    <div class="report">
      <div class="metadata">
        <div class="row wrap small dim facts">
          <RunStatus status={run.status} label={researchLabel(run)}/>
          <span>{counts(run.counts.searches, run.counts.fetches)}</span>
          {#if run.lead}<span>{leadLabel(run.lead)}</span>{/if}
          <span>{webs[run.backend] ?? run.backend}</span>
          <time datetime={new Date(run.created_at * 1000).toISOString()}>{timestamp(new Date(run.created_at * 1000).toISOString(), true)}</time>
          {#if run.follow_up_number}<span>Follows #{run.follow_up_number}</span>{/if}
        </div>
        {#if run.question !== run.title}<h2>{run.question}</h2>{/if}
        {#if run.context}<p class="small dim context">{run.context}</p>{/if}
        <div class="row wrap actions">
          {#if run.status === 'complete' && run.report && ws.project}
            <SaveToDocs title={researchTitle(run)} text={run.report} label={'Research #' + run.number}/>
          {/if}
          {#if open}
            <Stop disabled={busy} onclick={cancel}/>
          {:else if confirming}
            <span class="small">Delete this research?</span>
            <Button variant="danger" size="sm" disabled={busy} onclick={remove}>Delete</Button>
            <Button size="sm" onclick={() => confirming = false}>Keep</Button>
          {:else}
            <Button size="sm" aria-label="Delete research" onclick={() => confirming = true}><Trash2 size={14}/> Delete</Button>
          {/if}
        </div>
        {#if failure}<p class="alert" role="alert">{failure}</p>{/if}
      </div>
      <div class="content">
        {#if open}
          <p class="empty" role="status">{run.status === 'queued' ? 'Waiting to start…' : 'Researching…'}</p>
        {:else if run.status !== 'complete' || !run.report}
          <p class="empty warn" role="status">{researchMessage(run)}</p>
        {:else}
          {const body = $derived(reportBody(run.report))}
          {const start = $derived(whole === run.id ? body : reportStart(body))}
          <MarkdownReader text={start}>
            {#if start.length < body.length}
              <div class="rest"><Button size="sm" onclick={() => whole = run!.id}>Show the whole report</Button></div>
            {/if}
            {#if run.sources?.length}
              <section class="sources" aria-label="Sources">
                <h3>Sources</h3>
                <ol>
                  {#each run.sources as source (source.n)}
                    <li value={source.n}>
                      {#if safe(source.url)}
                        <a href={source.url} target="_blank" rel="noopener noreferrer">{source.title || source.url}</a>
                      {:else}<span>{source.title || source.url}</span>{/if}
                      <small>{host(source.url)}</small>
                      {#if !source.observed}<small class="chip">Reported by the model</small>{/if}
                    </li>
                  {/each}
                </ol>
              </section>
            {/if}
          </MarkdownReader>
        {/if}
      </div>
    </div>
  {:else if error}
    <p class="empty bad" role="alert">{error}</p>
  {:else}
    <p class="empty" role="status">Opening research…</p>
  {/if}
</Dialog>

{#snippet followUp()}
  <form class="row follow" onsubmit={follow}>
    <input class="control grow" aria-label="Follow-up question" placeholder="Ask a follow-up…"
      bind:value={question} disabled={busy}/>
    <Button type="submit" variant="primary" size="sm" disabled={busy || !question.trim()}>Follow up <ArrowRight size={14}/></Button>
  </form>
{/snippet}

<style>
  .report { display: flex; flex-direction: column; height: 100% }
  .metadata { padding: 14px var(--gutter); overflow-wrap: anywhere; border-bottom: 1px solid var(--line); background: var(--panel) }
  .facts { gap: 4px 12px }
  h2 { margin-top: 8px; font-size: 15px; white-space: pre-wrap }
  .context { margin-top: 4px; white-space: pre-wrap }
  .actions { margin-top: 10px; gap: 8px }
  .alert { margin-top: 8px }
  .content { overflow: auto; flex: 1 }
  .empty { padding: var(--gutter) }
  .rest { margin-top: 14px }
  .sources { margin: auto; padding-top: 18px; overflow-wrap: anywhere; font-size: 14px }
  .sources h3 { font-size: 14px; margin-bottom: 6px }
  .sources ol { padding-left: 1.6em; display: grid; gap: 6px }
  .sources small { margin-left: 6px; opacity: .7 }
  .sources .chip { padding: 0 6px; border: 1px solid currentColor; border-radius: 6px; white-space: nowrap }
  .follow { gap: 8px; padding: 12px var(--gutter); border-top: 1px solid var(--line); flex: none }
  :global([data-profile=Reading]) .sources { max-width: 680px }
</style>
