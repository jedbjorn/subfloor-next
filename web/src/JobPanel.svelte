<script lang="ts">
  import { Button, Search, Status, Stop } from './lib/ui'
  import { jobStates } from './statusMap'
  import { tick, untrack } from 'svelte'
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import Terminal from '@lucide/svelte/icons/terminal'
  import Refresh from '@lucide/svelte/icons/refresh-cw'
  import Dialog from './Dialog.svelte'
  import { active, api, message, timestamp, type Job } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { jobLabel, wakeLabel } from './jobs'
  import { matches } from './search'
  import { featureLabel, reference } from './references'
  import { workLabel } from './delivery'

  let { initial, close }: { initial?: number; close: () => void } = $props()
  const project = untrack(() => ws.project!.id)
  let selected = $state(untrack(() => initial))
  let rows = $state.raw<Job[]>()
  let current = $state.raw<Job>()
  let error = $state('')
  let query = $state('')
  let stopping = $state(false)
  let confirm = $state(false)
  let refresh = $state(0)
  let tail = $state<HTMLPreElement>()
  let follow = true
  function jobTitle(job: Job) {
    return reference({ number: job.id, title: job.label }, 'Job')
  }
  let filtered = $derived(rows?.filter(j => /^#\d+$/.test(query.trim())
    ? Number(query.trim().slice(1)) === j.id : matches(query, jobTitle(j), jobLabel(j))))

  function open(id?: number) {
    selected = id
    current = undefined
    follow = true
    confirm = false
    error = ''
  }

  $effect(() => {
    if (ws.project?.id !== project) { close(); return }
    // Project activity changes over the socket. Poll only an open, active
    // log, so command output never has to pass through the global feed.
    ws.project.active_jobs
    refresh
    const id = selected
    const controller = new AbortController()
    const signal = controller.signal
    let timer: ReturnType<typeof setTimeout>
    async function read() {
      try {
        if (id) {
          const value = await api<Job>('/jobs/' + id, undefined, signal)
          if (signal.aborted || value.project_id !== project) return
          current = value
          if (active(value.state) || value.wake === 'pending' || active(value.follow_up_status ?? undefined)) {
            timer = setTimeout(read, 1400)
          }
          await tick()
          if (tail && follow) tail.scrollTop = tail.scrollHeight
        } else {
          const result = await api<{jobs:Job[]}>('/projects/' + project + '/jobs', undefined, signal)
          if (!signal.aborted) rows = result.jobs
        }
        if (!signal.aborted) error = ''
      } catch (e) {
        if (!signal.aborted) error = message(e)
      }
    }
    void read()
    return () => { controller.abort(); clearTimeout(timer) }
  })

  async function stop(id: number) {
    stopping = true
    try {
      await api('/jobs/' + id + '/kill', {})
      confirm = false
      refresh++
      void ws.refresh()
    } catch (e) {
      error = message(e)
    } finally { stopping = false }
  }
</script>

<Dialog title={selected ? 'Job log' : 'Background jobs'} {close}>
  {#snippet actions()}
    <button class="icon" title="Refresh jobs" aria-label="Refresh jobs" onclick={() => refresh++}><Refresh size={15}/></button>
  {/snippet}
  <section class="fields">
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if selected}
      <div class="row wrap">
        <button class="link small" onclick={() => open()}><ArrowLeft size={14}/> All jobs</button>
        <span class="grow"></span>
        {#if current?.conversation_id}
          <button class="link small" onclick={() => { ws.openThread(current!.conversation_id!); close() }}>
            Open chat <ArrowUpRight size={14}/>
          </button>
        {/if}
      </div>
      {#if current}
        <div>
          <div class="row wrap">
            <h3 class="grow">{jobTitle(current)}</h3>
            {@render badge(current)}
          </div>
          <small class="dim">
            {current.work_ref && current.run_kind ? workLabel({ kind: current.run_kind, work_ref: current.work_ref }) :
              current.source_run ? 'Chat snapshot' : 'Project commit'}
            {current.feature_ref ? ' · ' + featureLabel(current.feature_ref) : ''} · {timestamp(current.created_at,true)}
          </small>
        </div>
        <div>
          <div class="row small dim">
            <span class="grow">Output · last lines</span>
            <span>Kept for 24 hours</span>
          </div>
          <pre bind:this={tail} onscroll={e => {
            const box = e.currentTarget
            follow = box.scrollHeight - box.clientHeight - box.scrollTop < 36
          }}>{current.expired ? 'Output expired.' : current.log || (active(current.state) ? 'Waiting for output…' : 'No output recorded.')}</pre>
        </div>
        {#if current.source_run && (current.follow_up_status || current.wake !== 'off')}
          <small class="dim">{current.follow_up_status ? 'Follow-up · ' + current.follow_up_status : wakeLabel[current.wake]}</small>
        {/if}
        {#if active(current.state)}
          <div class="actions">
            {#if confirm}
              <Button disabled={stopping} onclick={() => confirm = false}>Keep running</Button>
              <Stop size="md" confirming label="Confirm stop" disabled={stopping} onclick={() => stop(current!.id)}/>
            {:else}
              <Stop size="md" label="Stop job" stopping={current.cancel_requested} onclick={() => confirm = true}/>
            {/if}
          </div>
        {/if}
      {:else if !error}<p class="dim small">Loading job…</p>{/if}
    {:else}
      {#if rows?.length}
        <p class="dim small">{ws.project?.name} · Jobs keep running when you close the chat.</p>
        <div class="page-tools">
          <Search aria-label="Search jobs" placeholder="Search jobs…" bind:value={query}/>
        </div>
        <div class="list">
          {#each filtered ?? [] as task (task.id)}
            <button class="item row" onclick={() => open(task.id)}>
              <Terminal size={15} class="accent"/>
              <span class="grow">
                <strong>{jobTitle(task)}</strong>
                <small class="dim">{timestamp(task.created_at)} · {task.source_run ? 'Agent' : 'CLI'}</small>
              </span>
              {@render badge(task)}
            </button>
          {:else}<p class="empty">No matching jobs.</p>{/each}
        </div>
        {#if rows.length === 100}<small class="dim">Showing the latest 100 jobs</small>{/if}
      {:else if rows}
        <div class="empty">
          <h3>No background jobs in {ws.project?.name} yet</h3>
          <p>Ask DEV to run a long check in the background with Codex.</p>
        </div>
      {:else if !error}<p class="dim small">Loading jobs…</p>{/if}
    {/if}
  </section>
</Dialog>

{#snippet badge(job: Job)}
  <span class="state small"><Status state={job.state === 'running' && job.cancel_requested ? 'waiting' : jobStates[job.state]}
    label={jobLabel(job)} size="dense" live={false} written/></span>
{/snippet}

<style>
  .fields { gap: 14px; overflow-wrap: anywhere }
  .fields > .page-tools { margin-bottom: 0; --search-width: 100% }
  .list { display: grid; grid-template-columns: minmax(0,1fr); gap: 6px }
  .item { font-size: 13px; padding: 10px 12px; text-align: left; background: var(--canvas); border: 1px solid var(--line); border-radius: 9px }
  .item:hover { border-color: var(--blue-edge) }
  .item small { display: block; margin-top: 3px }
  .state { flex: none }
  pre { font-size: 12px; white-space: pre-wrap; background: var(--canvas); border: 1px solid var(--line); border-radius: 9px; padding: 12px; margin: 6px 0 0; max-height: 45dvh; overflow-y: auto }
  .empty p { margin-top: 8px }
</style>
