<script lang="ts">
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import Play from '@lucide/svelte/icons/play'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import { workspace as ws } from './workspace.svelte'
  import { timestamp } from './api'
  import { activeDocument, featureScope, type Feature } from './planning'
  import { featureLabel } from './references'
  import { workLabel } from './delivery'
  import { miniSprintDraft } from './drafts'
  import RunStatus from './RunStatus.svelte'
  import LaunchForm from './LaunchForm.svelte'
  import { launchKinds, type LaunchKind } from './launchOptions'
  import { Button } from './lib/ui'
  let { feature }: {feature:Feature} = $props()
  let start = $state(false)
  let team = $derived(ws.project!.mode !== 'solo')
  let kind = $derived<LaunchKind>(team ? 'sprint' : 'mini-sprint')
  function begin() {
    if (team) start = true
    else miniSprintDraft(feature)
  }
  // Without either there is something to decide first. A nudge: both stay.
  let agreed = $derived((feature.has_criteria ?? !!feature.criteria?.trim()) ||
    ws.plan.docs.some(d => d.feature_id === feature.id && d.kind === 'spec' && activeDocument(d)))
  let turns = $derived(ws.plan.runs.filter(r => r.feature_id === feature.id))
</script>

<section>
  <div class="row wrap">
    <h3 class="grow">Work on this feature</h3>
    <Button type="button" onclick={() => ws.askNewChat('DEV', feature.id)}><MessagesSquare size={14}/> Chat with DEV</Button>
    <Button type="button" variant={agreed ? undefined : 'primary'} onclick={() => ws.askNewChat('PLN', feature.id)}>Plan with PLN</Button>
    <Button type="button" variant={agreed ? 'primary' : undefined} onclick={begin}><Play size={14}/> {launchKinds[kind].start}</Button>
  </div>
  <p class="dim small">
    {#if !agreed}
      No spec yet. Plan it first, or start it as it is.
    {:else if team}
      Chat shortcut · <code>sprint. feature {feature.number}. go</code>
    {:else}
      Chats use the saved scope, criteria and active specs.
    {/if}
  </p>
  {#if turns.length}<h4 class="dim small">Your private chats</h4>{/if}
  {#each turns.slice(0,6) as turn}
    <button type="button" class="turn row" onclick={() => ws.openThread(turn.conversation_id, turn.kind === 'ask' ? undefined : turn.id)}>
      <span class="grow">
        <b>{workLabel(turn)}</b>
        {#if turn.feature_ref && turn.feature_ref.title !== feature.title}
          <span>At launch · {featureLabel(turn.feature_ref)}</span>
        {/if}
      </span>
      <RunStatus status={turn.status} embedded/>{timestamp(turn.created_at,true)}<ArrowUpRight size={14}/>
    </button>
  {/each}
</section>
{#if start}
  <LaunchForm {kind} featureId={feature.id} initialScope={featureScope(feature)}
    initialCriteria={feature.criteria} close={() => start = false}/>
{/if}

<style>
  section { border-top: 1px solid var(--line); padding-top: 14px }
  p { margin: 8px 0 }
  code { color: var(--ink) }
  .turn { width: 100%; padding: 6px; font-size: 12px; color: var(--dim); border-radius: 6px }
  .turn:hover { background: var(--hover) }
  .turn .grow { display: grid; text-align: left; overflow-wrap: anywhere }
  b { color: var(--ink) }
  @media (max-width: 460px) {
    .turn { flex-wrap: wrap }
    .turn .grow { flex-basis: 100% }
  }
  @media (max-width: 550px) { h3.grow { flex-basis: 100% } }
</style>
