<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { api, ApiError, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { reference, type ItemRef } from './references'
  import { Button, Card, Field, GroupLabel, Status } from './lib/ui'
  import { filing, initialDraft, reviewLabel, targets, wordingIssue, type ReviewItem } from './decisionReview'

  let { project, sources, kind, conflict, issue, saving = $bindable(), more, change, close }: {
    project: { id: string; name: string }
    sources: ReviewItem[]
    kind: string
    conflict: boolean
    issue: string
    saving: boolean
    more?: () => void
    change: () => void
    close: () => void
  } = $props()

  const id = $props.id()
  const original = untrack(() => initialDraft(sources, conflict))
  let body = $state(original)
  let proposed = $derived(sources.find(d => d.status === 'proposed'))
  let active = $derived(sources.filter(d => d.status === 'active'))
  let untouched = $derived(proposed ? targets(proposed).filter(n => !active.some(a => a.number === n)) : [])
  let result = $derived(filing(sources))
  let bytes = $derived(new TextEncoder().encode(body.trim()).length)
  let unresolved = $derived(wordingIssue(sources, conflict, body))
  let unchanged = $derived(!proposed && sources.length === 1 && sources[0].body.trim() === body.trim())
  let ready = $derived(!issue && !unresolved && !unchanged && bytes > 0 && bytes <= 4096)
  let confirming = $state(false)
  let dismissing = $state(false)
  let error = $state('')
  let stale = $state(false)
  let saved = $state.raw<ItemRef>()
  let heading: HTMLHeadingElement
  onMount(() => heading.focus())

  async function publish() {
    if (!confirming || saving || !ready || stale || ws.stale) return
    saving = true
    error = ''
    try {
      saved = await api<ItemRef>('/projects/' + project.id + '/decisions/consolidate', {
        sources: sources.map(({ id, revision }) => ({ id, revision })), body: body.trim(),
      })
      if (!more) close()
      void ws.refresh()
    } catch (e) {
      stale = e instanceof ApiError && e.status === 409
      error = message(e)
    } finally { saving = false }
  }

  async function dismiss() {
    if (!dismissing || !proposed || !more || saving || stale || ws.stale) return
    saving = true
    try {
      await api('/decisions/' + proposed.id + '/dismiss', {})
      void ws.refresh()
      more()
    } catch (e) {
      stale = e instanceof ApiError && e.status === 409
      error = message(e)
    } finally { saving = dismissing = false }
  }
</script>

<div class="review">
  <h3 tabindex="-1" bind:this={heading}>{project.name} · {conflict ? reviewLabel('conflicts') : kind ? reviewLabel(kind) : 'Compare decisions'}</h3>
  {#if saved}
    <Card pad>
      <p role="status">Published {reference(saved, 'Decision')}</p>
      <div class="actions">
        {#if more}<Button onclick={more}>Review more</Button>{/if}
        <Button onclick={close}>Done</Button>
      </div>
    </Card>
  {:else}
    <div class="comparison">
      <section>
        <GroupLabel count={sources.length}>Original wording</GroupLabel>
        {#each sources as item (item.id)}
          <Card pad>
            <div class="row wrap">
              <strong>Decision #{item.number}</strong>
              {#if item.status === 'proposed'}
                <Status state="waiting" label="Proposed" size="dense" written/>
              {:else}
                <Status state="done" label="Active" size="dense" written/>
              {/if}
              {#if item.later}<Status state="waiting" label="Later" size="dense" written/>{/if}
              {#if item.stream}<span class="small dim">{item.stream}</span>{/if}
            </div>
            <p class="wording">{item.body}</p>
            {#each item.review ?? [] as link}
              <p class="small dim">{reviewLabel(link.relation)} · Decision #{link.number}</p>
            {/each}
            {#if item.features.length}
              <p class="small dim">{item.features.map(f => reference(f, 'Feature')).join(', ')}</p>
            {/if}
            {#if item.status === 'active'}
              {#each item.replaces as prev (prev.id)}
                <details open={kind === 'stale'}>
                  <summary class="small dim">Replaced Decision #{prev.number}</summary>
                  <p class="wording small">{prev.body}</p>
                </details>
              {/each}
            {/if}
          </Card>
        {/each}
      </section>
      <section>
        <GroupLabel>{dismissing ? 'Dismiss proposal' : confirming ? 'Ready to publish' : 'New wording'}</GroupLabel>
        <Card pad>
          {#if dismissing && proposed}
            <p>Dismiss proposal #{proposed.number}? The active decisions will stay in force. Any edits here will be lost.</p>
          {:else if issue}
            <p role="alert">{issue}</p>
          {:else if confirming}
            <p class="wording">{body.trim()}</p>
          {:else}
            {#if conflict}
              <p>Resolve the conflict in your own words. Say which decision applies in each case.</p>
            {:else if kind === 'stale'}
              <p>Check which parts of the old decision still apply. Add back anything that was dropped by mistake.</p>
            {:else}
              <p>Write one decision with its reason. Keep any terms and exceptions that still apply.</p>
            {/if}
            <Field label="Combined decision" for={id}>
              <textarea {id} rows="9" required bind:value={body} placeholder="What should agents follow and why?"></textarea>
              <small>{bytes.toLocaleString()} / 4,096 bytes · Markdown supported</small>
            </Field>
            {#if bytes > 4096}<p class="alert" role="alert">Shorten the decision before reviewing it.</p>{/if}
            {#if unresolved}<p class="alert" role="alert">{unresolved}</p>{/if}
          {/if}
          {#if !issue && !dismissing}
            <p class="small">
              {#if active.length}
                Replaces {active.map(d => 'Decision #' + d.number).join(', ')}. The originals stay in history. Competing replacements may be archived.
              {:else}
                Publish as a separate decision. All active decisions stay in force.
              {/if}
              {#if proposed}This settles proposal #{proposed.number}.{/if}
            </p>
            {#if untouched.length}
              <p class="small dim">This leaves out {untouched.map(n => 'Decision #' + n).join(', ')}.</p>
            {/if}
            {#if result.later}<Status state="waiting" label="Later" size="dense" written/>{/if}
            {#if result.mixed}
              <p class="small dim">The streams differ. The new decision will have no assigned stream.</p>
            {:else if result.stream}
              <p class="small dim">Stream · {result.stream}</p>
            {/if}
            {#if result.features.length}
              <p class="small dim">Links to {result.features.map(f => reference(f, 'Feature')).join(', ')}</p>
            {/if}
          {/if}
          {#if error}
            <p class="alert" role="alert">{error}{stale ? ' Copy your draft and reopen the review for the latest decisions.' : ''}</p>
          {/if}
          <div class="actions">
            {#if dismissing}
              <Button disabled={saving} onclick={() => dismissing = false}>Cancel</Button>
              <Button variant="primary" disabled={saving || stale || ws.stale} onclick={dismiss}>Confirm dismissal</Button>
            {:else if confirming}
              <Button disabled={saving} onclick={() => confirming = false}>Edit</Button>
              <Button variant="primary" disabled={saving || stale || ws.stale || !ready} onclick={publish}>
                {saving ? 'Publishing…' : 'Publish decision'}
              </Button>
            {:else}
              {#if proposed && more}
                <Button variant="quiet" disabled={stale || ws.stale} onclick={() => dismissing = true}>Dismiss proposal</Button>
              {/if}
              <Button onclick={change}>{body === original ? 'Change selection' : 'Discard edits and reselect'}</Button>
              {#if !issue}
                <Button variant="primary" disabled={!ready || stale || ws.stale} onclick={() => confirming = true}>Review changes</Button>
              {/if}
            {/if}
          </div>
        </Card>
      </section>
    </div>
  {/if}
</div>

<style>
  .review { max-width: 1240px; margin: auto; padding: clamp(14px, 3vw, 36px); overflow-wrap: anywhere }
  h3 { margin-bottom: 20px; outline: none }
  .comparison { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 24px; align-items: start }
  section :global(.group-label) { margin-bottom: 12px }
  .wording { white-space: pre-wrap }
  summary { cursor: pointer }
  details p { margin-top: 6px }
  @media (max-width: 800px) {
    .comparison { grid-template-columns: minmax(0, 1fr) }
  }
</style>
