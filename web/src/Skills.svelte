<script lang="ts">
  import { untrack, type Snippet } from 'svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import Plus from '@lucide/svelte/icons/plus'
  import Pencil from '@lucide/svelte/icons/pencil'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Users from '@lucide/svelte/icons/users'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import Markdown from './Markdown.svelte'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'

  let { sections }: { sections: Snippet } = $props()
  const triggers = {
    manual: 'Manual', ask: 'Ask', build: 'Build', sprint: 'Sprint', always: 'Every prompt',
  }
  interface Skill {
    id: string
    name: string
    description: string
    body: string
    trigger: keyof typeof triggers
    builtin: boolean
    everyone: boolean
    users: string[]
    enabled: boolean
    revision: number
  }
  interface Catalog { members: string[]; skills: Skill[] }
  type Draft = Omit<Skill, 'id' | 'revision'> & { id?: string; revision?: number }

  const bytes = (value: string) => new TextEncoder().encode(value).length
  const person = (login: string) => login === 'local' ? 'Host operator' : login
  function triggerLabel(skill: Skill) {
    if (skill.builtin && skill.name === 'plan-feature') return 'PLN'
    if (skill.builtin && skill.name === 'review-change') return 'REV'
    if (skill.builtin && skill.name === 'configure-dev') return 'ADM Manage'
    if (skill.builtin && skill.name === 'manage-fleet') return 'DevOps'
    return triggers[skill.trigger]
  }
  let endpoint = $derived('/projects/' + ws.project!.id + '/skills')
  let admin = $derived(ws.project!.role === 'admin')
  let data = $state.raw<Catalog>()
  let draft = $state<Draft>()
  let query = $state('')
  let scope = $state('all')
  let selected = $state(false)
  let busy = $state(false)
  let loading = $state(false)
  let version = 0
  let error = $state('')
  let editError = $state('')
  let skills = $derived((data?.skills ?? []).filter(s =>
    (scope === 'all' || (scope === 'builtin') === s.builtin) &&
    ('$' + s.name + ' ' + s.description).toLowerCase().includes(query.trim().toLowerCase())))
  let invalid = $derived(!draft || !draft.name.trim() || !draft.description.trim() || !draft.body.trim() ||
    bytes(draft.body) > 8192 || bytes(draft.description) > 240 || (selected && !draft.users.length))

  async function load() {
    const request = ++version
    loading = true
    error = ''
    try {
      const catalog = await api<Catalog>(endpoint)
      if (request === version) data = catalog
    } catch (e) {
      if (request === version) error = message(e)
    } finally { if (request === version) loading = false }
  }
  $effect(() => {
    admin
    data = undefined
    draft = undefined
    untrack(() => { void load() })
  })

  function edit(skill?: Skill) {
    if (!admin || skill?.builtin) return
    selected = !!skill && !skill.everyone
    draft = skill ? { ...skill, users: [...skill.users] } : {
      name: '', description: '', body: '', users: [], everyone: true,
      trigger: 'manual', builtin: false, enabled: true,
    }
    editError = ''
  }

  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (!draft || busy || invalid || !admin) return
    busy = true
    editError = ''
    try {
      await api(endpoint, { ...draft, everyone: !selected, users: selected ? draft.users : [] })
      draft = undefined
      query = ''
      scope = 'all'
      await load()
    } catch (e) { editError = message(e) }
    finally { busy = false }
  }

  async function toggle(skill: Skill) {
    if (busy || !admin || skill.builtin) return
    busy = true
    try {
      await api(endpoint, { ...skill, enabled: !skill.enabled })
      await load()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<WorkspacePage title="Settings" search="Search skills" bind:query>
  {#snippet filters()}
    <select aria-label="Skill source" bind:value={scope}>
      <option value="all">All skills</option>
      <option value="project">Project</option>
      <option value="builtin">Built-in</option>
    </select>
  {/snippet}
  {#snippet actions()}
    <button class="icon" aria-label="Refresh skills" title="Refresh skills" disabled={busy || loading} onclick={load}>
      <RefreshCw class={loading ? 'spin' : ''} size={15}/>
    </button>
    {#if admin}
      <button class="btn primary" disabled={busy || !data} onclick={() => edit()}><Plus size={16}/> New skill</button>
    {/if}
  {/snippet}
  {@render sections()}
  <p class="page-note">
    Use <code>$skill-name</code> in your prompt.
    <HelpLink page="workspace" section="skills"/>
  </p>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if data?.skills.length}
    <div class="catalog surface">
      {#each skills as skill (skill.id)}
        <article>
          <details>
            <summary>
              <ChevronRight class="chevron" size={15}/>
              <div class="grow">
                <div class="row wrap">
                  <code class="accent">${skill.name}</code>
                  <small class="dim">{skill.builtin ? 'Built-in' : 'Project'}</small>
                  {#if !skill.enabled}<small class="warn">Disabled</small>{/if}
                  {#if admin && !skill.builtin && !skill.everyone && !skill.users.length}
                    <small class="warn">Unassigned</small>
                  {/if}
                </div>
                <div class="description">{skill.description}</div>
              </div>
              <small class="dim">{triggerLabel(skill)}</small>
            </summary>
            <div class="instructions">
              {#if admin && !skill.builtin}
                <p class="row small dim"><Users size={14}/>{skill.everyone ? 'Everyone in the project' : skill.users.map(person).join(', ') || 'No current members assigned'}</p>
              {/if}
              <Markdown text={skill.body}/>
            </div>
          </details>
          {#if admin && !skill.builtin}
            <div class="row controls">
              <button class="icon" disabled={busy || loading} aria-label={'Edit ' + skill.name} title="Edit skill" onclick={() => edit(skill)}>
                <Pencil size={14}/>
              </button>
              <button class="btn compact" disabled={busy || loading} aria-label={(skill.enabled ? 'Disable ' : 'Enable ') + skill.name}
                onclick={() => toggle(skill)}>{skill.enabled ? 'Disable' : 'Enable'}</button>
            </div>
          {/if}
        </article>
      {:else}
        <p class="empty">No skills match these filters.</p>
      {/each}
    </div>
  {:else if data}
    <p class="empty">No skills available for this project yet.</p>
  {/if}
</WorkspacePage>

{#if draft && data && admin}
  <Dialog title={draft.id ? 'Edit skill' : 'New skill'} close={() => draft = undefined}>
    {#snippet actions()}
      <HelpLink page="workspace" section="skills"/>
    {/snippet}
    <form class="fields" onsubmit={save}>
      <label class="field">Skill name
        <input data-focus required class="mono" aria-label="Skill name" bind:value={draft.name} maxlength="63"
          pattern="[a-z][a-z0-9\-]*" title="Start with a–z. Use a–z, 0–9 and hyphens."
          placeholder="check-release" autocapitalize="off" spellcheck="false"/>
        <small>Start with a–z. Use a–z, 0–9 and hyphens.</small>
      </label>
      <label class="field">Description
        <input required bind:value={draft.description} maxlength="240" placeholder="When should this skill be used?"/>
        {#if bytes(draft.description) > 240}<small><span class="warn">Limit the description to 240 bytes.</span></small>{/if}
      </label>
      <label class="field">Instructions
        <textarea required aria-label="Instructions" rows="5" bind:value={draft.body} placeholder="Write the steps in Markdown…"></textarea>
        {#if bytes(draft.body) > 8192}<small><span class="warn">Limit instructions to 8,192 bytes.</span></small>{/if}
      </label>
      <div class="row">
        <label class="field grow">Apply automatically
          <select aria-label="Apply automatically" bind:value={draft.trigger}>
            {#each Object.entries(triggers) as [key, value]}
              <option value={key}>{key === 'manual' ? 'Never · manual only' : value}</option>
            {/each}
          </select>
        </label>
        <label class="row enabled"><input type="checkbox" bind:checked={draft.enabled}/>Enabled</label>
      </div>
      <div class="field">
        <div class="row wrap">
          <h3 class="grow">Available to</h3>
          <div class="segments" role="group" aria-label="Available to">
            <button type="button" aria-pressed={!selected} onclick={() => selected = false}>Everyone</button>
            <button type="button" aria-pressed={selected} onclick={() => selected = true}>Selected members</button>
          </div>
        </div>
        {#if selected}
          <div class="members">
            {#each data.members as login}
              <label class="row"><input type="checkbox" bind:group={draft.users} value={login}/>{person(login)}</label>
            {/each}
          </div>
          {#if !draft.users.length}<small>Select at least one member.</small>{/if}
        {/if}
      </div>
      {#if editError}<p class="alert" role="alert">{editError}</p>{/if}
      <div class="actions">
        <button type="button" class="btn" onclick={() => draft = undefined}>Cancel</button>
        <button type="submit" class="btn primary" disabled={busy || invalid}>{draft.id ? 'Save changes' : 'Create skill'}</button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .catalog { padding-inline: var(--panel-padding) }
  article + article { border-top: 1px solid var(--line) }
  article { padding: 14px 0; display: flex; align-items: flex-start; gap: 16px }
  details { flex: 1; min-width: 0; overflow-wrap: anywhere }
  summary { display: flex; gap: 9px; align-items: center; cursor: pointer; list-style: none }
  summary::-webkit-details-marker { display: none }
  summary :global(.chevron) { color: var(--dim); transition: transform .12s }
  details[open] :global(.chevron) { transform: rotate(90deg) }
  summary code { font-size: 13px; font-weight: 550 }
  .description { font-size: 12px; color: var(--soft); margin-top: 3px }
  .instructions { margin: 12px 0 4px 24px; padding: 12px; border-radius: 7px; background: var(--bg); font-size: 13px }
  .instructions p { margin-bottom: 12px }
  .controls { gap: 4px; margin-top: 5px }
  .enabled { margin: 26px 0 0 12px }
  input[type=checkbox] { width: auto; accent-color: var(--accent) }
  .members { max-height: 150px; overflow: auto; padding: 6px 12px; background: var(--bg); border-radius: 7px }
  .members label { cursor: pointer; padding: 5px 0; font-weight: 400; overflow-wrap: anywhere }
  @media (max-width: 650px) {
    article { flex-direction: column; gap: 3px }
    details { width: 100% }
    .controls { margin-left: auto }
    .instructions { margin-left: 0 }
  }
</style>
