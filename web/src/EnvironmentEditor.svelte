<script lang="ts">
  import { untrack } from 'svelte'
  import MachineFields from './MachineFields.svelte'
  import MachineWork from './MachineWork.svelte'
  import NamedChecks, { checkIssue } from './NamedChecks.svelte'
  import { registration, kinds, platforms, supportsTest, toolStatus, sharedRunner, needsSharedRunner, runnerSetup,
    type ServerMachine, type Environment, type Inventory, type Pack, type Registration } from './environments'
  import { api, ApiError, message } from './api'
  import { merged } from './lastSave'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Dialog, Field, Picker } from './lib/ui'

  type Action =
    | { action: 'add'; platform?: Registration['platform'] }
    | { action: 'machine' | 'maintenance'; machine: ServerMachine; asOf: string }
    | { action: 'edit' | 'activate' | 'detach'; target: Environment }
    | { action: 'pack'; target: Environment; pack: Pack; change?: 'year' | 'update' }
  let { edit, available, catalog, now, close, saved }: {
    edit: Action; available: ServerMachine[]; catalog: Pack[]; now: number
    close: (stale: boolean) => void; saved: (id: string, added: boolean) => void
  } = $props()
  const current = untrack(() => edit)
  const target = 'target' in current ? current.target : undefined
  const pack = current.action === 'pack' ? current.pack : undefined
  const source = 'machine' in current ? current.machine : undefined
  const maintenance = current.action === 'maintenance'
  const attached = source?.projects.filter(p => p.attached).length
  const compatible = untrack(() => available.filter(m => current.action !== 'add' || !current.platform || m.platform === current.platform))
  const enabled = !!pack && target!.packs.includes(pack.id)
  const change = current.action === 'pack' && current.change
  const removing = enabled && !change
  const selectYear = pack?.id === 'revit' && (!enabled || change === 'year')
  const years = target?.observation?.revit_years ?? []
  let year = $state(target?.revit_year ?? '')
  let dependency = $derived(catalog.find(p => p.id === pack?.requires))
  const title = current.action === 'add' ? 'Add environment'
    : maintenance ? (source?.paused ? 'Resume' : 'Pause new work')
    : current.action === 'machine' ? 'Edit machine'
    : current.action === 'activate' ? 'Change dev target'
    : current.action === 'detach' ? 'Detach environment'
    : change === 'year' ? 'Change Revit year'
    : change === 'update' ? 'Update ' + pack!.name
    : pack ? (removing ? 'Remove ' : 'Add ') + pack.name : 'Configure environment'
  let selected = $state(compatible[0]?.id ?? '')
  let shared = $derived(compatible.find(m => m.id === selected)?.pooled)
  let machine = $state<Registration>(source ? {
    kind: 'tailscale', address: source.address, name: source.name,
    platform: source.platform === 'unknown' ? 'linux' : source.platform, runner: source.runner,
  } : registration(current.action === 'add' ? current.platform : undefined))
  let verify = $state(target?.verify ?? '')
  let drive = $state(target?.live_drive ?? '')
  let checks = $state(target?.named_checks?.map(c => ({ ...c })) ?? [])
  let invalid = $derived((current.action === 'edit' || current.action === 'activate') && checks.length > 0 &&
    (!verify.trim() || checks.some(checkIssue)))
  const example = target?.platform === 'windows'
    ? `# Adapt the server, route and expected result.
$app = Start-Process python -ArgumentList '-m http.server 8090 --bind 127.0.0.1' -PassThru
try {
  Start-Sleep 1
  $page = Invoke-WebRequest http://127.0.0.1:8090/index.html -UseBasicParsing
  if ($page.Content -notmatch 'Expected text') { throw 'Page check failed' }
  Write-Output "Found expected text on /index.html"
} finally {
  Stop-Process -Id $app.Id
}`
    : `# Adapt the server, route and expected result.
python3 -m http.server 8090 --bind 127.0.0.1 &
trap 'kill "$!"' EXIT
url=http://127.0.0.1:8090/index.html
curl -fs --retry 5 --retry-connrefused --retry-delay 1 "$url" > "$TMPDIR/page"
grep -Fo 'Expected text' "$TMPDIR/page"
# To capture the page with Firefox on Linux, uncomment:
# firefox --headless --screenshot "$SF_PROOF_DIR/page.png" "$url"`
  let busy = $state(false)
  let stale = $state(false)
  let note = $state('')
  let forget = $state(false)
  let error = $state('')
  const endpoint = '/projects/' + ws.project?.id + '/environments'

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    if (busy || stale || invalid) return
    busy = true
    error = ''
    try {
      if (source) {
        if (maintenance) {
          await api('/machines/' + source.id + '/pause', {
            paused: !source.paused, revision: source.revision, pause_revision: source.pause_revision,
            pause_note: source.paused ? undefined : note.trim(),
          })
        } else {
          await api('/machines/' + source.id, { registration: machine, revision: source.revision, remove: forget })
        }
        saved(source.id, false)
      } else if (target) {
        const packs = new Set(target.packs)
        if (pack) {
          if (removing) packs.delete(pack.id)
          else if (!enabled) {
            if (pack.requires) packs.add(pack.requires)
            packs.add(pack.id)
          }
        }
        const fields = ({ verify, packs, named_checks, live_drive }: Environment) => ({ verify, packs, named_checks, live_drive })
        const configured = async () => {
          const { environments } = await api<Inventory>(endpoint)
          const live = environments.find(e => e.id === target.id)
          if (!live) throw new Error('This machine is no longer attached to the project.')
          return merged(fields(target), { verify: verify.trim(), packs: [...packs],
            named_checks: target.named_checks && $state.snapshot(checks), live_drive: drive.trim() }, fields(live))
        }
        await api(endpoint, current.action === 'detach' ? { id: target.id, revision: target.settings_revision, action: 'detach' } : {
          id: target.id, action: 'configure', ...await configured(), activate: current.action === 'activate',
          revit_year: selectYear ? year : undefined,
          update_pack: change === 'update' ? pack?.id : undefined,
        })
        saved(target.id, false)
      } else {
        const result = await api<{ id: string }>(endpoint, selected
          ? { action: shared ? 'prepare_dev' : 'attach', id: selected }
          : { action: 'register', machine })
        saved(result.id, true)
      }
    } catch (e) {
      error = message(e)
      stale = (maintenance || !!target) && e instanceof ApiError && e.status === 409
      if (e instanceof ApiError && [403, 404].includes(e.status)) void ws.refresh()
    }
    finally { busy = false }
  }
