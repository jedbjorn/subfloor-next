<script lang="ts">
  import { message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { act, type Release } from './releases'
  import { Button, Stop } from './lib/ui'

  // What a person can do with one release: publish what waits, let a failed one go on, stop it.
  let { release }: { release: Release } = $props()
  let busy = $state(false)
  let error = $state('')

  async function go(action: 'stop' | 'continue' | 'publish') {
    if (busy) return
    busy = true
    error = ''
    try {
      await act(release.id, action)
      await ws.refresh()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

{#if release.can.publish}
  <Button size="sm" variant="primary" disabled={busy || ws.stale} onclick={() => go('publish')}>Publish</Button>
{/if}
{#if release.can.continue}
  <Button size="sm" disabled={busy || ws.stale} onclick={() => go('continue')}>Try again</Button>
{/if}
{#if release.can.clean_up}
  <Button size="sm" variant="quiet" title="Take back its draft and forget its files" disabled={busy || ws.stale} onclick={() => go('stop')}>Clean up</Button>
{/if}
{#if release.can.stop}
  <Stop label="Stop" aria-label={'Stop release ' + release.version} disabled={busy || ws.stale} onclick={() => go('stop')}/>
{/if}
{#if error}<span class="alert small" role="alert">{error}</span>{/if}
