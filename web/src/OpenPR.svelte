<script lang="ts">
  import { Button, Status } from './lib/ui'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import PRWatch from './PRWatch.svelte'
  import MergeLine from './MergeLine.svelte'
  import type { DeliveryRound, Refusal, Replaced } from './api'
  import RefusalDetail from './RefusalDetail.svelte'
  import ReplacedDetails from './ReplacedDetails.svelte'
  import { refusalLine } from './refusal'
  import { headline, stands, type PullWatch } from './prWatch'

  // The host pushes the approved tree to a new sf/ branch and opens a draft PR.
  // Dependabot's own PR has no branch of the host.
  type Pull = { repository: string; number: number; branch: string | null; url: string; draft: boolean; state: string; head: string; squashed?: boolean }
  type Opened = { pull_request: Pull | null; repository: string | null; blocked: string | null; watch: PullWatch | null; refused?: Refusal | null; replaced?: Replaced | null }

  let { runId, round, rounds }: { runId: string; round?: DeliveryRound; rounds?: number } = $props()
  let path = $derived('/runs/' + runId + '/github/open')
  let data = $state.raw<Opened>()
  let busy = $state(false)
  let error = $state('')
  let pull = $derived(data?.pull_request)
  let watch = $derived(data?.watch)
  let head = $derived(watch ? headline(watch) : { state: 'done' as const, label: 'Pull request open' })

  $effect(() => {
    ws.receivedAt
    if (busy) return
    const controller = new AbortController()
    api<Opened>(path, undefined, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)]))
      .then(result => { if (!controller.signal.aborted) data = result })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function open() {
    if (busy) return
    busy = true
    error = ''
    try {
      data = await api<Opened>(path, {}, AbortSignal.timeout(240000))
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

<section class="pull" aria-label="Pull request">
  {#if pull}
    <h3><Status state={head.state ?? 'done'} size="heading" decorative/> {head.label}</h3>
    {#if !watch?.merge}<p class="row wrap">
      <a href={pull.url} target="_blank" rel="noopener noreferrer">PR #{pull.number}<ExternalLink size={13}/></a>
      {#if (watch?.state ?? 'open') === 'open'}<span class="dim">· {watch ? stands(watch) : pull.draft ? 'Draft' : 'Open'}</span>{/if}{#if pull.branch}<span class="dim">·</span><code>{pull.branch}</code>{/if}
    </p>{/if}
    {#if watch?.merge}
      <MergeLine {runId} {watch} branch={pull.branch} url={pull.url} {round} {rounds}
        onchange={merge => { if (data?.watch) data = { ...data, watch: { ...data.watch, merge } } }}/>
    {/if}
    {#if pull.squashed}<p class="small dim">Sent as one commit. Earlier unsent commits hold a secret or a private detail and stayed on this computer.</p>{/if}
    {#if watch}<PRWatch {runId} {watch} onchange={next => { if (data) data = { ...data, watch: next } }}/>{/if}
  {:else if data?.blocked}
    <p class="dim" role="status">{data.blocked}</p>
  {:else if data?.refused}
    <h3><Status state="you" size="heading" decorative/> {refusalLine(data.refused)}</h3>
    <RefusalDetail refusal={data.refused} bind:busy onchange={() => { error = '' }}>
      <Button size="sm" variant="quiet" onclick={open} disabled={busy || ws.stale}>Check again</Button>
    </RefusalDetail>
  {:else if data}
    <div class="row wrap">
      <h3 class="grow">Pull request</h3>
      <Button variant="primary" onclick={open} disabled={busy || ws.stale}>
        <GitPullRequest size={15}/> {busy ? 'Opening…' : 'Open pull request'}
      </Button>
    </div>
    <p>Pushes the approved tree to a new branch on {data.repository} and opens a draft PR.</p>
  {/if}
  {#if data?.replaced}<ReplacedDetails replaced={data.replaced}/>{/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
</section>

<style>
  .pull { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px }
  h3.grow { min-width: max-content }
  a { display: inline-flex; align-items: center; gap: 4px; color: var(--ink); font-weight: 600 }
  p.row { gap: 6px; align-items: center }
  code { color: var(--ink); font-size: 12px; user-select: all }
</style>
