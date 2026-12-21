<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import Check from '@lucide/svelte/icons/check'
  import { api, message, timestamp, type Decision } from './api'
  import { workspace as ws } from './workspace.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { matchesItem, reference } from './references'
  import { rulingText } from './planning'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import Markdown from './Markdown.svelte'

  let admin = $derived(ws.project!.role === 'admin')
  let query = $state('')
  let status = $state('')
  let items = $derived(ws.data!.decisions.filter(item =>
    (!status || item.status === status) && matchesItem(query, item,
      reference(item, 'Decision'), item.body, item.author, item.status, item.previous?.title)))
  $effect(() => {
    const id = ws.route.decision
    if (id) document.getElementById('decision-' + id)?.scrollIntoView({ block: 'center' })
  })
  let modal = $state(false)
  let prior = $state<Decision>()
  let accepting = $state<Decision>()
  let predecessor = $derived(prior ?? accepting?.previous)
  let outdated = $derived(accepting && !ws.data?.decisions.some(d => d.id === accepting?.id && d.status === 'proposed'))
  let body = $state('')
  let busy = $state(false)
  let error = $state('')
  function edit(previous?: Decision, proposal?: Decision) {
    prior = previous
    accepting = proposal
    error = ''
    modal = true
    body = proposal?.body ?? previous?.body ?? ''
  }
  async function submit(e: SubmitEvent) {
    e.preventDefault()
    if (busy || outdated) return
    busy = true
    try {
      if (accepting) await api('/decisions/' + accepting.id + '/accept', {})
      else await api('/projects/' + ws.project!.id + '/decisions', { body: body.trim(), supersedes: prior?.id })
      modal = false
      query = ''
      status = ''
      void ws.refresh()
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

<WorkspacePage title="Decisions" search="Search decisions" bind:query>
  {#snippet filters()}
    <select aria-label="Decision status" bind:value={status}>
      <option value="">All decisions</option>
      <option value="active">Active</option>
      <option value="proposed">Proposed</option>
    </select>
  {/snippet}
  {#snippet actions()}
    <button class="btn primary" onclick={() => edit()}><Plus size={16}/> {admin ? 'New decision' : 'Propose decision'}</button>
  {/snippet}
  <p class="page-note">
    {ws.project!.name} · {admin ? 'Your decisions take effect immediately.' : 'An admin must accept your proposals.'}
    <HelpLink page="workspace" section="decisions-and-documents"/>
  </p>
  {#each items as item (item.id)}
    <article class={['surface record',{ selected: item.id === ws.route.decision }]} id={'decision-' + item.id}>
      <div class="row wrap meta">
        <span class={item.status === 'active' ? 'good' : 'warn'}>{item.status === 'active' ? 'Active' : 'Proposed'}</span>
        <span class="truncate">{item.author}</span>
        <time title={timestamp(item.created_at, true)}>{timestamp(item.created_at)}</time>
        <span class="grow"></span>
        {#if item.status === 'active'}
          <button class="link" onclick={() => edit(item)}>{admin ? 'Supersede' : 'Propose replacement'}</button>
        {:else if admin}
          <button class="btn compact" onclick={() => edit(ws.data!.decisions.find(d => d.id === item.supersedes), item)}><Check size={14}/> Accept</button>
        {/if}
      </div>
      <h3>{reference(item, 'Decision')}</h3>
      {#if item.previous}
        <p class="dim small">Replaces {reference(item.previous, 'Decision')}</p>
      {/if}
      {const text = $derived(rulingText(item))}
      {#if text}<Markdown {text}/>{/if}
    </article>
  {:else}
    {#if query.trim() || status}
      <p class="empty" role="status">No matching decisions.</p>
    {:else}
      <div class="empty">
        <BookCheck size={32} class="accent"/>
        <h2>No decisions yet</h2>
      </div>
    {/if}
  {/each}
</WorkspacePage>

{#if modal}
  <Dialog title={accepting ? 'Accept decision' : prior ? 'Replace decision' : admin ? 'New decision' : 'Propose decision'} close={() => modal = false}>
    <form class="fields" onsubmit={submit}>
      {#if predecessor}
        <div>
          <h3>Replaces {reference(predecessor, 'Decision')}</h3>
          {#if prior && prior.body !== prior.title}<p class="original">{prior.body}</p>{/if}
        </div>
      {/if}
      {#if prior || accepting?.supersedes}
        <p class="small dim">Publishing updates linked features and archives competing proposals.</p>
      {/if}
      {#if accepting}
        <h3>{reference(accepting, 'Decision')}</h3>
        {const text = $derived(rulingText(accepting))}
        {#if text}<Markdown {text}/>{/if}
      {:else}
        <label class="field">Decision
          <textarea data-focus required rows="6" placeholder="What did you decide and why?" bind:value={body}></textarea>
          <small>Markdown supported</small>
        </label>
      {/if}
      {#if outdated}<p class="alert" role="alert">This proposal is no longer pending.</p>
      {:else if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <button class="btn" type="button" onclick={() => modal = false}>Cancel</button>
        <button class="btn primary" type="submit" disabled={busy || !!outdated || !body.trim()}>
          {accepting ? 'Accept decision' : admin ? 'Publish decision' : 'Submit proposal'}
        </button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .fields { overflow-wrap: anywhere }
  .selected { border-color: var(--accent) }
  .meta { color: var(--dim); font-size: 12px; gap: 12px }
  .original { margin-top: 6px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--dim); font-size: 13px }
</style>
