<script lang="ts">
  import CircleCheckBig from '@lucide/svelte/icons/circle-check-big'
  import Clock3 from '@lucide/svelte/icons/clock-3'
  import CircleAlert from '@lucide/svelte/icons/circle-alert'
  import CircleX from '@lucide/svelte/icons/circle-x'
  import CircleSlash from '@lucide/svelte/icons/circle-slash'
  import Activity from '@lucide/svelte/icons/activity'
  import CloudOff from '@lucide/svelte/icons/cloud-off'
  import Hourglass from '@lucide/svelte/icons/hourglass'
  import MonitorPlay from '@lucide/svelte/icons/monitor-play'
  import Terminal from '@lucide/svelte/icons/terminal'
  import Square from '@lucide/svelte/icons/square'
  import Check from '@lucide/svelte/icons/check'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import { active, type Run, type Status } from './api'
  import { workspace as ws } from './workspace.svelte'
  import Thinking from './Thinking.svelte'

  let { status, label, run, prominent = false }: {
    status: Status; label?: string; run?: Run | NonNullable<Run['job_followup']>; prominent?: boolean
  } = $props()
  const icons = {
    queued: Clock3, running: Activity, failed: CircleX, verified: CircleCheckBig,
    blocked: CircleAlert, cancelled: CircleSlash, complete: Check,
  }
  let step = $derived(run?.timing?.steps.find(s => s.state === 'active'))
  let stage = $derived((run && 'delivery' in run ? run.delivery?.stage : undefined) ?? step?.stage)
  let stale = $derived(ws.stale && active(status))
  let stopping = $derived(active(status) && run?.cancel_requested)
  let question = $derived(status === 'running' && run && ws.questionRun === run.id)
  let waiting = $derived(status === 'running' && run && (run.status !== 'running' || stage === 'jobs'))

  // A thread's running badge alone doesn't identify the worker. Ask and DEV
  // expose their live input window. Read-only PLN and REV never accept input.
  let thinking = $derived(status === 'running' && run?.status === 'running' && !stale && !stopping && !question &&
    (!run.timing || (!run.timing.interrupted && run.timing.ended_ms === null && !!step && step.stage === stage)) &&
    (stage === 'planning' || stage === 'review' || stage === 'concluding' || step?.kind === 'report' ||
      (run.input_open && (!stage || stage === 'development' || stage === 'repair' || stage === 'followup'))))
  let Icon = $derived(stale ? CloudOff : stopping ? Square : question ? MessageCircleQuestionMark : waiting ? Hourglass :
    status === 'running' && stage === 'checking' ? Terminal :
    status === 'running' && stage === 'driving' ? MonitorPlay : icons[status])
  let title = $derived.by(() => {
    if (stopping) return 'Stopping…'
    if (question) return ws.question?.status === 'submitted' ? 'Sending reply…' : 'Waiting for your answer'
    if (waiting) return 'Waiting for jobs'
    if (label) return label
    if (status !== 'running' || !run) return undefined
    if (stage === 'checking') return 'Checking candidate'
    if (stage === 'driving') return 'Live drive'
    if (stage === 'development') return 'DEV building'
    if ('kind' in run && run.kind === 'ask' && run.input_open) return ws.role + ' investigating'
  })
  let progress = $derived(prominent && !question && run?.progress && run.progress.toLowerCase() !== status &&
    run.progress !== title ? run.progress : '')
</script>

<span class={['status', status, { prominent, stale }]}>
  {#if thinking}
    <Thinking compact={!prominent}/>
  {:else}
    <Icon size={prominent ? 23 : 13} aria-hidden="true"/>
  {/if}
  <span>
    {#if stale && run}Last known · {/if}<span class={{raw: !title}}>{title ?? status}</span>
    {#if progress}<span class="progress dim">{progress}</span>{/if}
  </span>
</span>

<style>
  .status { display: inline-flex; gap: 5px; align-items: center; font-size: 11.5px; color: var(--dim) }
  .raw { text-transform: capitalize }
  .verified { color: var(--green) }
  .running, .queued { color: var(--accent) }
  .blocked, .stale { color: var(--amber) }
  .failed { color: var(--red) }
  .prominent { flex: 1; min-width: 0; gap: 12px; font-size: 13px; font-weight: 600 }
  .prominent :global(.lucide) { margin-inline: 10.5px }
  .progress { display: block; white-space: pre-wrap; font-weight: 400; margin-top: 2px }
</style>
