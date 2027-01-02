<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import { api, message, timestamp } from './api'
  import { askDraft } from './drafts'
  import { checkPrompt, loadRules, type ProjectRule } from './projectRules'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card, Dialog, Field, GroupLabel, Status } from './lib/ui'

  // The project's few absolute rules, above its decisions. Admins write them; everyone reads them.
  let project = $derived(ws.project!)
  let projectId = $derived(project.id)
  let admin = $derived(project.role === 'admin')
  let all = $state.raw<ProjectRule[]>()
  let rules = $derived(all?.filter(rule => !rule.proposed) ?? [])
  let proposed = $derived(all?.filter(rule => rule.proposed) ?? [])
  let error = $state('')
  let busy = $state(false)
  let editing = $state.raw<ProjectRule | 'new'>()
  let removing = $state.raw<ProjectRule>()
  let body = $state('')
  /** The rule just saved: it says nothing about code that is already there. */
  let saved = $state('')

  const load = (signal?: AbortSignal) => loadRules(projectId, signal).then(found => { if (!signal?.aborted) all = found.rules })
  $effect(() => {
    ws.here('settings')
    if (ws.stale) return
    const controller = new AbortController()
    load(controller.signal).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
  function edit(rule: ProjectRule | 'new') {
    editing = rule
    body = rule === 'new' ? '' : rule.body
    error = ''
  }
  async function change(path: string, payload: object, then: () => void) {
    if (busy) return
    busy = true
    error = ''
    try {
      await api('/projects/' + project.id + '/rules' + path, payload)
      then()
      await load().catch(() => {})
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
  function submit(e: SubmitEvent) {
    e.preventDefault()
    const text = body.trim()
    const id = editing === 'new' ? undefined : editing?.id
    void change('', { id, body: text }, () => { editing = undefined; saved = text })
  }
  function remove(rule: ProjectRule) {
    void change('/' + rule.id + '/remove', {}, () => { removing = undefined; if (saved === rule.body) saved = '' })
  }
</script>

{#snippet meta(rule: ProjectRule)}
  {#if rule.changed_by}<span class="truncate">{rule.changed_by}</span>{/if}
  <time title={timestamp(rule.changed_at, true)}>{timestamp(rule.changed_at)}</time>
{/snippet}

{#if all && (admin || all.length)}
  <section class="rules" aria-labelledby="project-rules">
    <div class="row head">
      <div class="grow"><GroupLabel as="h2" id="project-rules" count={rules.length}>Project rules</GroupLabel></div>
      {#if admin}<Button size="sm" onclick={() => edit('new')}><Plus size={14}/> Add rule</Button>{/if}
    </div>
    <p class="small dim">These always hold and come before decisions. PLN, DEV and REV read all of them.{admin ? '' : ' Admins set them.'}</p>
    {#if error && !editing && !removing}<p class="alert" role="alert">{error}</p>{/if}
    {#if saved && project.mode !== 'solo'}
      <div class="row wrap small saved" role="status">
        <span>Saved. Existing code has not been checked against it.</span>
        <button class="link" onclick={() => askDraft('REV', checkPrompt(saved))}>Have REV check it once</button>
      </div>
    {/if}
    {#if rules.length || proposed.length}
      <Card>
        <ul>
          {#each [...rules, ...proposed] as rule (rule.id)}
            <li>
              <p class="body">{rule.body}</p>
              <div class="row wrap meta">
                {#if rule.proposed}<Status state="waiting" label="Proposed" size="dense" written/>{/if}
                {@render meta(rule)}
                <span class="grow"></span>
                {#if admin}
                  {const name = $derived(rule.body.slice(0, 60))}
                  <button class="link" aria-label={(rule.proposed ? 'Review rule: ' : 'Edit rule: ') + name} onclick={() => edit(rule)}>{rule.proposed ? 'Review' : 'Edit'}</button>
                  {#if rule.proposed}<button class="link" disabled={busy} aria-label={'Dismiss rule: ' + name} onclick={() => remove(rule)}>Dismiss</button>
                  {:else}<button class="link" aria-label={'Remove rule: ' + name} onclick={() => { error = ''; removing = rule }}>Remove</button>{/if}
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      </Card>
    {/if}
  </section>
{/if}

{#if editing}
  <Dialog title={editing === 'new' ? 'Add rule' : editing.proposed ? 'Proposed rule' : 'Edit rule'} close={() => editing = undefined}>
    <form class="fields" onsubmit={submit}>
      <Field label="Rule" hint="One rule, in plain words. Running chats get it with their next message.">
        <textarea data-focus required rows="5" placeholder="What must always hold?" bind:value={body}></textarea>
      </Field>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={() => editing = undefined}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy || !body.trim()}>Save rule</Button>
      </div>
    </form>
  </Dialog>
{/if}

{#if removing}
  {const rule = $derived(removing)}
  <Dialog title="Remove this rule?" close={() => removing = undefined}>
    <div class="fields">
      <p class="body">{rule.body}</p>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button data-focus onclick={() => removing = undefined}>Cancel</Button>
        <Button variant="danger" disabled={busy} onclick={() => remove(rule)}>Remove rule</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .rules { margin-bottom: calc(var(--section-gap) + 6px); display: grid; gap: 8px }
  .rules > p { margin: 0 }
  .head { gap: 12px; align-items: center }
  ul { margin: 0; padding: 0; list-style: none }
  li { padding: 12px var(--panel-padding); display: grid; gap: 6px }
  li + li { border-top: 1px solid var(--line) }
  .body { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere }
  .meta { color: var(--dim); font-size: 12px; gap: 12px }
  .saved { gap: 4px 12px }
</style>
