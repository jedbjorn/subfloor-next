<script lang="ts">
  import { untrack } from 'svelte'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import MachineWork from './MachineWork.svelte'
  import MachineFit from './MachineFit.svelte'
  import { api, ApiError, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { platforms, requirements, type Registration, type RequestChange } from './environments'

  let { edit, now, close, saved }: {
    edit: RequestChange; now: number; close: () => void; saved: () => void
  } = $props()
  const current = untrack(() => edit)
  const inventory = 'inventory' in current ? current.inventory : undefined
  const request = 'request' in current ? current.request : inventory?.request
  const project = request?.project_id ?? ws.project!.id
  const revision = inventory?.request_revision ?? request!.revision
  const changing = request?.status === 'pending'
  const title = current.action === 'cancel' ? 'Cancel request' : current.action === 'offer' ? 'Offer machine'
    : current.action === 'block' ? 'Needs setup' : changing ? 'Change request' : 'Request a dev machine'
  let kind = $state<Registration['kind']>(request?.kind ?? 'vm')
  let platform = $state<Registration['platform']>(request?.platform ?? 'linux')
  let selected = $state(request?.packs.slice() ?? [])
  let compatible = $derived(inventory?.packs.filter(p => p.platforms.includes(platform)) ?? [])
  let packs = $derived(compatible.filter(p => selected.includes(p.id)).map(p => p.id))
  let note = $state(inventory ? request?.note ?? '' : '')
  let busy = $state(false)
  let stale = $state(false)
  let error = $state('')

  function toggle(id: string, requires: string | null, enabled: boolean) {
    if (!enabled) selected = selected.filter(pack => pack !== id)
    else {
      if (requires && !selected.includes(requires)) selected.push(requires)
      selected.push(id)
    }
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    if (busy || stale) return
    busy = true
    error = ''
    const { action } = current
    try {
      await api('/projects/' + project + '/environments/request', {
        action, revision, note: action === 'cancel' ? undefined : note.trim(),
        ...(action === 'request' && { kind, platform, packs }),
        ...(current.action === 'offer' && { id: current.machine.id, machine_revision: current.machine.revision,
          pause_revision: current.machine.pause_revision }),
      }, AbortSignal.timeout(15_000))
      saved()
    } catch (e) {
      stale = e instanceof ApiError && [403, 404, 409].includes(e.status)
      error = e instanceof ApiError ? message(e) : 'Couldn’t confirm the update. Close this dialog to check the latest request.'
      if (e instanceof ApiError && [403, 404].includes(e.status)) void ws.refresh()
    } finally { busy = false }
  }
</script>

<Dialog {title} close={() => { if (!busy) close() }}>
  <form class="fields" onsubmit={submit}>
    {#if current.action === 'request'}
      <p><strong>{ws.project!.name}</strong> · {request
        ? changing ? 'Replaces the pending request.' : 'Replaces the request and its answer.'
        : 'Your active target stays the same.'}
        <HelpLink page="admin" section="request-a-dev-machine"/></p>
      <div class="pair">
        <label class="field">Connection
          <select bind:value={kind} data-focus>
            <option value="vm">VM · libvirt</option>
            <option value="tailscale">Tailscale device</option>
          </select>
        </label>
        <label class="field">Operating system
          <select bind:value={platform}>
            {#each Object.entries(platforms).filter(([id]) => id !== 'unknown') as [key, name]}
              <option value={key}>{name}</option>
            {/each}
          </select>
        </label>
      </div>
      <fieldset>
        <legend>Required add-ons</legend>
        {#each compatible as pack (pack.id)}
          {const requiredBy = $derived(compatible.find(p => p.requires === pack.id && packs.includes(p.id)))}
          <label class="row">
            <input type="checkbox" checked={packs.includes(pack.id)} disabled={!!requiredBy}
              onchange={e => toggle(pack.id, pack.requires, e.currentTarget.checked)}/>
            {pack.name}
            {#if requiredBy}<small class="dim">Required by {requiredBy.name}</small>{/if}
          </label>
        {/each}
      </fieldset>
    {:else}
      <div>
        <h3>{request!.project_name}</h3>
        <p>{requirements(request!, inventory?.packs)}</p>
        {#if request!.note}<p class="dim">{request!.note}</p>{/if}
      </div>
      {#if current.action === 'cancel'}
        <p>Cancel this request? Your environments stay the same.</p>
      {:else if current.action === 'offer'}
        <div>
          <h3>{current.machine.name} · {platforms[current.machine.platform]}</h3>
          <MachineFit machine={current.machine} match={current.match} {now}/>
        </div>
        <div>
          <small class="dim">Assignments as of {timestamp(current.asOf, true)}</small>
          <MachineWork machine={current.machine}/>
        </div>
        <p>Attach with requested add-ons. Capacity stays shared. The project needs its own check.</p>
      {:else}
        <p>Explain what’s missing. Sending closes the request.</p>
      {/if}
    {/if}
    {#if current.action !== 'cancel'}
      <label class="field">
        <span>{inventory ? 'Setup note' : 'Answer'}{current.action === 'block' ? '' : ' · optional'}</span>
        <input bind:value={note} maxlength="300" required={current.action === 'block'} disabled={busy}
          placeholder={inventory ? 'Any extra tools or setup?' : 'What should the project admin do next?'}/>
        <small>Visible to project admins and server owner. Omit private and production data.</small>
      </label>
    {/if}
    {#if error}<p class="alert" role="alert">{error}{stale ? ' Close to refresh.' : ''}</p>{/if}
    <div class="actions">
      <button type="button" class="btn" disabled={busy} onclick={close}>{current.action === 'cancel' ? 'Keep request' : 'Cancel'}</button>
      <button type="submit" class={['btn', current.action === 'cancel' ? 'danger' : 'primary']}
        disabled={busy || stale || (current.action === 'block' && !note.trim())}>
        {current.action === 'request' ? (changing ? 'Save changes' : 'Send request') : current.action === 'block' ? 'Send answer' : title}
      </button>
    </div>
  </form>
</Dialog>

<style>
  form { overflow-wrap: anywhere }
  .pair { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(158px,100%),1fr)); gap: 12px }
  fieldset { border: 0; padding: 0; margin: 0 }
  legend { padding: 0; font-size: 13px; font-weight: 500; margin-bottom: 5px }
  .row { cursor: pointer; min-height: 34px }
  input[type=checkbox] { width: 16px; height: 16px; margin: 0; accent-color: var(--accent) }
</style>
