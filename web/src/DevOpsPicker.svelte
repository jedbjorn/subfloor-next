<script lang="ts">
  import { untrack } from 'svelte'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import LeadFields from './LeadFields.svelte'
  import { choiceIssue } from './leadChoices'
  import { models, describeLead, type Lead, type Provider } from './models.svelte'

  let { current, saved, saving, apply, close }: {
    current: Lead; saved: Lead; saving: boolean; apply: (choice: Lead, save: boolean) => void; close: () => void
  } = $props()
  let provider = $state<Provider>(untrack(() => current.provider))
  let model = $state(untrack(() => current.model ?? ''))
  let effort = $state(untrack(() => current.effort ?? ''))
  let save = $state(untrack(() => saving))
  let issue = $derived(choiceIssue(provider, model, effort, models.host(provider)))
</script>

<Dialog title="DevOps model" {close}>
  {#snippet actions()}<HelpLink page="models" section="history-and-provider-changes"/>{/snippet}
  <div class="fields">
    <div class="small dim">New chats · {describeLead(saved)}</div>
    <LeadFields role="OPS" search bind:provider bind:model bind:effort inherited={models.host(provider)} source="the server"/>
    {#if issue}<p class="small warn" role="status">{issue}</p>{/if}
    <p class="small dim">Your next send shares recent chat history.</p>
    <label class="row"><input type="checkbox" bind:checked={save}/> Also use for new DevOps chats</label>
    <div class="actions">
      <button class="btn" onclick={() => apply(saved, false)}>Use default</button>
      <button class="btn primary" disabled={!!issue} onclick={() => apply({ provider, model: model.trim() || null, effort: effort || null }, save)}>Apply to chat</button>
    </div>
  </div>
</Dialog>

<style>
  .fields { gap: 10px; overflow-wrap: anywhere }
  input { width: 15px; height: 15px; margin: 0; accent-color: var(--accent) }
  label { font-size: 13px; cursor: pointer }
</style>
