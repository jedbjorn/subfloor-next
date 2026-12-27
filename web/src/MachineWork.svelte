<script lang="ts">
  import { Status } from './lib/ui'
  import { linkState, packState } from './statusMap'
  import { packStatus, type Assignments, type Pack, type ServerMachine } from './environments'
  import { workspace as ws } from './workspace.svelte'

  let { machine, summary = false, catalog, now = Date.now() }: {
    machine: ServerMachine; summary?: boolean; catalog?: Pack[]; now?: number
  } = $props()

  function addons(project: string) {
    ws.navigate({ project, tab: 'Admin', admin: 'Add-ons', target: machine.id,
      conversation: undefined, draft: undefined, context: undefined, stream: undefined })
  }
</script>

{#snippet counts(work: Assignments)}
  <td class={{busy: work.in_flight}}>{work.in_flight}</td>
  <td class={{busy: work.queued}}>{work.queued}</td>
  <td class={{busy: work.follow_ups}}>{work.follow_ups}</td>
{/snippet}

<table aria-label={'Subfloor assignments on ' + machine.name}>
  <thead>
    <tr>
      <th scope="col">Project</th>
      <th scope="col">In flight</th>
      <th scope="col">Queued</th>
      <th scope="col">Follow-ups</th>
    </tr>
  </thead>
  <tbody>
    <tr class="total">
      <th scope="row"><div class="row wrap">All projects <small>{machine.selected} selected for dev</small></div></th>
      {@render counts(machine)}
    </tr>
    {#if !summary}
      {#each machine.projects as p (p.id)}
        <tr>
          <th scope="row">
            <div class="row wrap">
              {p.name}
              {#if !machine.box || p.active}
                <small><Status state={linkState(p.attached || p.active)} label={p.active ? 'Selected for dev' : p.attached ? 'Attached' : 'Detached'} size="dense" written/></small>
              {/if}
              {#if catalog && p.attached && p.packs.length}
                <button class="link" aria-label={'Add-ons for ' + p.name + ' on ' + machine.name} onclick={() => addons(p.id)}>Add-ons</button>
              {/if}
            </div>
            {#if catalog && p.attached && p.packs.length}
              <div class="row wrap packs">
                {#each p.packs as id}
                  {const status = $derived(packStatus(machine, p, id, now))}
                  <small title={status.detail} class="fact">
                    <Status state={packState(status)} label={status.label} size="dense" decorative/>
                    {catalog.find(pack => pack.id === id)?.name ?? id}{id === 'revit' && p.revit_year ? ' ' + p.revit_year : ''} v{p.pack_versions[id]} · {status.label}
                  </small>
                {/each}
              </div>
            {/if}
          </th>
          {@render counts(p)}
        </tr>
      {:else}
        <tr><td class="dim" colspan="4">{machine.box ? 'Shared by all projects' : 'No projects attached'}</td></tr>
      {/each}
    {/if}
  </tbody>
</table>

<style>
  table { width: 100%; table-layout: fixed; border-spacing: 0; font-size: 13px; overflow-wrap: anywhere }
  thead th:not(:first-child) { width: 16% }
  th, td { padding: 6px 8px; text-align: center; border-bottom: 1px solid var(--line); font-weight: 500 }
  th:first-child, td:first-child { text-align: left }
  td { font-variant-numeric: tabular-nums; color: var(--dim) }
  .busy { color: var(--amber); font-weight: 650 }
  thead th, small { font-size: 12px; font-weight: 460 }
  thead th, small:not(.warn, .accent, .good) { color: var(--dim) }
  .total { background: var(--canvas) }
  .row { row-gap: 0 }
  .packs { margin-top: 3px; column-gap: 15px }
  @media (max-width: 560px) {
    table { font-size: 12px }
    th, td { padding: 6px 3px }
    thead th:not(:first-child) { width: 20% }
    thead th, small { font-size: 11px }
    small { flex-basis: 100% }
  }
</style>
