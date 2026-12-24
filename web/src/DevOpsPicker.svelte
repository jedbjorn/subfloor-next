<script lang="ts">
  import { untrack } from 'svelte'
  import Dialog from './Dialog.svelte'
  import LeadFields from './LeadFields.svelte'
  import { choiceIssue } from './leadChoices'
  import { behind, models, describeLead, type Fallback, type Lead, type Provider } from './models.svelte'
  import NextReason from './NextReason.svelte'
  import type { Next } from './nextModel'
  import { Button, Checkbox } from './lib/ui'

  // `standard` is the role's default, where the server has one.
  let { current, next, saved, own, standard, saving, keep = true, apply, close }: {
    current?: Lead; next?: Next; saved: Lead | null; own: boolean; standard?: { lead: Lead | null; fallback: Fallback | null }; saving: boolean
    /** The choice can be kept for new chats: the server owner's only. */
    keep?: boolean
    apply: (choice: Lead | undefined, save: boolean) => void; close: () => void
  } = $props()
  let provider = $state<Provider>(untrack(() => current?.provider ?? 'claude'))
  let model = $state(untrack(() => current?.model ?? ''))
  let effort = $state(untrack(() => current?.effort ?? ''))
  let save = $state(untrack(() => saving))
  let issue = $derived(choiceIssue(provider, model, effort, models.host(provider)) ?? models.issue(provider, model))
</script>

<Dialog title="DevOps model" {close}>
  <div class="fields">
    <div class="small dim">
      <NextReason {next}/>
      {#if saved && (own || !standard)}<div>New chats · {describeLead(saved)}</div>{/if}
      {#if standard?.lead}
        <div>Default · {describeLead(standard.lead)}</div>
        {#if standard.fallback}<div>Then {behind(standard.fallback).join(', ')}</div>{/if}
      {/if}
    </div>
    <LeadFields role="OPS" search bind:provider bind:model bind:effort inherited={models.host(provider)} source="the server"/>
    {#if issue}<p class="small warn" role="status">{issue}</p>{/if}
    <p class="small dim">Your next send shares recent chat history.</p>
    {#if keep}<Checkbox bind:checked={save}>Also use for new DevOps chats</Checkbox>{/if}
    <div class="actions">
      <Button disabled={standard ? !standard.lead : !saved} onclick={() => standard ? apply(undefined, save) : apply(saved!, false)}>Use default</Button>
      <Button variant="primary" disabled={!!issue} onclick={() => apply({ provider, model: model.trim() || null, effort: effort || null }, save)}>Apply to chat</Button>
    </div>
  </div>
</Dialog>

<style>
  .fields { gap: 10px; overflow-wrap: anywhere }
</style>
