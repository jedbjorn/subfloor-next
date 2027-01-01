<script lang="ts">
  import { Button, Card, Checkbox, Dialog, Empty, Field, Picker, Segmented, Status } from './lib/ui'
  import { untrack, type Snippet } from 'svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import Plus from '@lucide/svelte/icons/plus'
  import Pencil from '@lucide/svelte/icons/pencil'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Users from '@lucide/svelte/icons/users'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { filled, merged } from './lastSave'
  import InstructionText from './InstructionText.svelte'

  let { sections }: { sections: Snippet } = $props()
  const triggers = {
    manual: 'Manual', ask: 'Ask', build: 'Build', sprint: 'Sprint', always: 'Every prompt',
  }
  const ROLES = ['PLN', 'DEV', 'REV', 'ADM']
  interface Skill {
    id: string
    name: string
    description: string
    body: string
    trigger: keyof typeof triggers | 'starter'
    builtin: boolean
    /** The role whose New chat card gives it. */
    role?: string
    /** The roles it is for; empty is every role. */
    roles?: string[]
    everyone: boolean
    users: string[]
    enabled: boolean
  }
  interface Catalog { members: string[]; skills: Skill[] }
  type Draft = Omit<Skill, 'id' | 'roles'> & { id?: string; roles: string[] }

  const bytes = (value: string) => new TextEncoder().encode(value).length
  const person = (login: string) => login === 'local' ? 'Host operator' : login
  function triggerLabel(skill: Skill) {
    if (skill.role) return skill.role + ' card'
    if (skill.builtin && skill.name === 'configure-dev') return 'ADM setup'
    if (skill.builtin && skill.name === 'manage-fleet') return 'DevOps'
    if (skill.trigger === 'starter') return 'Card'
    const roles = skill.roles ?? []
    const only = roles.length < ROLES.length ? roles.join(', ') : ''
    return only && skill.trigger === 'manual' ? only : [only, triggers[skill.trigger]].filter(Boolean).join(' · ')
  }
  let endpoint = $derived('/projects/' + ws.project!.id + '/skills')
  let admin = $derived(ws.project!.role === 'admin')
  let data = $state.raw<Catalog>()
  let draft = $state<Draft>()
  let opened: Skill | undefined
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
    bytes(draft.body) > 262144 || bytes(draft.description) > 240 || (selected && !draft.users.length) || !draft.roles.length)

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
    opened = skill
    draft = skill ? { ...skill, users: [...skill.users], roles: skill.roles?.length ? [...skill.roles] : [...ROLES] } : {
      name: '', description: '', body: '', users: [], everyone: true, roles: [...ROLES],
      trigger: 'manual', builtin: false, enabled: true,
    }
    editError = ''
  }

  /** What a save sends. No roles are every role, no people with `everyone` are all of them. */
  const fields = ({ name, description, body, trigger, enabled, everyone, users, roles }: Omit<Skill, 'id' | 'builtin'>) =>
    ({ name, description, body, trigger, enabled, everyone, users: everyone ? [] : users, roles: roles?.length ? roles : ROLES })
  /** The list is read once: what a save leaves alone is read right before it. */
  async function live(id: string) {
    const skill = (await api<Catalog>(endpoint)).skills.find(s => s.id === id)
    if (!skill) throw new Error('This skill is no longer there.')
    return skill
  }

  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (!draft || busy || invalid || !admin) return
    busy = true
    editError = ''
    try {
      const form = fields({ ...$state.snapshot(draft), everyone: !selected })
      const save = opened ? merged(fields(opened), form, fields(await live(opened.id))) : form
      // No one or no role left after two changes at once: then as this form has it.
      await api(endpoint, { id: opened?.id, ...save, roles: filled(save.roles, form.roles),
        users: save.everyone ? [] : filled(save.users, form.users) })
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
      await api(endpoint, { id: skill.id, ...fields(await live(skill.id)), enabled: !skill.enabled })
      await load()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<WorkspacePage title="Settings" search="Search skills" bind:query tabs={sections}>
  {#snippet filters()}
    <Picker label="Skill source" bind:value={scope}>
      <option value="all">All skills</option>
      <option value="project">Project</option>
      <option value="builtin">Built-in</option>
    </Picker>
  {/snippet}
  {#snippet actions()}
    <button class="icon" aria-label="Refresh skills" title="Refresh skills" disabled={busy || loading} onclick={load}>
      <RefreshCw class={loading ? 'spin' : ''} size={15}/>
    </button>
    {#if admin}
      <Button variant="primary" disabled={busy || !data} onclick={() => edit()}><Plus size={16}/> New skill</Button>
    {/if}
  {/snippet}
  <p class="page-note">
    Use <code>$skill-name</code> in your prompt.
  </p>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if data?.skills.length}
    <Card class="catalog">
      {#each skills as skill (skill.id)}
        <article>
          <details>
            <summary>
              <ChevronRight class="chevron" size={15}/>
              <div class="grow">
                <div class="row wrap">
                  <code class="accent">${skill.name}</code>
                  <small class="dim">{skill.builtin ? 'Built-in' : 'Project'}</small>
                  {#if !skill.enabled}<small><Status state="stopped" label="Disabled" size="dense" written/></small>{/if}
                  {#if admin && !skill.builtin && !skill.everyone && !skill.users.length}
                    <small><Status state="warning" label="Unassigned" size="dense" written/></small>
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
              <InstructionText text={skill.body} label={'Instructions for ' + skill.name}/>
            </div>
          </details>
          {#if admin && !skill.builtin}
            <div class="row controls">
              <button class="icon" disabled={busy || loading} aria-label={'Edit ' + skill.name} title="Edit skill" onclick={() => edit(skill)}>
                <Pencil size={14}/>
              </button>
              <Button size="sm" disabled={busy || loading} aria-label={(skill.enabled ? 'Disable ' : 'Enable ') + skill.name}
                onclick={() => toggle(skill)}>{skill.enabled ? 'Disable' : 'Enable'}</Button>
            </div>
          {/if}
        </article>
      {:else}
        <Empty>No skills match these filters.</Empty>
      {/each}
    </Card>
  {:else if data}
    <Empty>No skills available for this project yet.</Empty>
  {/if}
</WorkspacePage>

{#if draft && data && admin}
  <Dialog title={draft.id ? 'Edit skill' : 'New skill'} close={() => draft = undefined}>
    <form class="fields" onsubmit={save}>
      <Field label="Skill name">
        <input data-focus required class="mono" aria-label="Skill name" bind:value={draft.name} maxlength="63"
          pattern="[a-z][a-z0-9\-]*" title="Start with a–z. Use a–z, 0–9 and hyphens."
          placeholder="check-release" autocapitalize="off" spellcheck="false"/>
        <small>Start with a–z. Use a–z, 0–9 and hyphens.</small>
      </Field>
      <Field label="Description">
        <input required bind:value={draft.description} maxlength="240" placeholder="When should this skill be used?"/>
        {#if bytes(draft.description) > 240}<small><span class="warn">Limit the description to 240 bytes.</span></small>{/if}
      </Field>
      <Field label="Instructions">
        <textarea required aria-label="Instructions" rows="5" bind:value={draft.body} placeholder="Write the steps in Markdown…"></textarea>
        {#if bytes(draft.body) > 262144}<small><span class="warn">Limit instructions to 256 KiB.</span></small>{/if}
      </Field>
      <div class="row">
        <Field label="Apply automatically" class="grow">
          <Picker label="Apply automatically" bind:value={draft.trigger}>
            {#each Object.entries(triggers) as [key, value]}
              <option value={key}>{key === 'manual' ? 'Never · manual only' : value}</option>
            {/each}
          </Picker>
        </Field>
        <Checkbox bind:checked={draft.enabled} class="enabled">Enabled</Checkbox>
      </div>
      <div class="field">
        <div class="row wrap">
          <h3 class="grow">Available to</h3>
          <Segmented label="Available to">
            <button type="button" aria-pressed={!selected} onclick={() => selected = false}>Everyone</button>
            <button type="button" aria-pressed={selected} onclick={() => selected = true}>Selected members</button>
          </Segmented>
        </div>
        {#if selected}
          <div class="members">
            {#each data.members as login}
              <Checkbox bind:group={draft.users} value={login}>{person(login)}</Checkbox>
            {/each}
          </div>
          {#if !draft.users.length}<small>Select at least one member.</small>{/if}
        {/if}
      </div>
      <div class="field" role="group" aria-label="Roles">
        <h3>Roles</h3>
        <div class="row wrap roles">
          {#each ROLES as role}
            <Checkbox bind:group={draft.roles} value={role}>{role}</Checkbox>
          {/each}
        </div>
        {#if !draft.roles.length}<small>Select at least one role.</small>{/if}
      </div>
      {#if editError}<p class="alert" role="alert">{editError}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={() => draft = undefined}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={busy || invalid}>{draft.id ? 'Save changes' : 'Create skill'}</Button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  :global(.surface.catalog) { padding-inline: var(--panel-padding) }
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
  .instructions p { margin-bottom: 10px }
  .controls { gap: 4px; margin-top: 5px }
  .fields :global(.enabled) { margin: 26px 0 0 12px }
  .members { max-height: 150px; overflow: auto; padding: 6px 12px; background: var(--bg); border-radius: 7px }
  .members :global(.checkbox) { padding: 5px 0; font-weight: 400; overflow-wrap: anywhere }
  .roles { gap: 6px 18px }
  @media (max-width: 650px) {
    article { flex-direction: column; gap: 3px }
    details { width: 100% }
    .controls { margin-left: auto }
    .instructions { margin-left: 0 }
  }
</style>
