<script lang="ts">
  import { untrack } from 'svelte'
  import FlagIcon from '@lucide/svelte/icons/flag'
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw'
  import Check from '@lucide/svelte/icons/check'
  import RecordPicker from './RecordPicker.svelte'
  import { featureLabel, reference } from './references'
  import Dialog from './Dialog.svelte'
  import Markdown from './Markdown.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { featureFor, openFeature, scopeIds } from './planView'
  import { message, timestamp } from './api'
  import type { Flag } from './planning'

  let { items }: { items: Flag[] } = $props()
  let flagId = $derived(ws.route.flag)
  let resolved = $state(false)
  let title = $state('')
  let body = $state('')
  let linked = $state('')
  let busy = $state(false)
  let error = $state('')
  let draft = $state.raw<Flag>()
  const close = () => ws.navigate({ flag: undefined, feature: undefined })
  $effect(() => {
    const id = flagId
    untrack(() => {
      draft = ws.plan.flags.find(f => f.id === id)
      title = draft?.title ?? ''
      body = draft?.body ?? ''
      linked = draft?.feature_id ?? ws.route.feature ?? ''
      error = ''
    })
  })
  async function save(flag?: Flag) {
    if (busy) return
    busy = true
    error = ''
    try {
      const update = flag
        ? { id: flag.id, revision: flag.revision, title: flag.title, body: flag.body, feature_id: flag.feature_id, resolved: !flag.resolved }
        : { id: draft?.id, revision: draft?.revision, title: title.trim(), body, feature_id: linked || null, resolved: draft?.resolved ?? false }
      await ws.savePlan('flags', update)
      if (!flag) {
        resolved = update.resolved
        close()
        const scope = scopeIds(ws.route.stream)
        if (scope && !scope.has(featureFor(linked)?.stream_id ?? null)) ws.navigate({ stream: undefined })
      }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="page-body">
  <div class="page-tools">
    <div class="segments" role="group" aria-label="Flag status">
      {#each [false,true] as value}
        <button aria-pressed={resolved === value} onclick={() => resolved = value}>
          {value ? 'Resolved' : 'Open'} · {items.filter(f => f.resolved === value).length}
        </button>
      {/each}
    </div>
  </div>
  {#if error && !ws.route.flag}<p class="alert" role="alert">{error}</p>{/if}
  {#each items.filter(f => f.resolved === resolved) as flag (flag.id)}
    {const feature = $derived(featureFor(flag.feature_id))}
    <article class="surface record">
      <div class="row">
        <FlagIcon size={16} class={flag.resolved ? 'dim' : 'warn'}/>
        <button class="grow name" onclick={() => ws.navigate({ flag: flag.id })}>{reference(flag, 'Flag')}</button>
      </div>
      {#if flag.body}<Markdown text={flag.body}/>{/if}
      <div class="row wrap small dim">
        <time title={timestamp(flag.updated_at,true)}>{timestamp(flag.updated_at)}</time>
        {#if feature}<button class="link feature" onclick={() => openFeature(feature.id)}>{featureLabel(feature)}</button>{/if}
        <span class="grow"></span>
        <button class="link" onclick={() => ws.navigate({ flag: flag.id })}>Edit</button>
        <button class="btn compact" disabled={busy} onclick={() => save(flag)}>
          {#if flag.resolved}<RotateCcw size={14}/> Reopen{:else}<Check size={14}/> Resolve{/if}
        </button>
      </div>
    </article>
  {:else}
    <div class="empty">
      <FlagIcon size={30}/>
      <h2>{resolved ? 'No resolved flags' : 'No open flags'}</h2>
      <p>Flag a feature or project issue.</p>
    </div>
  {/each}
</div>

{#if ws.route.flag && ws.route.flag !== 'new' && !draft}
  <Dialog title="Flag unavailable" {close}>
    <p>This flag is unavailable.</p>
  </Dialog>
{:else if ws.route.flag}
  <Dialog title={draft ? 'Edit flag' : 'Raise flag'} {close}>
    <form class="fields" onsubmit={e => { e.preventDefault(); void save() }}>
      {#if draft}<h3>{reference(draft, 'Flag')}</h3>{/if}
      <label class="field">Flag title<input data-focus required maxlength="240" bind:value={title}/></label>
      <label class="field">Details<textarea rows="5" bind:value={body} placeholder="What needs attention?"></textarea></label>
      <label class="field">Linked feature
        <RecordPicker label="Linked feature" bind:value={linked} selected={linked ? featureLabel(featureFor(linked)) : 'Project-wide'}>
          <option value="">Project-wide</option>
          {#each ws.plan.features as f}<option value={f.id}>{featureLabel(f)}</option>{/each}
        </RecordPicker>
      </label>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <button class="btn" type="button" onclick={close}>Cancel</button>
        <button class="btn primary" type="submit" disabled={busy || !title.trim()}>{draft ? 'Save changes' : 'Raise flag'}</button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .fields { overflow-wrap: anywhere }
  .name { text-align: left; justify-content: flex-start; font-weight: 580 }
  .name:hover { color: var(--accent) }
  article .feature { white-space: normal; text-align: left; max-width: 100%; justify-content: flex-start }
  @media (max-width: 540px) {
    .feature { flex-basis: 100%; order: -1 }
  }
</style>
