<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import Server from '@lucide/svelte/icons/server'
  import { message, timestamp, type Exposure } from './api'
  import KeyLink from './KeyLink.svelte'
  import { Button, Card, Status } from './lib/ui'
  import { attention } from './attention.svelte'
  import { exposures } from './exposure.svelte'
  import { chatRoute, directionLabels, handledLine, headline, hiddenLength, placeName, rotateRoute, seenCount } from './exposure'
  import { ops } from './ops.svelte'
  import { workspace as ws } from './workspace.svelte'

  // One exposure finding: red until handled; a vault key's card goes
  // straight to that entry's Rotate. View opens the lines it was seen in,
  // which the server masked: text only, never markup.
  let { finding, leave, onchange }: {
    finding: Exposure; leave?: () => void; onchange?: (finding: Exposure) => void
  } = $props()
  const id = $props.id()
  let viewing = $state(false)
  let busy = $state(false)
  let error = $state('')
  let rotate = $derived(rotateRoute(finding))
  let open = $derived(finding.status === 'open')
  let details = $derived(!open || viewing)
  let chat = $derived(chatRoute(finding))
  let count = $derived(seenCount(finding))

  let place = $derived(finding.places[0])
  let scope = $derived(finding.project_id ? 'Project' : 'Server')
  async function setHandled(action: 'handle' | 'reopen' | 'except') {
    busy = true
    error = ''
    try {
      const saved = await exposures.setHandled(finding.id, action)
      onchange?.(saved)
      attention.refresh(true)
      await ws.refresh()
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }

  function goVault() {
    leave?.()
    ws.navigate(rotate ?? { global: 'vault' })
  }

  function goChat() {
    if (!chat) return
    leave?.()
    if (chat.tab) ws.navigate({ ...chat, draft: undefined, context: undefined, stream: undefined })
    else ops.visit(chat.ops, chat.project)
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
  <div id={id + '-view'} class="view" hidden={!open || !viewing}>
    {#if place?.passage}
      <pre>{place.passage.before}<mark><span aria-hidden="true">••••</span> {hiddenLength(place.passage.length)}</mark>{place.passage.after}</pre>
    {:else}
      <p class="small dim">The passage was not kept.</p>
    {/if}
    {#if place}
      <div class="row wrap small dim where">
        <span>{placeName(place)} · {directionLabels[place.direction]}{place.detail ? ' · ' + place.detail : ''} · {timestamp(new Date(place.at * 1000).toISOString())}</span>
        {#if chat}<button class="link" onclick={goChat}>Open in chat <ArrowRight size={14}/></button>{/if}
      </div>
    {/if}
  </div>
  {#if details && (finding.places.length > 1 || (!open && finding.kind === 'vault'))}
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
  {#if details && place?.pattern}
    <p class="small dim">
      {place.excepted ? scope + ' exception' : 'Match'} · {place.pattern.key || place.pattern.rule} · {place.pattern.shape ?? 'Exact match only'}
    </p>
  {/if}
  <div class="row wrap actions">
    {#if open}
      <button class="link" aria-expanded={viewing} aria-controls={id + '-view'} onclick={() => viewing = !viewing}>{viewing ? 'Hide' : 'View'}</button>
      {#if rotate || viewing}
        <button class="link" onclick={goVault}>{rotate ? 'Rotate' : 'Open vault'} <ArrowRight size={14}/></button>
      {/if}
    {/if}
    {#if place?.pattern && !place.excepted}
      <Button variant="quiet" size="sm" disabled={busy} onclick={() => setHandled('except')}
        title={finding.project_id ? 'Handle this warning and log future matches only in this project' : 'Handle this warning and log future matches only outside projects'}>Not a secret</Button>
    {/if}
    {#if open}
      <button class="link aside" disabled={busy} onclick={() => setHandled('handle')}>{busy ? 'Saving…' : 'Dismiss'}</button>
    {:else}
      <span class="small dim">{handledLine(finding)}{#if finding.handled_at}
        · <time datetime={finding.handled_at}>{timestamp(finding.handled_at, true)}</time>
      {/if}</span>
      {#if finding.handled_by !== 'rotation'}
        <button class="link" disabled={busy} onclick={() => setHandled('reopen')}>{busy ? 'Saving…' : 'Reopen'}</button>
      {/if}
    {/if}
  </div>
</Card>

<style>
  :global(.item.exposure) { border-color: color-mix(in srgb, var(--red) 45%, var(--panel)) }
  :global(.item.exposure.handled) { border-color: var(--line) }
  :global(.item.exposure) h4 { gap: 7px; align-items: flex-start; font-weight: 550 }
  :global(.item.exposure.handled) h4 { color: var(--dim); font-weight: 450 }
  .view:not([hidden]) { display: grid; gap: 6px; margin: 6px 0 4px }
  pre {
    margin: 0; padding: 8px 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--well);
    font: 12px/1.55 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere;
  }
  mark {
    padding: 1px 5px; border-radius: 4px; color: var(--ink); white-space: nowrap;
    background: color-mix(in srgb, var(--red) 24%, var(--well)); box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--red) 55%, var(--well));
  }
  .where { gap: 2px 12px; justify-content: space-between }
  details { margin: 2px 0 4px }
  summary { cursor: pointer; min-height: 28px; display: flex; align-items: center }
  ul { margin: 2px 0 4px; padding-left: 18px; display: grid; gap: 3px }
</style>