</script>

<Dialog title={forget ? 'Forget machine' : title} close={() => { if (!busy) close(stale) }}>
  <form class="fields" onsubmit={submit}>
    {#if forget}
      <p>Forget {source?.name} on this server? The machine stays intact.</p>
    {:else if current.action === 'add'}
      {#if compatible.length}
        <Field label="Machine">
          <Picker bind:value={selected}>
            {#each compatible as m}
              <option value={m.id}>{m.name} · {m.pooled ? 'Shared test machine' : kinds[m.kind]} · {platforms[m.platform]}{m.paused ? ' · paused' : ''}</option>
            {/each}
            <option value="">Register a new machine</option>
          </Picker>
        </Field>
      {/if}
      {#if shared}
        <p class="dim small">Set up this project’s dev checks. The machine stays shared and your current dev target stays active.</p>
      {:else if selected}
        <p class="dim small">Reuse the connection with separate project checks. Active target unchanged.</p>
      {:else}
        <MachineFields bind:machine/>
        <p class="dim small">Your active dev target stays the same.</p>
      {/if}
    {:else if source}
      <div>
        <h3>{source.name}</h3>
        {#if 'asOf' in current}<small class="dim">Assignments as of {new Date(current.asOf).toLocaleString()}</small>{/if}
      </div>
      <MachineWork machine={source}/>
      {#if source.box}<p class="dim small">All projects share this test box. The table shows dev assignments and accepted work.</p>{/if}
      {#if maintenance}
        {#if source.paused}
          {#if source.pause_note}<p class="warn small">{source.pause_note}</p>{/if}
          <p>Allow new builds and sprints again? This clears the maintenance note.</p>
        {:else}
          <p>Pause new builds and sprints for all projects here. Accepted work can still run.</p>
          <Field label="Maintenance note">
            <input data-focus bind:value={note} maxlength="200" placeholder="Updating the SDK" disabled={busy}/>
            <small>Optional · Visible to project admins.</small>
          </Field>
        {/if}
      {:else}
        <p class="small dim">Affects {attached} attached {attached === 1 ? 'project' : 'projects'}.</p>
        {#if source.in_flight || source.queued || source.follow_ups}
          <p class="warn small">Changes can invalidate checks for assigned work.</p>
        {/if}
        <MachineFields bind:machine existing={source.platform !== 'unknown'} shared={sharedRunner(source)}/>
      {/if}
    {:else if target}
      <h3>{target.name}{target.name === kinds[target.kind] ? '' : ' · ' + kinds[target.kind]} · {platforms[target.platform]}</h3>
      {#if target.paused}<p class="warn small">New work paused for maintenance{target.pause_note ? ' · ' + target.pause_note : ''}</p>{/if}
      {#if current.action === 'detach'}
        <p>Remove this project’s checks, Live drive script and add-ons on this machine?</p>
      {:else if pack}
        {#if removing}
          <p>Remove {pack.name} v{target.pack_versions[pack.id]} from this project only? Installed tools stay in place.</p>
        {:else}
          <div class="preview small">
            <h3>{pack.name} {change === 'update' ? 'v' + target.pack_versions[pack.id] + ' → ' : ''}v{change === 'year' ? target.pack_versions[pack.id] : pack.version}
              · {toolStatus(target, pack.id, now)}</h3>
            <p>{pack.summary} For {ws.project!.name} only.{sharedRunner(target) ? '' : ' Install tools separately.'}</p>
            {#if dependency}
              <p>{target.packs.includes(dependency.id) ? 'Uses' : 'Also enables'} {dependency.name} v{target.pack_versions[dependency.id] ?? dependency.version}
                · {toolStatus(target, dependency.id, now)}</p>
            {/if}
          </div>
          {#if selectYear}
            <Field label="Revit year">
              <!-- A list to type into, not a Picker: a year this machine has not reported yet is allowed. -->
              <input aria-label="Revit year" inputmode="numeric" pattern={'20[0-9]{2}'} title="Enter a year from 2000 to 2099"
                maxlength="4" placeholder="Newest installed" list="revit-years" bind:value={year}/>
              <datalist id="revit-years">{#each years as value}<option value={value}></option>{/each}</datalist>
              <small>{years.length ? 'Detected · ' + years.join(', ') : 'No years reported.'}</small>
            </Field>
            {#if year && year.length === 4 && !years.includes(year)}
              <small class="warn">Verification needs Revit {year} on this runner.</small>
            {/if}
          {/if}
          {#if needsSharedRunner(target)}
            <p class="small">{runnerSetup(target)}</p>
          {:else if sharedRunner(target) && target.observation && !target.observation.runner}
            <p class="small warn">{target.observation.detail}</p>
          {:else if !target.has_runner && !target.box?.live}
            <p class="small warn">Ask the server owner to pair the runner before testing.</p>
          {:else if target.observation && !supportsTest(target, pack)}
            <p class="small warn">The runner did not report support for this setup test.</p>
          {/if}
        {/if}
      {:else}
        {#if current.action === 'activate'}
          <p>Use this target and its checks for future builds and sprints?</p>
        {/if}
        <Field label="Verification command">
          <textarea data-focus class="mono" rows="4" maxlength="8192" bind:value={verify}
            placeholder={target.platform === 'windows' ? 'dotnet test' : 'npm test'}></textarea>
          <small>{target.kind === 'local' ? 'Runs in a clean copy on the server. Let it use a free port, not a fixed one.' :
            'Runs in a temporary checkout on the dev machine.'}</small>
        </Field>
        {#if !verify.trim()}
          <small class="warn">{checks.length ? 'Enter a command to run additional checks.' : 'Sprints need a saved check for verification.'}</small>
        {/if}
        {#if target.named_checks}
          <NamedChecks bind:checks windows={target.platform === 'windows'}
            needsUpdate={target.kind !== 'local' && !!target.observation?.runner && !target.observation.named_checks}/>
        {/if}
        <div class="field">
          <div class="row wrap">
            <label class="grow" for="live-drive-script">Live drive script <span class="dim">· optional</span></label>
            {#if !drive.trim()}
              <button type="button" class="link small" onclick={() => drive = example}>Use HTTP example</button>
            {/if}
          </div>
          <textarea id="live-drive-script" class="mono" rows={drive ? 7 : 3} maxlength="8192"
            spellcheck="false" autocapitalize="off" bind:value={drive}
            placeholder={target.platform === 'windows' ? '.\\tests\\drive.ps1' : 'sh tests/drive.sh'}></textarea>
          <small>Fresh checkout. Members see this script. No secrets or production data.</small>
          {#if target.observation?.live_drive === false}
            <small class="warn">{target.kind === 'local' ? 'Install Python 3 on the dev host.' : 'Update the runner for Live drive.'}</small>
          {/if}
        </div>
      {/if}
    {/if}
    {#if invalid}<p class="warn small" role="status">Complete all checks before saving.</p>{/if}
    {#if error}<p class="alert" role="alert">{error}{stale ? ' Close this dialog and review the refreshed machine.' : ''}</p>{/if}
    <div class="actions">
      {#if source && !source.pooled && !maintenance && !source.projects.length && !forget}
        <button type="button" class="link remove" onclick={() => forget = true}>Forget machine</button>
      {/if}
      <Button type="button" disabled={busy} onclick={() => close(stale)}>Cancel</Button>
      <Button type="submit" variant={removing || forget || current.action === 'detach' ? 'danger' : 'primary'} disabled={busy || stale || invalid}>
        {forget ? 'Forget machine' : current.action === 'activate' ? 'Use for dev' : change === 'year' ? 'Save year' : current.action === 'machine' || current.action === 'edit' ? 'Save changes' : title}
      </Button>
    </div>
  </form>
</Dialog>

<style>
  p, h3 { overflow-wrap: anywhere }
  .remove { margin-right: auto; color: var(--red) }
  .preview { display: grid; gap: 6px }
</style>
