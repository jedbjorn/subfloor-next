<script lang="ts">
  // The models behind a first choice, in the order they are tried: any
  // provider, the same one too.
  import ArrowUp from '@lucide/svelte/icons/arrow-up'
  import Plus from '@lucide/svelte/icons/plus'
  import X from '@lucide/svelte/icons/x'
  import type { Role } from './api'
  import LeadFields from './LeadFields.svelte'
  import { models, type Provider } from './models.svelte'
  import type { ChosenLead } from './leadChoices'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Checkbox } from './lib/ui'

  let { role, leads = $bindable(), unknown = $bindable(), first, inherit = false }: {
    role: Role; leads: ChosenLead[]; unknown: boolean
    /** The provider of the model they stand behind. */
    first: Provider
    /** An empty model means the host's own default. */
    inherit?: boolean
  } = $props()

  function add() {
    const last = leads.at(-1)?.provider ?? first
    leads.push({ provider: last === 'claude' ? 'codex' : 'claude', model: '', effort: '' })
  }
  function raise(at: number) {
    leads.splice(at - 1, 2, leads[at], leads[at - 1])
  }
</script>

<div class="fallbacks">
  <p class="small dim">{leads.length ? 'Tried in this order' : 'Without a fallback it stops'} at {ws.data?.reserve ?? 90}% usage, or when a model is not available.</p>
  {#each leads as lead, i}
    {const name = $derived(i ? 'Fallback ' + (i + 1) : 'Fallback')}
    <section aria-label={name}>
      <div class="row">
        <h4 class="grow">{name}</h4>
        {#if i}<Button round size="sm" type="button" aria-label={'Move ' + name.toLowerCase() + ' up'} title="Move up" onclick={() => raise(i)}><ArrowUp size={14}/></Button>{/if}
        <Button round size="sm" type="button" aria-label={'Remove ' + name.toLowerCase()} title="Remove" onclick={() => leads.splice(i, 1)}><X size={14}/></Button>
      </div>
      <LeadFields {role} alternate={name} bind:provider={lead.provider} bind:model={lead.model} bind:effort={lead.effort}
        inherited={inherit ? models.host(lead.provider) : undefined} source="the host"/>
    </section>
  {/each}
  <div><Button size="sm" type="button" onclick={add}><Plus size={14}/> Add fallback</Button></div>
  {#if leads.some(l => l.provider !== 'opencode')}
    <Checkbox bind:checked={unknown}>Use a fallback when its usage is unknown</Checkbox>
  {/if}
</div>

<style>
  .fallbacks { display: grid; grid-template-columns: minmax(0,1fr); gap: 12px; padding-block: 14px; border-block: 1px solid var(--line) }
  section { display: grid; grid-template-columns: minmax(0,1fr); gap: 8px; border-left: 2px solid var(--line); padding-left: 12px }
  h4 { font-size: 13px; font-weight: 580 }
</style>
