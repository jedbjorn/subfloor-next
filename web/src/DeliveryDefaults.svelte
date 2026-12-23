<script lang="ts">
  import { untrack } from 'svelte'
  import Dialog from './Dialog.svelte'
  import DevSetup from './DevSetup.svelte'
  import { devSetup } from './devSetup.svelte'
  import { direct, quality, repairLimit, unitChoices, type Policy, type Slot } from './deliveryDefaults'
  import { helperChoices, helperLabel, fallbackLabel } from './mixed'
  import { models, workloads } from './models.svelte'
  import { api, ApiError, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Checkbox, Segmented } from './lib/ui'

  let { close }: { close: (saved?: boolean) => void } = $props()
  const resume = untrack(() => devSetup.paused?.defaults)
  if (resume) devSetup.origin = undefined
  const project = ws.project!.id
  const user = ws.data!.user
  const original = resume?.original ?? ws.data!.delivery_defaults!
  let values = $state(resume?.values ?? structuredClone(original))
  const slots = ['quick', 'medium', 'big'] as const
  const options = helperChoices()
  let busy = $state(false)
  let error = $state('')
  let selected = $derived(slots.some(slot => values[slot].helpers.length))
  let stale = $derived(JSON.stringify(original) !== JSON.stringify(ws.data!.delivery_defaults) ||
    (selected && JSON.stringify(helperChoices()) !== JSON.stringify(options)))
  let needsDrive = $derived(!ws.project!.live_drive.trim() || !ws.project!.verify.trim())
  let changed = $derived(JSON.stringify(values) !== JSON.stringify(original))

  function style(slot: Slot, review: boolean) {
    if (values[slot].review !== review)
      values[slot] = { ...(review ? quality : direct), helpers: values[slot].helpers }
  }

  function drive(policy: Policy, enabled: boolean) {
    policy.live_drive = enabled
    policy.repairs = repairLimit(policy.repairs, enabled)
  }

  async function save() {
    if (busy || ws.stale || stale || !changed) return
    busy = true
    error = ''
    try {
      await api('/projects/' + project + '/delivery-defaults', { project, user, expected: original, defaults: values })
      await ws.refresh()
      close(true)
    } catch (e) {
      error = message(e)
      if (e instanceof ApiError && e.status === 409) await ws.refresh()
    } finally { busy = false }
  }
</script>

<Dialog title="Delivery defaults" close={() => { if (!busy) close() }}>
  <div class="fields" inert={busy}>
    <p>Your defaults for <strong>{ws.project!.name}</strong>. Direct runs saved checks. Quality requires a check and REV.</p>
    <button class="link both" onclick={() => { style('quick', true); style('medium', true) }}>Use Quality for quick and medium</button>
    {#each slots as slot}
      {const policy = $derived(values[slot])}
      {const lead = $derived(models.resolve('DEV', {workload: slot}))}
      <section>
        <div class="row wrap">
          <h3 class="grow">{workloads[slot]}</h3>
          <Segmented label={workloads[slot]}>
            <button aria-pressed={!policy.review} onclick={() => style(slot, false)}>Direct</button>
            <button aria-pressed={policy.review} onclick={() => style(slot, true)}>Quality</button>
          </Segmented>
        </div>
        {#if policy.review}{@render checks(policy, workloads[slot])}{/if}
        {#if options.length || policy.helpers.length}
          <details>
            <summary>Mixed helpers · {policy.helpers.length ? policy.helpers.length + ' allowed' : 'Off'}</summary>
            <p class="dim">Paid calls, one at a time. DEV shares text with the latest presets and fallbacks.</p>
            {#each options as option}
              <Checkbox value={option.workload} bind:group={values[slot].helpers}>
                <span>{workloads[option.workload]} · {helperLabel(option.expected)}
                  {#if option.expected_fallback}<br/>{fallbackLabel(option.expected_fallback)}{/if}
                </span>
              </Checkbox>
            {/each}
            {#if policy.helpers.length}
              <button class="link" onclick={() => policy.helpers = []}>Turn off mixed helpers</button>
            {/if}
          </details>
          {#if policy.helpers.some(key => !options.some(o => o.workload === key))}
            <p class="warn">A helper preset is unavailable. Restore it or turn off mixed helpers.</p>
          {:else if policy.helpers.length && (lead.provider !== 'codex' || lead.alternate && !lead.alternate.standard)}
            <p class="warn">Choose Codex without fallback in chat to use mixed helpers.</p>
          {/if}
        {/if}
      </section>
    {/each}
    <section>
      <div class="row wrap">
        <h3 class="grow">Team sprint</h3>
        <span class="dim">PLN → DEV → REV → PLN</span>
      </div>
      {#if values.sprint}
        <label class="row">DEV work units
          <select bind:value={values.sprint.max_units}>
            <option value={1}>Single unit</option>
            {#each unitChoices as n}<option value={n}>Up to {n} units</option>{/each}
          </select>
        </label>
        {@render checks(values.sprint, 'Team sprint')}
        <button class="link" onclick={() => values.sprint = null}>Reset sprint</button>
      {:else}
        <button class="link" onclick={() => values.sprint = { ...quality }}>Customize sprint</button>
        <span class="dim">1 DEV unit · Automatic repair · Live drive off</span>
      {/if}
    </section>
    <section>
      <label class="row">Ask me after review rounds without approval
        <select aria-label="Review rounds before asking" value={values.review_rounds ?? 5}
          onchange={e => values.review_rounds = Number(e.currentTarget.value)}>
          {#each Array.from({ length: 20 }, (_, i) => i + 1) as n}<option value={n}>{n}</option>{/each}
        </select>
      </label>
      <span class="dim">Then every 3 more. Most work needs 3 or 4 rounds.</span>
    </section>
    {#if needsDrive}
      <DevSetup pause={() => ({ defaults: { original, values } })}/>
    {/if}
  </div>
  {#snippet footer()}
    {#if stale}<p class="warn small">Settings changed. Reopen delivery defaults before saving.</p>{/if}
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    <div class="actions">
      <Button disabled={busy} onclick={() => close()}>Cancel</Button>
      <Button variant="primary" disabled={busy || ws.stale || stale || !changed} onclick={save}>Save defaults</Button>
    </div>
  {/snippet}
</Dialog>

{#snippet checks(policy: Policy, name: string)}
  <div class="row wrap">
    <Checkbox checked={policy.live_drive} aria-label={name + ' Live drive'}
      title={needsDrive ? 'Set up dev environment for Live drive' : undefined}
      onchange={e => drive(policy, e.currentTarget.checked)}>Live drive</Checkbox>
    <Checkbox checked={!!policy.repairs || policy.live_drive} disabled={policy.live_drive}
      aria-label={name + ' automatic repair'}
      onchange={e => policy.repairs = e.currentTarget.checked ? 1 : 0}>Automatic repair</Checkbox>
  </div>
{/snippet}

<style>
  .fields { font-size: 13px; gap: 12px; overflow-wrap: anywhere }
  .both { justify-self: start }
  section { display: grid; gap: 7px; grid-template-columns: minmax(0, 1fr); padding-top: 12px; border-top: 1px solid var(--line) }
  section .link { justify-self: start }
  section, summary { font-size: 12px }
  details p { margin: 6px 0 }
  summary { cursor: pointer; color: var(--accent) }
  label, .fields :global(.checkbox) { min-height: 30px }
  select { width: auto; margin-left: auto; font-size: 12px; padding: 5px }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  .warn.small { padding: 6px 18px }
</style>
