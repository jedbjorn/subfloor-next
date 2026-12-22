<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import Telescope from '@lucide/svelte/icons/telescope'
  import { api, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import {
    activeResearch, counts, leadLabel, researchMessage, researchTitle, statusLabels, type ResearchRun,
  } from './research'
  import ResearchReport from './ResearchReport.svelte'
  import RunStatus from './RunStatus.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { Button, Card, Field, Stop } from './lib/ui'

  let runs = $state.raw<ResearchRun[]>()
  let error = $state('')
  let question = $state('')
  let context = $state('')
  let size = $state({ searches: 60, pages: 120, minutes: 45 })
  let busy = $state('')
  let failure = $state('')
  let request = crypto.randomUUID()

  // Research changes refresh the workspace; the list follows.
  $effect(() => {
    ws.receivedAt
    const controller = new AbortController()
    api<{ runs: ResearchRun[] }>('/research', undefined, controller.signal).then(result => {
      runs = result.runs
      error = ''
    }).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function act(key: string, work: () => Promise<void>) {
    if (busy) return
    busy = key
    failure = ''
    try { await work() } catch (e) { failure = message(e) } finally { busy = '' }
  }
  function start(e: SubmitEvent) {
    e.preventDefault()
    if (!question.trim()) return
    void act('start', async () => {
      const run = await api<ResearchRun>('/research', {
        question: question.trim(), context: context.trim() || undefined, size, request_id: request,
      })
      question = ''
      context = ''
      request = crypto.randomUUID()
      runs = [run, ...(runs ?? []).filter(r => r.id !== run.id)]
    })
  }
  const cancel = (run: ResearchRun) => act(run.id, async () => {
    await api('/research/' + run.id + '/cancel', {})
    await ws.refresh()
  })
  const remove = (run: ResearchRun) => act(run.id, async () => {
    await api('/research/' + run.id, {}, undefined, 'DELETE')
    runs = runs?.filter(r => r.id !== run.id)
  })
  const open = (run: ResearchRun) => ws.navigate({ research: '1', run: String(run.number) })
</script>

<WorkspacePage title="Research">
  {#snippet actions()}
    <Button onclick={() => ws.navigate({ research: undefined, run: undefined })}>
      <ArrowLeft size={14}/>{ws.project ? 'Back to project' : 'Back'}
    </Button>
  {/snippet}
  <p class="page-note">Ask a question and get a report with numbered web sources.</p>
  <Card as="form" class="ask" aria-label="New research" onsubmit={start}>
    <Field label="Question">
      <textarea class="control" rows="2" maxlength="1024" required bind:value={question}
        placeholder="What do you want to know?"></textarea>
    </Field>
    <Field label="Context">
      <textarea class="control" rows="2" maxlength="4096" bind:value={context}
        placeholder="Optional. Only what you would put in a public search."></textarea>
    </Field>
    <div class="row wrap size" role="group" aria-label="Limits for this run">
      <Field label="Searches"><input class="control" type="number" required min="1" max="500" bind:value={size.searches}/></Field>
      <Field label="Pages"><input class="control" type="number" required min="1" max="1000" bind:value={size.pages}/></Field>
      <Field label="Minutes"><input class="control" type="number" required min="5" max="240" bind:value={size.minutes}/></Field>
    </div>
    <div class="row submit">
      {#if failure}<p class="alert grow" role="alert">{failure}</p>{/if}
      <Button type="submit" variant="primary" disabled={!!busy || !question.trim()}>
        <Telescope size={15}/>{busy === 'start' ? 'Starting…' : 'Start research'}
      </Button>
    </div>
  </Card>
  <section aria-label="Your research">
    {#if runs}
      {#each runs as run (run.id)}
        {const live = $derived(activeResearch(run.status))}
        {const note = $derived(run.status === 'failed' ? researchMessage(run) : '')}
        <Card as="article" class="run" aria-label={researchTitle(run)}>
          <div class="row wrap top">
            <button class="link title grow" onclick={() => open(run)}>{researchTitle(run)}</button>
            <RunStatus status={run.status} label={statusLabels[run.status]}/>
          </div>
          <div class="row wrap small dim facts">
            <time datetime={new Date(run.created_at * 1000).toISOString()}>{timestamp(new Date(run.created_at * 1000).toISOString())}</time>
            <span>{counts(run.counts.searches, run.counts.fetches)}</span>
            {#if run.lead}<span>{leadLabel(run.lead)}</span>{/if}
            {#if run.follow_up_number}<span>Follows #{run.follow_up_number}</span>{/if}
            <span class="row buttons">
              <button class="link" onclick={() => open(run)}>{run.status === 'complete' ? 'Open report' : 'Open'}</button>
              {#if live}
                <Stop disabled={!!busy} onclick={() => cancel(run)}/>
              {:else}
                <button class="link quiet" disabled={!!busy} aria-label={'Delete research #' + run.number} onclick={() => remove(run)}>Delete</button>
              {/if}
            </span>
          </div>
          {#if note}<p class="small warn">{note}</p>{/if}
        </Card>
      {:else}
        <p class="dim small">No research yet.</p>
      {/each}
    {:else if error}
      <p class="alert" role="alert">{error}</p>
    {:else}
      <p class="dim small" role="status">Loading research…</p>
    {/if}
  </section>
</WorkspacePage>
{#if ws.route.run}
  {#key ws.route.run}
    <ResearchReport id={ws.route.run} close={() => ws.navigate({ research: '1', run: undefined })}
      removed={() => runs = runs?.filter(r => String(r.number) !== ws.route.run && r.id !== ws.route.run)}/>
  {/key}
{/if}

<style>
  :global(.surface.ask) { display: grid; gap: 12px; padding: var(--panel-padding); max-width: 760px; margin-bottom: var(--section-gap) }
  textarea { resize: vertical; min-height: 0; padding: 8px 10px; line-height: 1.45; font: inherit }
  .size { gap: 12px }
  .size input { width: 104px }
  .submit { gap: 12px; justify-content: flex-end }
  section { display: grid; gap: 8px; max-width: 760px }
  :global(.surface.run) { padding: 10px 14px; overflow-wrap: anywhere }
  .top { gap: 6px 12px; align-items: flex-start }
  .title { text-align: left; white-space: normal; font-weight: 560; color: var(--ink); min-height: 0; padding: 0 }
  .title:hover { color: var(--accent) }
  .facts { gap: 2px 12px; margin-top: 4px; font-variant-numeric: tabular-nums }
  .buttons { margin-left: auto; gap: 14px }
  .buttons .link { min-height: 30px }
  .quiet { color: var(--dim) }
  .quiet:hover { color: var(--red) }
  :global(.surface.run) p { margin-top: 4px }
  @media (max-width: 600px) {
    .buttons .link { min-height: 40px }
  }
</style>
