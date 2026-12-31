<script lang="ts">
  // What was read of a pull request the host did not open: Dependabot's, or
  // one a person named in an earlier release.
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import type { Handoff } from './github'
  import GitHubResults from './GitHubResults.svelte'

  let { runId }: { runId: string } = $props()
  let data = $state.raw<Handoff>()
  let error = $state('')
  let receipts = $derived([data?.receipt, data?.previous].filter(r => !!r))

  $effect(() => {
    ws.receivedAt
    const controller = new AbortController()
    api<Handoff>('/runs/' + runId + '/github', undefined, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)]))
      .then(result => { if (!controller.signal.aborted) { data = result; error = '' } })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  const results = {
    match: 'PR tree, sole parent and base matched the approved result.',
    changed: 'The PR changed during the check.',
    base_moved: 'The PR base had moved.',
    wrong_parent: 'The PR head did not have the approved base as its one parent.',
    wrong_tree: 'PR files differed from the approved tree.',
    draft: 'This PR was a draft.',
    closed: 'This PR was closed.',
    merged: 'This PR had already merged.',
    fork: 'The PR branch was in another repository.',
    unavailable: 'This PR could not be read.',
    unconfirmed: 'This check was interrupted.',
  }
</script>

{#if error}<p class="alert" role="alert">{error}</p>{/if}
{#each receipts as receipt (receipt.id)}
  <section class="block" aria-label={'PR #' + receipt.number}>
    <h3><a href={'https://github.com/' + data!.settings.repository + '/pull/' + receipt.number}
      target="_blank" rel="noopener noreferrer">PR #{receipt.number} · {data!.settings.repository} <ExternalLink size={13}/></a></h3>
    <p>{results[receipt.result]} <time class="dim small">Checked {new Date(receipt.checked_ms).toLocaleString()}</time></p>
    {#if receipt.stale}<p class="warn">The PR or the CI settings changed after this check.</p>{/if}
    {#if receipt.head}<p class="small dim">PR head · <code>{receipt.head}</code></p>{/if}
    <GitHubResults result={receipt}/>
  </section>
{/each}

<style>
  .block { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px }
  time { display: inline-block }
  code { user-select: all }
</style>
