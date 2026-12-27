<script lang="ts">
  import { onDestroy } from 'svelte'
  import { api, message } from './api'
  import { describe, type ActivityPage, type State } from './activitySignals'
  import { attention } from './attention.svelte'

  let { project, state: group, revision, total, first, container }: {
    project: string; state: State; revision: string; total: number; first: string[]; container?: HTMLElement
  } = $props()
  let offset = $state(0)
  let page = $state.raw<string[]>([])
  let lines = $derived(offset === 0 ? first : page)
  let loading = $state(false)
  let error = $state('')
  const controller = new AbortController()
  onDestroy(() => controller.abort())

  async function move(to: number) {
    if (loading || to < 0 || to >= total) return
    loading = true
    error = ''
    try {
      if (to) {
        const path = '/projects/' + project + '/activity?state=' + group + '&offset=' + to
        const result = await api<ActivityPage | null>(path, undefined,
          AbortSignal.any([controller.signal, AbortSignal.timeout(15_000)]))
        if (controller.signal.aborted) return
        if (!result || result.revision !== revision || result.total !== total) {
          // A private update won the race. Never join different snapshots.
          attention.refresh(true)
          return
        }
        page = result.items.map(item => describe(group, item))
      } else page = []
      offset = to
      if (container) container.scrollTop = 0
    } catch (e) {
      if (!controller.signal.aborted) error = message(e)
    } finally { loading = false }
  }
</script>

<div class="pager" aria-busy={loading}>
  <button class="link" aria-disabled={loading || offset === 0} onclick={() => move(offset - first.length)}>Previous</button>
  <span role="status">{loading ? 'Loading…' : (offset + 1) + '–' + (offset + lines.length) + ' of ' + total}</span>
  <button class="link" aria-disabled={loading || offset + lines.length >= total} onclick={() => move(offset + first.length)}>Next</button>
</div>
{#if error}<p class="bad" role="alert">{error}</p>{/if}
<ol start={offset + 1}>
  {#each lines as line}<li>{line}</li>{/each}
</ol>

<style>
  .pager {
    display: flex; justify-content: space-between; align-items: center; gap: 6px;
    position: sticky; top: -6px; background: var(--raised); border-bottom: 1px solid var(--line); font-size: 12px;
  }
  .pager button { min-height: 34px; font-size: inherit }
  .pager [aria-disabled=true] { color: var(--dim); cursor: default }
  ol { padding-left: 32px; margin: 0 }
  li { padding: 5px 0 }
  li + li { border-top: 1px solid var(--line) }
</style>
