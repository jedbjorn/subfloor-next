<script lang="ts">
  import { Button } from './lib/ui'
  import GitMerge from '@lucide/svelte/icons/git-merge'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import { heldMerge, type MergeView } from './merge'
  import type { PullWatch } from './prWatch'

  // "Merge when ready" for a PR the server opened, and taking it back until
  // the merge starts. The server merges only when the reviewed tree is the
  // PR head and checks allow it.
  let { runId, watch: given, compact = false, onchange }: {
    runId: string; watch?: PullWatch; compact?: boolean; onchange?: (merge: MergeView) => void
  } = $props()
  let watch = $derived(given ?? pullRequests.byRun[runId])
  let merge = $derived(watch?.merge)
  let mine = $derived(merge?.grant?.kind === 'pr')
  let busy = $state(false)
  let error = $state('')
  let show = $derived(!!watch && watch.state === 'open' && !!merge && !merge.merge && (!merge.grant || mine || !!heldMerge(merge)))

  async function act(revoke: boolean) {
    if (busy || !watch || !ws.project) return
    busy = true
    error = ''
    try {
      const path = '/projects/' + ws.project.id + '/pull-requests/' + watch.number + '/merge' + (revoke ? '/revoke' : '')
      const result = await api<{ merge: MergeView }>(path, revoke ? {} : { via: 'button', request_id: crypto.randomUUID() })
      pullRequests.setMerge(runId, result.merge)
      onchange?.(result.merge)
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

{#if show}
  {#if mine}
    <button class="link" disabled={busy || ws.stale} onclick={() => act(true)}>{busy ? 'Cancelling…' : 'Cancel merge'}</button>
  {:else if compact}
    <button class="link" disabled={busy || ws.stale} onclick={() => act(false)}><GitMerge size={13}/>{busy ? 'Saving…' : 'Merge when ready'}</button>
  {:else}
    <Button disabled={busy || ws.stale} onclick={() => act(false)}><GitMerge size={14}/> {busy ? 'Saving…' : 'Merge when ready'}</Button>
  {/if}
  {#if error}<span class="alert small" role="alert">{error}</span>{/if}
{/if}

<style>
  .link { display: inline-flex; align-items: center; justify-self: start; gap: 4px }
</style>
