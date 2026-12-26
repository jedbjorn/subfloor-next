<script lang="ts">
  import { onMount } from 'svelte'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { unjudgedReason } from './records'
  import { matchesItem, reference } from './references'
  import { Button, Card, Checkbox, Segmented, Status, Stop } from './lib/ui'
  import Dialog from './Dialog.svelte'
  import DecisionDraft from './DecisionDraft.svelte'
  import {
    combineSuggestions, groupKey, reviewLabel, selectionIssue, targets,
    type Review, type ReviewItem, type Suggestion,
  } from './decisionReview'

  let { project, proposal, opened, close }: {
    project: { id: string; name: string }
    /** Opened from a specific proposal in a chat, Check in or Decisions. */
    proposal?: string
    opened?: (highestActive: number) => void
    close: () => void
  } = $props()

  let path = $derived('/projects/' + project.id + '/decisions/review')
  let data = $state.raw<Review>()
  let extra = $state.raw<Suggestion[]>([])
  let error = $state('')
  let mode = $state<'suggestions' | 'choose'>('suggestions')
  let query = $state('')
  let selected = $state<number[]>([])
  let pending = $state.raw<ReviewItem>()
  let comparing = $state(false)
  let saving = $state(false)
  let kind = $state('')
  let active = $derived(data?.items.filter(d => d.status === 'active') ?? [])
  let byNumber = $derived(new Map(data?.items.map(d => [d.number, d])))
  let picked = $derived(selected.flatMap(n => byNumber.get(n) ?? []))
  let sources = $derived(pending ? [pending, ...picked] : picked)
  let issue = $derived(selectionIssue(sources))
  let shown = $derived(active.filter(d => matchesItem(query, d, d.body, d.stream ?? '', reference(d, 'Decision'),
    ...d.features.map(f => reference(f, 'Feature')))))
  let suggestions = $derived(combineSuggestions([...(data?.suggestions ?? []), ...extra]))
  let conflict = $derived(pending?.review?.some(r => r.relation === 'conflicts') ||
    suggestions.some(s => s.kind === 'conflicts' && s.numbers.every(n => selected.includes(n))))

  function compare(numbers: number[], relation: string) {
    const first = byNumber.get(numbers[0])
    pending = first?.status === 'proposed' ? first : undefined
    const relevant = new Set([...numbers, ...(pending ? targets(pending) : [])])
    selected = [...relevant].filter(n => byNumber.get(n)?.status === 'active')
    kind = relation
    comparing = true
  }

  // This is a fixed snapshot. A workspace refresh must never change the sources
  // under an edited draft. The server checks each revision at publication.
  onMount(() => {
    load()
    return () => {
      controller.abort()
      checking?.abort()
    }
  })
  const controller = new AbortController()
  function load() {
    const previous = byNumber
    data = undefined
    comparing = false
    pending = undefined
    selected = []
    mode = 'suggestions'
    progress = checkError = query = kind = ''
    all = false
    api<Review>(path, undefined, controller.signal).then(result => {
      if (controller.signal.aborted) return
      data = result
      // Retain a paid comparison only while both source revisions still match.
      extra = extra.filter(group => group.numbers.every(n => previous.get(n)?.revision === byNumber.get(n)?.revision))
      opened?.(active.reduce((latest, item) => Math.max(latest, item.number), 0))
      if (proposal) {
        const item = result.items.find(d => d.id === proposal && d.status === 'proposed')
        if (item) compare([item.number], item.review?.[0]?.relation ?? 'related')
        else error = 'This proposal is no longer waiting for review.'
      }
    }).catch(e => { if (!controller.signal.aborted) error = message(e) })
  }

  // Jev is optional. Only an explicit click starts these calls. Go one at a time
  // so Stop can cancel a single in-flight check and leave completed results.
  let all = $state(false)
  let checking = $state.raw<AbortController>()
  let progress = $state('')
  let checkError = $state('')
  let oldest = $derived(active.reduce((n, d) => Math.min(n, d.number), Infinity))
  let candidates = $derived((mode === 'choose' ? selected : all ? active.map(d => d.number) :
    [...new Set(data?.suggestions.filter(s => s.source === 'local').map(s => s.numbers[0]))])
    .filter(n => n !== oldest))
  async function check() {
    if (checking || !candidates.length) return
    const controller = new AbortController()
    checking = controller
    checkError = ''
    const numbers = [...candidates]
    let completed = 0
    try {
      for (const number of numbers) {
        progress = `Checking ${completed + 1} of ${numbers.length} · Decision #${number}`
        const result = await api<{ suggestions: Suggestion[]; error?: string }>(path, { number }, controller.signal)
        if (controller.signal.aborted) break
        if (result.error) {
          checkError = unjudgedReason(result.error) || 'Jev couldn’t finish this check.'
          break
        }
        // Items created since this review opened need a fresh snapshot.
        const current = result.suggestions.filter(s => s.numbers.every(n => byNumber.has(n)))
        extra = combineSuggestions([...extra, ...current])
        completed++
      }
    } catch (e) {
      if (!controller.signal.aborted) checkError = message(e)
    } finally {
      progress = (controller.signal.aborted ? 'Stopped. ' : '') + `Checked ${completed} of ${numbers.length}. Jev suggested ${extra.length} comparisons.`
      checking = undefined
      if (extra.length) mode = 'suggestions'
    }
  }
