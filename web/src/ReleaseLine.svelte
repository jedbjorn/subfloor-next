<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import { releaseStates } from './releases'
  import ReleaseActions from './ReleaseActions.svelte'
  import { Status } from './lib/ui'

  // One line while a release is under way, or did not finish. Settings → Releases has the rest.
  let release = $derived(ws.data?.release)
</script>

{#if release}
  <div class="release row wrap small" role="group" aria-label="Release">
    <span class="grow" role="status">
      <Status state={releaseStates[release.status]} size="dense" decorative/>
      <button class="link" onclick={() => ws.navigate({ tab: 'Settings', settings: 'releases', preset: undefined })}>Release {release.version}</button>
      · {release.line}
    </span>
    <ReleaseActions {release}/>
  </div>
{/if}

<style>
  .release { gap: 6px 10px; padding: 5px var(--gutter); background: var(--panel); border-bottom: 1px solid var(--line); color: var(--ink) }
  .grow { min-width: min(100%, 220px); overflow-wrap: anywhere }
  .grow :global(.st), .grow :global(.sig) { margin-right: 6px; vertical-align: -2px }
</style>
