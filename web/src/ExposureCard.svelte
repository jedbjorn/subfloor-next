<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import Server from '@lucide/svelte/icons/server'
  import { message, timestamp, type Exposure } from './api'
  import KeyLink from './KeyLink.svelte'
  import { Card, Status } from './lib/ui'
  import { exposures } from './exposure.svelte'
  import { directionLabels, handledLine, headline, placeName, rotateRoute, seenCount } from './exposure'
  import { workspace as ws } from './workspace.svelte'

  // One exposure finding: red until handled; a vault key's card goes
  // straight to that entry's Rotate.
  let { finding, onrotate }: { finding: Exposure; onrotate?: () => void } = $props()
  let busy = $state(false)
  let error = $state('')
  let rotate = $derived(rotateRoute(finding))
  let open = $derived(finding.status === 'open')
  let count = $derived(seenCount(finding))

  async function handle() {
    busy = true
    error = ''
    try {
      await exposures.handle(finding.id)
      await ws.refresh()
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }

  function goRotate() {
    if (!rotate) return
    onrotate?.()
    ws.navigate(rotate)
  }
</script>

<Card as="article" class={['item', 'exposure', { handled: !open }]}>
  <div class="row wrap meta small dim">
    <span class="row source">
      {#if finding.project_name}<FolderGit2 size={14}/><strong>{finding.project_name}</strong>
      {:else}<Server size={14}/><strong>Server</strong>{/if}
    </span>
    <span class="row">
      {#if count}<span>{count}</span>{/if}
      <time datetime={finding.last_seen} title={'First ' + timestamp(finding.first_seen, true) + ' · last ' + timestamp(finding.last_seen, true)}>{timestamp(finding.last_seen)}</time>
    </span>
  </div>
  <h4 class="row">
    <Status state={open ? 'blocked' : 'done'} label={open ? 'Secret exposed' : handledLine(finding)} size="dense" decorative/>
    <span>{headline(finding)}</span>
  </h4>
  {#if finding.places.length > 1 || finding.kind === 'vault'}
    <details>
      <summary class="small dim">{finding.places.length === 1 ? '1 place' : finding.places.length + ' places'}</summary>
      <ul class="small dim">
        {#each finding.places as place, i (i)}
          <li>{placeName(place)} · {directionLabels[place.direction]}{place.detail ? ' · ' + place.detail : ''} · {timestamp(new Date(place.at * 1000).toISOString())}</li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if open && rotate && finding.key_page}
    <p class="small dim">Delete the old key at <KeyLink page={finding.key_page} inline>{finding.key_page.at}</KeyLink> too.</p>
  {/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
  <div class="row actions">
    {#if open}
      {#if rotate}
        <button class="link open" onclick={goRotate}>Rotate <ArrowRight size={14}/></button>
      {/if}
      <button class="link aside" disabled={busy} onclick={handle}>{busy ? 'Saving…' : 'Mark handled'}</button>
    {:else}
      <span class="small dim">{handledLine(finding)}{finding.handled_at ? ' · ' + timestamp(finding.handled_at) : ''}</span>
    {/if}
  </div>
</Card>

<style>
  :global(.item.exposure) { border-color: color-mix(in srgb, var(--red) 45%, var(--panel)) }
  :global(.item.exposure.handled) { border-color: var(--line); opacity: .8 }
  :global(.item.exposure) h4 { gap: 7px; align-items: flex-start; font-weight: 550 }
  :global(.item.exposure.handled) h4 { color: var(--dim); font-weight: 450 }
  details { margin: 2px 0 4px }
  summary { cursor: pointer; min-height: 28px; display: flex; align-items: center }
  ul { margin: 2px 0 4px; padding-left: 18px; display: grid; gap: 3px }
</style>
