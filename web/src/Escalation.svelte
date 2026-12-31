<script lang="ts">
  import { api, timestamp, type CheckItem, type Escalation } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { rewriteDraft } from './drafts'
  import { workLabel } from './delivery'
  import Standstill from './Standstill.svelte'

  const AGAIN = { review: 'Review again', verify: 'Try again', plan: 'Ask again', conclude: 'Ask again' }
  let { run, escalation, item, report }: {
    run: string; escalation: Escalation; item?: CheckItem; report?: (error: string) => void
  } = $props()
  // Review already prints the host question above the choices. In Check in
  // keep its wording too (including approvals with GitHub or live failures).
  let work = $derived(item ?? ws.linkedRuns.find(row => row.id === run))
  let since = $derived(item?.updated_at ?? (work && 'finished_at' in work && work.finished_at))
  let round = $derived(escalation.step === 'plan' ? 'Plan' : escalation.step === 'conclude' ? 'Conclusion' :
    'Round ' + escalation.round + ' of review')
  let what = $derived([work && workLabel(work), work?.progress || round, since && timestamp(since)].filter(Boolean).join(' · '))
  // The host may shorten REV's points in the chat question.
  let why = $derived.by(() => {
    const points = escalation.objections
    if (escalation.step) return item?.question ?? ''
    if (!item) return work?.question?.includes(points) ? '' : points
    const question = item.question ?? ''
    const marker = ' REV still objects: '
    return points && question.includes(marker) ? question.split(marker)[0] + marker + points : question
  })

  async function answer(choice: 'go' | 'stop' | 'rewrite' | 'again' | 'accept') {
    const reply = await api<{ feature_id?: string; round?: number; objections?: string; sprint?: number | null }>(
      '/runs/' + run + '/escalation', { choice, round: escalation.round }, AbortSignal.timeout(15000))
    if (choice === 'rewrite' && reply.feature_id) rewriteDraft(reply.feature_id, escalation.round, reply.objections ?? '', reply.sprint)
  }
</script>

<Standstill {what} {why} label={round} {report} meanwhile="This work waits for your decision. Other work can continue."
  actions={[
    ...(escalation.step ? [{ label: AGAIN[escalation.step], pending: 'Continuing…', choose: () => answer('again') }]
      : [{ label: 'Keep going', pending: 'Continuing…', choose: () => answer('go') }]),
    ...(escalation.accept ? [{ label: 'Accept as it is', pending: 'Accepting…', choose: () => answer('accept') }] : []),
    { label: 'Stop here', pending: 'Stopping…', choose: () => answer('stop') },
    ...(escalation.rewrite ? [{ label: 'Cancel and rewrite the spec', pending: 'Cancelling…',
      title: "Cancels this sprint and opens PLN on the feature with REV's objections", choose: () => answer('rewrite') }] : []),
  ]}/>
