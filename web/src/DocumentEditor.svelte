<script lang="ts">
  import { untrack } from 'svelte'
  import Users from '@lucide/svelte/icons/users'
  import { documentLabel, featureLabel } from './references'
  import MarkdownReader from './MarkdownReader.svelte'
  import { message } from './api'
  import { featureFor, openDoc } from './planView'
  import { workspace as ws } from './workspace.svelte'
  import { frozenLabel, type PlanDoc, type SavedDoc } from './planning'
  import { merged } from './lastSave'
  import { Button, Checkbox, Dialog, Picker, Segmented } from './lib/ui'

  let { doc, restore, source, feature, close, saved }: {
    doc?: SavedDoc
    restore?: SavedDoc
    source?: { title: string; body: string; label?: string }
    feature?: string
    close: () => void
    saved?: () => void
  } = $props()
  const initial = untrack(() => restore ?? doc)
  // A frozen copy seeds a new draft. Leave its ID, revision and retirement behind.
  const existing = untrack(() => doc?.frozen ? undefined : doc)
  let title = $state(untrack(() => initial?.title ?? source?.title.slice(0, 120) ?? ''))
  let body = $state(untrack(() => initial?.body ?? source?.body ?? ''))
  let kind = $state<PlanDoc['kind']>(initial?.kind ?? 'doc')
  let linked = $state(untrack(() => initial?.feature_id ?? feature ?? ''))
  const wasRetired = existing ? initial!.retired : false
  let retired = $state(wasRetired)
  let preview = $state(false)
  let busy = $state(false)
  let error = $state('')
  let confirm = $state(false)
  let current = $derived(existing && ws.plan.docs.find(d => d.id === existing.id))
  // What a restore replaces: the document as it is now.
  let replaced = $derived(current ?? existing)
  // Another save meanwhile stays in the history. Only what can no longer be written stops this one.
  let closed = $derived(existing && (!current || current.frozen))
  let missing = $derived(linked && !featureFor(linked))

  function cancel() {
    if (busy) return
    if (title !== (initial?.title ?? source?.title.slice(0, 120) ?? '') ||
        body !== (initial?.body ?? source?.body ?? '') || kind !== (initial?.kind ?? 'doc') ||
        linked !== (initial?.feature_id ?? feature ?? '') || retired !== wasRetired) confirm = true
    else close()
  }
  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (busy || closed || missing) return
    busy = true
    error = ''
    try {
      const fields = ({ title, body, kind, feature_id, retired }: SavedDoc) => ({ title, body, kind, feature_id, retired })
      const form = { title: title.trim(), body, kind, feature_id: linked || null, retired }
      // Restoring writes the whole version that is shown.
      const id = await ws.savePlan('docs', { id: existing?.id,
        ...existing && !restore ? merged(fields(existing), form, fields(await ws.getDoc(existing.id))) : form })
      saved?.()
      close()
      openDoc(id)
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

<Dialog title={source ? 'Save to Docs' : initial?.frozen ? 'New draft from ' + frozenLabel(initial).toLowerCase() : doc ? 'Edit document' : 'New document'} close={cancel} large>
  <form onsubmit={save}>
    <div class="top">
      {#if source?.label}
        <p class="saved small">Private source · {source.label}</p>
      {:else if initial}
        <div class="saved small">
          <strong>{documentLabel(initial)}</strong>
          {#if restore && (restore.feature_id || restore.feature_ref)}
            <span class="dim"> · {featureLabel(restore.feature_ref)}</span>
          {:else if initial.feature_id && initial.feature_id !== linked}
            <span class="dim"> · {featureLabel(featureFor(initial.feature_id))}</span>
          {/if}
        </div>
      {/if}
      {#if restore && replaced}
        <div class="restore small">
          <strong>Restoring v{restore.revision} over v{replaced.revision}</strong>
          <p>Current · {documentLabel(replaced)}</p>
          {#if replaced.feature_id !== (linked || null)}
            <p>{replaced.feature_id ? featureLabel(featureFor(replaced.feature_id)) : 'No feature'} → {linked ? featureLabel(featureFor(linked)) : 'No feature'}</p>
          {/if}
          {#if replaced.title !== title.trim() || replaced.kind !== kind}
            <p>New {kind === 'spec' ? 'spec' : 'document'} title · <bdi>{title.trim()}</bdi></p>
          {/if}
          <p>Saving publishes a new revision.</p>
          {#if replaced.retired !== retired}<p>{retired ? 'Active → Retired' : 'Retired → Active'}</p>{/if}
        </div>
      {/if}
      <div class="row wrap">
        <input class="grow title" data-focus required maxlength="240" aria-label="Document title" placeholder="Document title" bind:value={title}/>
        <Segmented label="Document type">
          <button type="button" aria-pressed={kind === 'doc'} onclick={() => kind = 'doc'}>Document</button>
          <button type="button" aria-pressed={kind === 'spec'} onclick={() => kind = 'spec'}>Spec</button>
        </Segmented>
      </div>
      <div class="row wrap">
        <div class="grow">
          <Picker wrap label="Linked feature" bind:value={linked} selected={linked ? featureLabel(featureFor(linked)) : 'No linked feature'}>
            <option value="">No linked feature</option>
            {#each ws.plan.features as f}<option value={f.id}>{featureLabel(f)}</option>{/each}
          </Picker>
        </div>
        <Segmented label="Markdown editor">
          <button type="button" aria-pressed={!preview} onclick={() => preview = false}>Write</button>
          <button type="button" aria-pressed={preview} onclick={() => preview = true}>Preview</button>
        </Segmented>
      </div>
    </div>
    {#if preview}
      <div class="preview"><MarkdownReader text={body}/></div>
    {:else}
      <textarea class="mono" aria-label="Markdown" placeholder="Write in Markdown…" bind:value={body}></textarea>
    {/if}
    {#if !busy && closed}
      <p class="alert" role="alert">This document is frozen or unavailable. Copy your edits before you close it.</p>
    {:else if missing}
      <p class="alert" role="alert">The linked feature is unavailable. Choose a different feature or remove the link.</p>
    {:else if error}<p class="alert" role="alert">{error}</p>{/if}
    <footer class="row wrap">
      <span class="row dim small grow"><Users size={15}/>Shared with everyone in {ws.project!.name}</span>
      {#if existing}
        <Checkbox bind:checked={retired}>Retired</Checkbox>
      {/if}
      <Button type="button" onclick={cancel}>Cancel</Button>
      <Button type="submit" variant="primary" disabled={!title.trim() || !body.trim() || busy || closed || !!missing}>
        {existing ? 'Save changes' : 'Save document'}
      </Button>
    </footer>
  </form>
</Dialog>
{#if confirm}
  <Dialog title="Discard unsaved edits?" close={() => confirm = false}>
    <div class="actions">
      <Button onclick={() => confirm = false}>Keep editing</Button>
      <Button variant="danger" onclick={close}>Discard edits</Button>
    </div>
  </Dialog>
{/if}

<style>
  form { margin: auto; height: 100%; max-width: 1160px; display: flex; flex-direction: column; padding: clamp(14px, 2vw, 28px); gap: 16px }
  .top { overflow-wrap: anywhere; display: grid; gap: 10px; grid-template-columns: minmax(0,1fr) }
  .saved { color: var(--soft) }
  .restore { padding: 8px 12px; background: var(--selection); border-radius: 8px; overflow: auto; max-height: 23dvh; overflow-wrap: anywhere }
  .title { font-size: 17px; font-weight: 580 }
  .preview, textarea { flex: 1; min-height: 120px; overflow: auto; border: 1px solid var(--line); border-radius: 10px }
  textarea { background: var(--panel); padding: 18px; font-size: 14px; line-height: 1.7; resize: none }
  footer span { overflow-wrap: anywhere }
  footer :global(.checkbox) { font-size: 12px; color: var(--soft); margin-right: 10px }
  @media (max-width: 600px) {
    .top .grow, footer .grow { flex-basis: 100% }
    footer { justify-content: flex-end }
  }
</style>
