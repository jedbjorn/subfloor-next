<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import { adminViews } from './environments'
  import { attention } from './attention.svelte'
  import { serverLabel } from './attention'
  import Badge from './Badge.svelte'
</script>

<div class="page-tools">
  <div class={['segments', { local: ws.data!.can_maintain }]} role="group" aria-label="Project admin sections">
    {#each adminViews as item}
      {#if item === 'Maintenance' ? ws.data!.can_maintain : ws.data!.is_owner || (item !== 'Server' && item !== 'Import from v1')}
        <button class={{ wide: item === 'Import from v1' }} aria-pressed={(ws.route.admin ?? 'Environments') === item}
          onclick={() => ws.navigate({ admin: item, target: undefined })}>{item}{#if item === 'Server' && attention.levels.server !== 'none'}
          <Badge kind="settings" size="inline" level={attention.levels.server} label={serverLabel(attention.items)}/>{/if}</button>
      {/if}
    {/each}
  </div>
</div>

<style>
  .segments { flex-wrap: wrap }
  @media (max-width: 760px) {
    .segments { width: 100%; display: grid; grid-template-columns: repeat(3,minmax(0,1fr)) }
    .segments button { font-size: 11.5px; padding: 8px 0 }
    .wide { grid-column: 1 / -1 }
    .local .wide { grid-column-start: 2 }
  }
  @media (max-width: 360px) {
    .segments { grid-template-columns: repeat(2,minmax(0,1fr)) }
  }
</style>