</script>

<Dialog title="Review decisions" large close={() => { if (!saving) close() }}>
  {#if error}
    <div class="review"><p class="alert" role="alert">{error}</p></div>
  {:else if !data}
    <p class="review dim" role="status">Reading decisions…</p>
  {:else if comparing}
    <DecisionDraft {project} {sources} {kind} conflict={!!conflict} {issue} bind:saving
      more={proposal ? undefined : load}
      change={() => { comparing = false; mode = 'choose'; query = ''; kind = '' }} {close}/>
  {:else}
    <div class="review fields">
      <div class="row wrap">
        <h3 class="grow">{project.name}</h3>
        <span class="dim small">{active.length} active</span>
      </div>
      {#if !proposal}
        <Segmented label="Review method" fill bind:value={mode} disabled={!!checking}
          options={[{ value: 'suggestions', label: 'Suggestions' }, { value: 'choose', label: 'Choose decisions' }]}
          onchange={() => { pending = undefined; selected = []; kind = ''; query = '' }}/>
      {/if}
      {#if mode === 'choose'}
        {#if pending}
          <Card pad>
            <strong>Reviewing {reference(pending, 'Decision')}</strong>
            <p class="small dim">Choose the active decisions it should replace, or leave all unchecked to keep it separate.</p>
          </Card>
        {:else}
          <p>Pick one decision to revise or several to combine. You’ll see the full text before publishing.</p>
        {/if}
        <input type="search" aria-label="Search active decisions" placeholder="Search active decisions…" bind:value={query}/>
      {/if}
      {#if data.jev && (mode === 'suggestions' ? active.length > 1 : selected.length === 1 && !pending)}
        <Card pad>
          {#if mode === 'suggestions'}
            <Checkbox disabled={!!checking} bind:checked={all}>Check all but the oldest active decision</Checkbox>
          {/if}
          <div class="row wrap">
            {#if checking}
              <Stop label="Stop" onclick={() => checking?.abort()}/>
            {:else if candidates.length}
              <Button size="sm" disabled={ws.stale} onclick={check}>Check with Jev</Button>
              <p class="small dim">Jev compares each decision with up to 12 older active decisions. This sends decision text to TypeSafe in up to {candidates.length} {candidates.length === 1 ? 'request' : 'requests'}.</p>
            {:else if mode === 'choose'}
              <p class="small dim">Decision #{oldest} is the oldest active decision. Choose a newer one for Jev to compare with up to 12 older decisions.</p>
            {:else}
              <p class="small dim">Select the box above or choose a newer decision to check with Jev.</p>
            {/if}
          </div>
          {#if progress}<p class="small" role="status">{progress}</p>{/if}
          {#if checkError}<p class="alert" role="alert">{checkError}</p>{/if}
        </Card>
      {/if}
      {#if mode === 'choose'}
        <Card pad class="picks">
          <div class="row wrap">
            <span class="grow small">{selected.length} selected</span>
            {#if selected.length}
              <Button size="sm" variant="quiet" disabled={!!checking} onclick={() => selected = []}>Clear</Button>
            {/if}
            <Button size="sm" variant="primary" disabled={!sources.length || !!issue || !!checking}
              onclick={() => { comparing = true }}>Compare</Button>
          </div>
          {#if issue}<p class="small dim" role="status">{issue}</p>{/if}
        </Card>
        <Card pad>
          {#each shown as item (item.id)}
            <Checkbox value={item.number} bind:group={selected} disabled={!!checking} class="choice">
              <span>{reference(item, 'Decision')}
                {#if item.later}<Status state="waiting" label="Later" size="dense" written/>{/if}
              </span>
            </Checkbox>
          {:else}
            <p class="dim">No matching decisions.</p>
          {/each}
        </Card>
      {:else}
        <p class="small dim">Compare related decisions and check what a replacement left behind. You’ll review every change before publishing.</p>
        {#each suggestions as group (groupKey(group))}
          <Card pad>
            <div class="row wrap">
              <strong>{reviewLabel(group.kind)}</strong>
              <span class="grow dim small">{group.source === 'jev' ? 'Jev' : group.source === 'proposal' ? 'Proposal' : 'Local'}</span>
              <Button size="sm" disabled={!!checking} onclick={() => compare(group.numbers, group.kind)}>Compare</Button>
            </div>
            {#each group.numbers as n (n)}
              {const item = $derived(byNumber.get(n))}
              <p>{item ? reference(item, 'Decision') : 'Decision #' + n + ' is no longer active.'}</p>
            {/each}
          </Card>
        {:else}
          <p class="empty">No suggestions right now. You can still choose decisions to review.</p>
        {/each}
      {/if}
    </div>
  {/if}
</Dialog>

<style>
  .review { max-width: 820px; margin: auto; padding: clamp(14px, 3vw, 36px); overflow-wrap: anywhere }
  .review :global(.picks) { position: sticky; top: 0; z-index: 1 }
  .review :global(.choice) { min-height: 36px }
  .review :global(.choice + .choice) { border-top: 1px solid var(--line); padding-top: 12px }
</style>
