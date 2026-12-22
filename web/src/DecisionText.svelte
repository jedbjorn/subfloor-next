<script lang="ts">
  import Markdown from './Markdown.svelte'
  import { rulingText } from './planning'
  import type { DecisionSubmission } from './records'
  import DecisionFiling from './DecisionFiling.svelte'

  // What a tap would accept: the text under its title, the person's own words and how it is filed.
  let { title, decision }: { title: string; decision: DecisionSubmission } = $props()
  let text = $derived(decision.body ? rulingText({ title, body: decision.body }) : '')
</script>

<div class="decision-text small">
  {#if text}<div class="body"><Markdown {text}/></div>{/if}
  {#if decision.words}<p class="dim">You said: “{decision.words}”</p>{/if}
  <DecisionFiling filing={decision}/>
</div>

<style>
  .decision-text { display: grid; gap: 4px; overflow-wrap: anywhere; font-weight: 400 }
  .body { max-height: 220px; overflow: auto }
</style>
