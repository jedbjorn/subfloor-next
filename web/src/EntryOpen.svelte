<script lang="ts">
  import { untrack } from 'svelte'
  import { api, message, type EntryView } from './api'
  import { Button, Checkbox, Dialog, Field, Picker, Status } from './lib/ui'
  import { entriesMark, entryEdit, entryForm, entryName, markNames, markNotes, placeName, placeStreams, reasonName, type Entry } from './entries'
  import { featureLabel, streamLabel } from './references'
  import { workspace as ws } from './workspace.svelte'

  // A recorded decision or preference, opened in place: its current line, where it holds, how it
  // was read and what the person said. Its owner changes the line, the kind and place with one
  // control, and the related streams. Nothing here waits for anyone: Save is in force at once.
  let { id, stream, retire = false, show = (entry: string, retired: boolean) =>
    ws.navigate({ tab: 'Decisions', decision: entry, filter: retired ? 'retired' : undefined }) }: {
    /** The entry as it was recorded. What stands for it now is read from the server. */
    id: string
    /** The stream of the chat it is opened in: offered first. */
    stream?: string | null
    /** Offer Retire, as Decisions does. */
    retire?: boolean
    /** Open another entry in the list: one in force, or one that is out of force. */
    show?: (entry: string, retired: boolean) => void
  } = $props()

  let view = $state<EntryView>()
  let error = $state('')
  let busy = $state(false)
  let retiring = $state(false)
  let latest = $derived(view && (view.now ?? view.entry))
  let mine = $derived(!!latest && (latest.kind === 'preference' || latest.mine))
  let current = $derived(latest?.status === 'active')
  // Changed to a preference or a decision of another project since: it is edited there.
  let elsewhere = $derived(!!latest?.project_id && latest.project_id !== ws.project!.id)
  let form = $state({ line: '', place: '', related: [] as string[] })
  let seeded = ''
  // The entry the form was filled from: an edit is what the person changed since.
  let opened = $state.raw<Entry>()
  let behind = $state(false)
  let edit = $derived(opened && latest && entryEdit(opened, form, ws.project!.id, latest))
  let streams = $derived(placeStreams(ws.plan.streams, stream))
  let chosen = $derived(form.place.startsWith('stream:') ? form.place.slice(7) : undefined)
  let long = $derived(latest?.kind === 'decision' && !latest.memory)
  let record = $derived(latest?.kind === 'decision' ? latest.distilled_from : null)
  let originals = $derived([['Combined from', 'combined'], ['Reworded from', 'reworded']].map(([label, why]) =>
    ({ label, entries: view?.from.filter(o => o.why === why) ?? [] })).filter(group => group.entries.length))
  let mark = $derived(entriesMark(ws.data))
  let chosenName = $derived.by(() => {
    if (form.place === 'global') return 'Preference · all my projects'
    if (form.place === 'preference') return 'Preference · this project'
    if (form.place === 'project') return 'Decision · whole project'
    const found = streams.find(s => s.id === chosen)
    return 'Decision · ' + (found ? streamLabel(found) : 'a stream')
  })
  let where = $derived.by(() => {
    if (!latest) return ''
    if (!elsewhere) return placeName(latest)
    const project = ws.data!.projects.find(p => p.id === latest.project_id)?.name ?? 'another project'
    return (latest.kind === 'preference' ? 'Preference' : placeName(latest)) + ' · ' + project
  })

  function seed(entry: Entry) {
    form = entryForm(entry)
    opened = entry
    seeded = entry.id + ':' + entry.revision
    behind = false
  }
  function took(next: EntryView) {
    const typing = !!seeded && !!edit
    view = next
    const entry = next.now ?? next.entry
    if (entry.id + ':' + entry.revision === seeded) return
    // What the person is typing stays theirs. They are told that the entry moved on.
    if (typing) behind = true
    else seed(entry)
  }
  // Read again when any of the person's entries changes, on this client or another.
  $effect(() => {
    void mark
    const controller = new AbortController()
    api<EntryView>('/entries/' + id, undefined, controller.signal).then(next => untrack(() => took(next)))
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function send(path: string, body: unknown) {
    if (busy || !latest) return
    busy = true
    error = ''
    try {
      const next = await api<EntryView>(path, body)
      seeded = ''
      took(next)
      retiring = false
    } catch (e) { error = message(e) } finally { busy = false }
  }
  const save = () => edit && send('/entries/' + latest!.id, edit)
  const stands = () => send('/entries/' + latest!.id, { lift_mark: true })
  const leave = () => send('/entries/' + latest!.id + '/retire', {})
  const again = () => send('/entries/' + latest!.id + '/again', {})
</script>

<div class="entry" role="group" aria-label="Recorded entry" aria-busy={busy}>
  {#if latest}
    {#if !current}
      <p><Status state="stopped" label="No longer in force" size="dense" written/></p>
      <p class="line">{latest.body}</p>
      {#if mine && !elsewhere}<button class="link" onclick={() => show(latest!.id, true)}>See it in Decisions</button>{/if}
    {:else}
      {#if !mine || elsewhere}<p class="line">{latest.body}</p>{/if}
      <p class="dim small where">
        <span>{where}</span>
        {#if latest.kind === 'decision' && latest.made_on}<span>from {featureLabel(latest.made_on)}</span>{/if}
        {#if latest.kind === 'decision' && latest.stream && latest.related.length}
          <span>Also holds for {latest.related.map(streamLabel).join(', ')}</span>
        {/if}
      </p>
      {#if latest.mark}
        <p class="row wrap small">
          <Status state="waiting" label={markNames[latest.mark]} size="dense" written/>
          <span class="dim">{markNotes[latest.mark]}</span>
          {#if mine && !elsewhere}<Button size="sm" disabled={busy || ws.stale} onclick={stands}>It stands</Button>{/if}
        </p>
      {/if}
      {#each originals as group (group.label)}
        <p class="small row wrap originals">
          <span class="dim">{group.label}</span>
          {#each group.entries as original (original.id)}
            {#if mine}<button class="link" title={original.body} onclick={() => show(original.id, true)}>{entryName(original)}</button>
            {:else}<span title={original.body}>{entryName(original)}</span>{/if}
          {/each}
        </p>
      {/each}
      {#if record}
        <p class="small row wrap">
          <span class="dim">Distilled from</span>
          {#if mine}<button class="link" onclick={() => show(record!.id, true)}>Decision #{record.number}</button>
          {:else}<span>Decision #{record.number}</span>{/if}
        </p>
      {:else if view!.evidence?.length}
        <div class="said">
          <span class="dim small">What you said</span>
          {#each view!.evidence as text, i (i)}<blockquote>{text}</blockquote>{/each}
        </div>
      {/if}
      {#if latest.kind === 'decision' && latest.distil}
        <p class="row wrap small">
          {#if latest.distil === 'waits'}
            <Status state="waiting" label="Long, not distilled yet" size="dense" written/>
          {:else}
            <Status state="warning" label="Left as it is" size="dense" written/>
            <span class="dim">{reasonName(latest.distil_why)}</span>
            {#if mine}<Button size="sm" disabled={busy || ws.stale} onclick={again}>Try again</Button>{/if}
          {/if}
        </p>
      {/if}
      {#if mine && !elsewhere}
        <form class="fields" onsubmit={e => { e.preventDefault(); void save() }}>
          <Field label="Line" dense hint={long ? undefined : form.line.trim().length + ' of 280'}>
            <textarea aria-label="Line" rows={long ? 8 : 2} maxlength={long ? 4096 : 280} disabled={busy} bind:value={form.line}></textarea>
          </Field>
          <Field label="Kind and place" dense for={'place-' + id}>
            <Picker id={'place-' + id} label="Kind and place" wrap disabled={busy} bind:value={form.place}
              selected={chosenName}>
              <optgroup label="Decision">
                {#each streams as s (s.id)}
                  <option value={'stream:' + s.id}>{streamLabel(s)}{s.id === stream ? ' · this chat' : ''}</option>
                {/each}
                <option value="project">Whole project</option>
              </optgroup>
              <optgroup label="Preference">
                <option value="preference">This project</option>
                <option value="global">All my projects</option>
              </optgroup>
            </Picker>
          </Field>
          {#if chosen && streams.length > 1}
            <fieldset class="related">
              <legend class="dim small">Also holds for</legend>
              {#each streams.filter(s => s.id !== chosen) as s (s.id)}
                <Checkbox bind:group={form.related} value={s.id} disabled={busy}>{streamLabel(s)}</Checkbox>
              {/each}
            </fieldset>
          {/if}
          {#if behind}
            <p class="row wrap small" role="status">
              <Status state="warning" label="This entry changed elsewhere." size="dense" written/>
              <button type="button" class="link" onclick={() => seed(latest!)}>Show it as it is now</button>
            </p>
          {/if}
          <div class="row wrap">
            <Button type="submit" variant="primary" size="sm" disabled={!edit || busy || ws.stale}>Save</Button>
            {#if retire}<Button size="sm" disabled={busy || ws.stale} onclick={() => retiring = true}>Retire</Button>{/if}
          </div>
        </form>
      {/if}
    {/if}
  {:else if !error}
    <p class="dim small">Loading…</p>
  {/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
</div>

{#if retiring && latest}
  <Dialog title="Retire this entry?" close={() => retiring = false}>
    <div class="fields">
      <p>It goes out of force at once and stays readable under Retired.</p>
      <div class="actions">
        <Button data-focus onclick={() => retiring = false}>Cancel</Button>
        <Button variant="primary" disabled={busy} onclick={leave}>Retire</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .entry { display: grid; gap: 10px; min-width: 0; font-size: 13px; overflow-wrap: anywhere }
  .line { font-size: 14px; white-space: pre-wrap }
  .where { display: flex; flex-wrap: wrap; gap: 2px 14px }
  .originals { gap: 4px 10px }
  .said { display: grid; gap: 6px }
  blockquote { margin: 0; padding: 6px 10px; border-left: 2px solid var(--line); color: var(--soft); white-space: pre-wrap; max-height: 9.5em; overflow: auto }
  .fields { gap: 12px }
  textarea { width: 100%; min-height: 0 }
  .related { display: flex; flex-wrap: wrap; gap: 6px 16px; margin: 0; padding: 0; border: 0; min-width: 0 }
  .related legend { padding: 0; margin-bottom: 4px }
</style>
