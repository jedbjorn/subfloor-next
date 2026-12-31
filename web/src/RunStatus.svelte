<script lang="ts">
  import { pauseLine } from './resume'
  import { active, type Run, type Status as RunState } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Status } from './lib/ui'
  import { runState } from './statusMap'
  import { pullRequests } from './pullRequests.svelte'
  import Thinking from './Thinking.svelte'

  // A run's status in the status language. In a row it is a glyph or a sign
  // and the words are its accessible name. Where the status is the subject
  // (`prominent`: the turn in progress) the words are written out.
  let { status, label, run, prominent = false, embedded = false, past = false, paused = false, written = false, size, dir }: {
    status: RunState; label?: string; run?: Run | NonNullable<Run['job_followup']>; prominent?: boolean
    /** Inside a row that is itself a button or a link. */
    embedded?: boolean
    /** An earlier turn in a log. */
    past?: boolean
    /** Paused at a usage limit. */
    paused?: boolean
    /** The status is the subject: beside a heading, the words are written out. */
    written?: boolean
    size?: 'dense' | 'row' | 'heading'
    dir?: 'auto' | 'l' | 'r'
  } = $props()
  let step = $derived(run?.timing?.steps.find(s => s.state === 'active'))
  let stage = $derived((run && 'delivery' in run ? run.delivery?.stage : undefined) ?? step?.stage)
  let stale = $derived(ws.stale && active(status))
  let stopping = $derived(active(status) && !!run?.cancel_requested)
  let question = $derived(status === 'running' && !!run && ws.questionRun === run.id)
  // Done and approved: only the person's click is missing.
  let merge = $derived(status === 'running' && !!run && 'delivery' in run && pullRequests.waits(run))
  let waiting = $derived(status === 'running' && !!run && (run.status !== 'running' || stage === 'jobs'))
  // A review check-in or a reviewed step at a usage limit waits on the
  // operator, which is not a failure.
  let held = $derived(status === 'blocked' && (paused || !!run && 'resume_ms' in run && (!!run.resume_ms || 'limited' in run && run.limited?.choice === 'close')))
  let limited = $derived(status === 'blocked' && !!run && (stage === 'limited' || stage === 'continuing'))
  let checkin = $derived(limited || status === 'blocked' && stage === 'escalated' && !!run && 'question' in run && !!run.question)

  // A thread's running badge alone doesn't identify the worker. Ask and DEV
  // expose their live input window. Read-only PLN and REV never accept input.
  let thinking = $derived(status === 'running' && run?.status === 'running' && !stale && !stopping && !question &&
    (!run.timing || (!run.timing.interrupted && run.timing.ended_ms === null && !!step && step.stage === stage)) &&
    (stage === 'planning' || stage === 'review' || stage === 'verifying' || stage === 'concluding' || step?.kind === 'report' ||
      (run.input_open && (!stage || stage === 'development' || stage === 'repair' || stage === 'followup'))))
  let title = $derived.by(() => {
    if (stopping) return 'Stopping…'
    if (question) return ws.question?.status === 'submitted' ? 'Sending reply…' : 'Waiting for your answer'
    if (waiting) return 'Waiting for jobs'
    // The host's own line says which one, and why.
    if (merge) return run!.progress
    if (label && !held) return label
    if (held) return 'Paused · usage limit'
    if (limited) return 'Usage limit'
    if (checkin) return 'Waiting for you'
    if (status !== 'running' || !run) return undefined
    if (stage === 'checking') return 'Checking candidate'
    if (stage === 'driving') return 'Live drive'
    if (stage === 'development') return 'DEV building'
    if ('kind' in run && run.kind === 'ask' && run.input_open) return ws.role + ' investigating'
  })
  let words = $derived((stale && run ? 'Last known · ' : '') + (title ?? status[0].toUpperCase() + status.slice(1)))
  let state = $derived(runState(status, { stage, stale, stopping, question, merge, checkin, held, jobs: waiting, past }))
  // The line where the agent asked says it already.
  let progress = $derived(prominent && !question && run?.progress && run.progress.toLowerCase() !== status &&
    run.progress !== title && !(run.progress === 'Asking you a question' && 'asked' in run && run.asked) ? pauseLine(run.progress, run) : '')
</script>

{#if prominent}
  <span class={['status prominent', status, { stale }]}>
    {#if thinking}
      <Thinking/>
    {:else}
      <Status {state} label={words} size="heading" live={false} decorative/>
    {/if}
    <span>
      {#if stale && run}Last known · {/if}<span class={{raw: !title}}>{title ?? status}</span>
      {#if progress}<span class="progress dim">{progress}</span>{/if}
    </span>
  </span>
{:else}
  <!-- The mark moves while the model is at work; a run in a machine step holds still. -->
  <Status {state} label={words} {embedded} {written} {size} {dir} live={!run || thinking} class={['status', status, stale && 'stale'].filter(Boolean).join(' ')}/>
{/if}

<style>
  .prominent { display: inline-flex; flex: 1; min-width: 0; gap: 12px; align-items: center; font-size: 13px; font-weight: 600; color: var(--ink) }
  .prominent > :global(.st), .prominent > :global(.sig) { margin-inline: 12px }
  .raw { text-transform: capitalize }
  .progress { display: block; white-space: pre-wrap; font-weight: 400; margin-top: 2px }
</style>
