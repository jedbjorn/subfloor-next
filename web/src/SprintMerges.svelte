<script lang="ts">
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'

  // Pause merges on a running sprint, or allow them again: whether its
  // PR merges without a click once it is approved and verified. Shown to whoever may change it.
  // Once the PR itself waits, merging it is one button, on the PR.
  type State = { allowed: boolean; can_change: boolean }
  let { run, merging = false }: { run: string; merging?: boolean } = $props()
  let data = $state.raw<State>()
  let busy = $state(false)
  let error = $state('')

  $effect(() => {
    ws.receivedAt
    if (busy) return
    const controller = new AbortController()
    api<State>('/runs/' + run + '/merges', undefined, controller.signal)
      .then(result => { if (!controller.signal.aborted) data = result })
      .catch(() => {})
    return () => controller.abort()
  })

  async function set(allow: boolean) {
    if (busy) return
    busy = true
    error = ''
    try {
      data = await api<State>('/runs/' + run + '/merges', { allow })
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

{#if data?.can_change && (data.allowed || !merging)}
  <button class="link" disabled={busy || ws.stale} onclick={() => set(!data!.allowed)}
    title={data.allowed ? 'The finished PR merges when its checks pass' : 'The finished PR waits for you'}>
    {data.allowed ? 'Pause merges' : 'Allow merges'}
  </button>
  {#if error}<span class="alert small" role="alert">{error}</span>{/if}
{/if}
