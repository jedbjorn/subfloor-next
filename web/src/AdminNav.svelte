<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import { adminViews } from './environments'
  import { attention } from './attention.svelte'
  import { serverLabel } from './attention'
  import Badge from './Badge.svelte'
  import { NavItem, Tabs } from './lib/ui'
</script>

<div class="page-tools">
  <Tabs label="Project admin sections">
    {#each adminViews as item}
      {#if item === 'Maintenance' ? ws.data!.can_maintain : ws.data!.is_owner || (item !== 'Server' && item !== 'Import from v1')}
        <NavItem pressed={(ws.route.admin ?? 'Environments') === item}
          onclick={() => ws.navigate({ admin: item, target: undefined })}>{item}{#if item === 'Server' && attention.levels.server !== 'none'}
          <Badge kind="settings" size="inline" level={attention.levels.server} label={serverLabel(attention.items)}/>{/if}</NavItem>
      {/if}
    {/each}
  </Tabs>
</div>
