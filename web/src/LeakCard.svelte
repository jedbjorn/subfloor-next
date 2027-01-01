<script lang="ts">
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import { api, message, timestamp } from './api'
  import { attention } from './attention.svelte'
  import { leakAdvice, leakSettled, leakTitle, type Leak } from './releaseAudit'
  import { Button, Card, Status } from './lib/ui'
  import { workspace as ws } from './workspace.svelte'

  // Something a public repository shows and should not: its kind and places,
  // and what to do. The value itself is never here. `project`: say whose it is.
  let { leak, project = false, onchange }: {
    leak: Leak; project?: boolean; onchange?: (leak: Leak) => void
  } = $props()
  let busy = $state('')
  let error = $state('')
  let open = $derived(leak.status === 'open' && !leak.harmless)
  let more = $derived(leak.count - leak.places.length)

  async function settle(how: 'done' | 'not-a-leak') {
    if (busy) return
    busy = how
    error = ''
    try {
      const saved = await api<{ finding: Leak }>('/leaks/' + leak.id + '/' + how, {})
      onchange?.(saved.finding)
      attention.refresh(true)
      await ws.refresh()
    } catch (e) { error = message(e) }
    finally { busy = '' }
  }
</script>

{#snippet where(place: Leak['places'][number])}
  <code>{place.place}{place.line ? ':' + place.line : ''}</code>
  {#if place.link}<a href={place.link} target="_blank" rel="noopener noreferrer">{place.commit ?? 'Open'}<ExternalLink size={12}/></a>{/if}
{/snippet}

<Card as="article" class={['item', 'leak', { open }]}>
  {#if project}
    <div class="row wrap meta small dim">
      <span class="row source"><FolderGit2 size={14}/><strong>{leak.project_name}</strong></span>
      <time datetime={new Date(leak.at * 1000).toISOString()}>{timestamp(new Date(leak.at * 1000).toISOString())}</time>
    </div>
  {/if}
  <h4 class="row">
    <Status state={open ? 'blocked' : 'done'} label={open ? 'Public leak' : 'Settled'} size="dense" decorative/>
    <span>{leakTitle(leak)}</span>
  </h4>
  {#if leak.places.length}<p class="small where">{@render where(leak.places[0])}</p>{/if}
  {#if leak.count > 1}
    <details>
      <summary class="small dim">{leak.count} places</summary>
      <ul class="small">
        {#each leak.places.slice(1) as place, i (i)}<li class="where">{@render where(place)}</li>{/each}
        {#if more > 0}<li class="dim">and {more} more</li>{/if}
      </ul>
    </details>
  {/if}
  {#if leak.why}<p class="small">{leak.why}</p>{/if}
  {#if open}{#each leakAdvice(leak) as text}<p class="small dim">{text}</p>{/each}{/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
  {#if leak.status !== 'open'}
    <p class="small dim">{leakSettled(leak)}</p>
  {:else if open && leak.can_settle}
    <div class="row wrap actions">
      <Button size="sm" disabled={!!busy || ws.stale} onclick={() => settle('done')}>{busy === 'done' ? 'Saving…' : 'Done'}</Button>
      {#if !leak.vault}
        <Button size="sm" variant="quiet" title="Later audits and the check before GitHub let it through" disabled={!!busy || ws.stale}
          onclick={() => settle('not-a-leak')}>{busy === 'not-a-leak' ? 'Saving…' : 'Not a leak'}</Button>
      {/if}
    </div>
  {/if}
</Card>

<style>
  :global(.item.leak.open) { border-color: color-mix(in srgb, var(--red) 45%, var(--panel)) }
  :global(.item.leak) { padding: 12px 14px 8px }
  :global(.item.leak) h4 { margin: 0 0 3px; color: var(--ink); font-size: 13.5px; gap: 7px; align-items: center; font-weight: 550 }
  p { margin: 4px 0; overflow-wrap: anywhere }
  .where { display: flex; flex-wrap: wrap; gap: 2px 10px; align-items: baseline }
  code { font-size: 12px; color: var(--ink); overflow-wrap: anywhere }
  a { display: inline-flex; align-items: center; gap: 4px; color: var(--ink) }
  summary { cursor: pointer; min-height: 28px; display: flex; align-items: center }
  ul { list-style: none; margin: 2px 0 4px; padding: 0; display: grid; gap: 4px }
  .actions { gap: 8px; margin-top: 6px }
</style>
