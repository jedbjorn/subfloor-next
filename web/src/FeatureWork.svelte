<script lang="ts">
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import Play from '@lucide/svelte/icons/play'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import { workspace as ws } from './workspace.svelte'
  import { timestamp } from './api'
  import { featureScope, type Feature } from './planning'
  import { featureLabel } from './references'
  import { workLabel } from './delivery'
  import Status from './Status.svelte'
  import StartSprint from './StartSprint.svelte'
  import HelpLink from './HelpLink.svelte'
  let { feature }: {feature:Feature} = $props()
  let sprint = $state(false)
  let team = $derived(ws.project!.mode === 'team')
  let turns = $derived(ws.plan.runs.filter(r => r.feature_id === feature.id))
</script>

<section>
  <div class="row wrap">
    <h3 class="grow">Work on this feature</h3>
    <button type="button" class="btn" onclick={() => ws.newChat('DEV', feature.id)}><MessagesSquare size={14}/> Chat with DEV</button>
    {#if team}
      <button type="button" class="btn" onclick={() => ws.newChat('PLN', feature.id)}>Plan with PLN</button>
      <button type="button" class="btn primary" onclick={() => sprint = true}><Play size={14}/> Start sprint</button>
    {/if}
  </div>
  <p class="dim small">
    {#if team}
      Chat shortcut · <code>sprint. feature {feature.number}. go</code>
      <HelpLink page="delivery" section="start-a-sprint-from-chat" label="Sprint docs"/>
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
      <Status status={turn.status}/>{timestamp(turn.created_at,true)}<ArrowUpRight size={14}/>
    </button>
  {/each}
</section>
{#if sprint}
  <StartSprint featureId={feature.id} initialScope={featureScope(feature)}
    initialCriteria={feature.criteria} close={() => sprint = false}/>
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
