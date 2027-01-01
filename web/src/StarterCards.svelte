<script lang="ts">
  import { active, type Role } from './api'
  import { models } from './models.svelte'
  import { nextLeads } from './nextLead.svelte'
  import { modelLine } from './nextModel'
  import { readySpecs, starterCards, type StarterCard, type StarterKey } from './starters'
  import { workspace as ws } from './workspace.svelte'
  import { QuickIcon } from './lib/ui'

  let { role, chosen, choose, disabled = false }: {
    role: Role; chosen?: StarterKey; choose: (card: StarterCard) => void; disabled?: boolean
  } = $props()
  let choices = $derived(starterCards(role, ws.project!.role === 'admin', ws.project!.mode !== 'solo', ws.data!.decision_clean_up))
  // The model that will really run, as under the message box.
  const next = nextLeads(() => choices.map(card => {
    const { expected, alternate, issue } = models.resolve(role, { workload: card.workload })
    return issue ? undefined : { primary: expected, fallback: alternate }
  }))
  let ready = $derived(readySpecs(ws.plan, active).length)
</script>

<div class="qs" role="group" aria-label="Quick starts">
  {#each choices as card, i (card.key)}
    {const now = $derived(card.opens === 'now')}
    {const dialog = $derived(typeof card.opens === 'object' && 'ask' in card.opens)}
    <button type="button" class="card qi-host" data-start={card.key} {disabled} onclick={() => choose(card)}
      aria-haspopup={dialog ? 'dialog' : undefined} aria-pressed={chosen === card.key || (now || dialog ? undefined : false)}
      title={(now ? 'Starts right away · ' : '') + (next.all[i]?.lead ? modelLine(next.all[i].lead) : next.all[i]?.stopped ?? models.resolve(role, { workload: card.workload }).issue ?? '')}>
      <QuickIcon name={card.key}/>
      <b>{card.label}</b>
      <small>{card.key !== 'start-sprint' ? card.line : ready ? ready + (ready === 1 ? ' spec ready.' : ' specs ready.') : 'No spec is ready yet.'}</small>
      {#if now}
        <span class="sr">Starts right away.</span>
        <span class="now" aria-hidden="true"><svg width="9" height="9" viewBox="0 0 24 24"><path d="M6 3.500v17L20 12Z"/></svg></span>
      {/if}
    </button>
  {/each}
</div>

<style>
  .qs { display: flex; justify-content: center; align-items: stretch; gap: 12px; text-align: left; min-width: 0 }
  .card {
    position: relative; flex: 0 1 236px; min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr); align-content: start; justify-items: start; justify-content: stretch; gap: 2px;
    padding: 16px 16px 15px; border: 1px solid var(--edge); border-radius: 14px; background: var(--panel); box-shadow: var(--lit), var(--lift-1); text-align: left;
    transition: transform .2s var(--ease-settle), border-color .18s var(--ease-out), box-shadow .2s var(--ease-out), background-color .18s var(--ease-out);
  }
  @media (hover: hover) { .card:hover:not(:disabled) { border-color: var(--faint); transform: translateY(-2px); box-shadow: var(--lit), var(--lift-2) } }
  .card:active:not(:disabled) { transform: none; box-shadow: var(--lit), var(--lift-1) }
  .card[aria-pressed=true] { border-color: var(--blue); background: var(--selection) }
  .card > :global(.qi) { margin-bottom: 11px }
  b { font-size: 14px; font-weight: 600; letter-spacing: -.005em; line-height: 1.35 }
  small { font-size: 12.5px; line-height: 1.4; color: var(--dim); font-weight: 420; white-space: normal }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap }
  /* A card that starts at once says so with a shape, not a sentence. */
  .now {
    position: absolute; top: 13px; right: 13px; width: 24px; height: 24px; border-radius: 50%; display: grid; place-items: center; color: var(--faint); border: 1px solid var(--line-2);
    transition: color .18s var(--ease-out), background-color .18s var(--ease-out), border-color .18s var(--ease-out);
  }
  .now svg { margin-left: 1.5px; fill: currentColor; stroke: currentColor; stroke-width: 2.4; stroke-linejoin: round }
  .card:is(:hover, :focus-visible):not(:disabled) .now { color: var(--on-blue); background: var(--blue); border-color: transparent }
  @media (max-width: 860px) {
    .qs { flex-direction: column; gap: 8px }
    .card { flex: none; grid-template-columns: 44px minmax(0, 1fr); column-gap: 14px; align-items: center; padding: 12px 14px; min-height: 68px }
    .card > :global(.qi) { grid-row: 1 / span 2; margin: 0; justify-self: center }
    b { align-self: end }
    small { grid-column: 2; align-self: start }
    .now { top: calc(50% - 12px) }
    .card:has(.now) { padding-right: 48px }
  }
  @media (prefers-reduced-motion: reduce) { .card:hover:not(:disabled) { transform: none } }
</style>
