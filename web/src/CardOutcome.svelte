<script lang="ts">
  import { api, message, type DeliveryCard } from './api'
  import { featureLabel } from './references'
  import { openFeature } from './planView'
  import { workspace as ws } from './workspace.svelte'
  import CardWaitLink from './CardWaitLink.svelte'
  import { Button, Status } from './lib/ui'

  // What approved work meant for its Roadmap card. Once the whole spec is built
  // the next release ships it, or it says what it waits for. In a project without releases the person is
  // asked here, once: ship it, or keep it open for verification.
  let { run, card, name }: {
    run: string
    card: DeliveryCard
    /** The link to the card. None where a heading above already names it. */
    name?: string
  } = $props()
  let busy = $state('')
  let error = $state('')
  let label = $derived(featureLabel(card.feature))

  async function answer(choice: 'ship' | 'keep') {
    if (busy) return
    busy = choice
    error = ''
    try {
      await api('/runs/' + run + '/card', { choice }, AbortSignal.timeout(15000))
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = ''
    }
  }
</script>

<div class="outcome small" role="group" aria-label="Roadmap card">
  {#if name}<button class="link" onclick={() => openFeature(card.feature.id)}>{name}</button>{/if}
  {#if card.state === 'asked'}
    <p>The whole spec is built. Ship it, or keep it open for verification?</p>
  {:else if card.state === 'shipped'}
    <Status state="done" label={card.release ? 'Shipped in ' + card.release : 'Shipped'} size="dense" written/>
  {:else if card.state === 'kept'}
    <Status state="waiting" label="Awaiting verification" size="dense" written/>
  {:else if card.state === 'built'}
    <Status state="waiting" label={card.waits?.text ?? 'Ships with the next release'} size="dense" written/>
    <CardWaitLink wait={card.waits}/>
  {:else}
    <p>Stays open.{card.release ? ' Built part is in ' + card.release + '.' : ''} Left: {card.left}</p>
  {/if}
  {#if card.pull_request && card.pull_request.url !== card.waits?.url}
    <p class="dim"><a href={card.pull_request.url} target="_blank" rel="noopener noreferrer">PR #{card.pull_request.number}</a> is still open.</p>
  {/if}
  {#if card.state === 'asked'}
    <div class="row wrap answers">
      <Button size="sm" disabled={!!busy || ws.stale} aria-label={'Ship ' + label} onclick={() => answer('ship')}>{busy === 'ship' ? 'Shipping…' : 'Ship it'}</Button>
      <Button size="sm" variant="quiet" disabled={!!busy || ws.stale} aria-label={'Keep ' + label + ' open'} onclick={() => answer('keep')}>{busy === 'keep' ? 'Saving…' : 'Keep open'}</Button>
    </div>
  {/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
</div>

<style>
  .outcome { display: grid; grid-template-columns: minmax(0,1fr); justify-items: start; gap: 5px; overflow-wrap: anywhere }
  .outcome .link { white-space: normal; text-align: left; overflow-wrap: anywhere }
  .outcome a { color: var(--accent) }
  .outcome :global(a), .outcome :global(button.link), .answers { position: relative; z-index: 1 }
  .answers { gap: 6px }
  @media (max-width: 600px) { .answers :global(.btn) { min-height: 40px } }
</style>
