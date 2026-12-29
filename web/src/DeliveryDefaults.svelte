<script lang="ts">
  import { untrack } from 'svelte'
  import Dialog from './Dialog.svelte'
  import DevSetup from './DevSetup.svelte'
  import SourceLine from './SourceLine.svelte'
  import { devSetup } from './devSetup.svelte'
  import { direct, quality, suggested, unitChoices, type DeliveryDefaults, type Part, type Policy, type Slot } from './deliveryDefaults'
  import { helperChoices, helperLabel, fallbackLabel } from './mixed'
  import { workloads } from './models.svelte'
  import { api, ApiError, message, type Source, type UnitLimit } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Checkbox, Picker, Segmented } from './lib/ui'

  // A project's own delivery defaults, or with `global` the person's for every project without its own.
  let { close, global = false }: { close: (saved?: boolean) => void; global?: boolean } = $props()
  const scope = untrack(() => global)
  const mine: Source = scope ? 'global' : 'project'
  const resume = untrack(() => scope ? undefined : devSetup.paused?.defaults)
  if (resume) devSetup.origin = undefined
  const project = scope ? '' : ws.project!.id
  const user = ws.data!.user
  const now = () => scope ? ws.data!.global_delivery : ws.data!.delivery_defaults!
  const original = resume?.original ?? now()
  // What a part falls back to when this scope does not set it.
  const inherited = scope ? suggested : ws.data!.global_delivery
  let values = $state(resume?.values ?? structuredClone(original))
  const slots = ['quick', 'medium', 'big'] as const
  const parts: Part[] = [...slots, 'sprint', 'review_rounds']
  const presets = () => scope ? ws.data!.global_presets : undefined
  const options = helperChoices(presets())
  let busy = $state(false)
  let error = $state('')
  let selected = $derived(slots.some(slot => values[slot].helpers.length))
  let stale = $derived(JSON.stringify(original) !== JSON.stringify(now()) ||
    (selected && JSON.stringify(helperChoices(presets())) !== JSON.stringify(options)))
  let needsDrive = $derived(!scope && (!ws.project!.live_drive.trim() || !ws.project!.verify.trim()))
  let changed = $derived(JSON.stringify(values) !== JSON.stringify(original))

  /** This scope sets the part from here on. */
  function own(part: Part) { values.sources[part] = mine }

  function inherit(part: Part) {
    Object.assign(values, { [part]: structuredClone($state.snapshot(inherited[part])) })
    values.sources[part] = inherited.sources[part]
  }

  // Choosing the inherited style keeps it here, whatever the global one becomes.
  function style(slot: Slot, review: boolean) {
    if (values[slot].review !== review)
      values[slot] = { ...(review ? quality : direct), helpers: values[slot].helpers }
    own(slot)
  }

  async function save() {
    if (busy || ws.stale || stale || !changed) return
    busy = true
    error = ''
    // Only what this scope sets. The rest follows.
    const defaults = Object.fromEntries(parts.filter(part => values.sources[part] === mine).map(part => [part, values[part]]))
    try {
      if (scope) await api('/defaults/delivery', { user, expected: original, defaults })
      else await api('/projects/' + project + '/delivery-defaults', { project, user, expected: original, defaults })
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
    {#if scope}
      <p>Your defaults for every project without its own. Direct runs saved checks. Quality requires a check and REV.</p>
    {:else}
      <p>Your defaults for <strong>{ws.project!.name}</strong>. Direct runs saved checks. Quality requires a check and REV.</p>
    {/if}
    <button class="link both" onclick={() => { style('quick', true); style('medium', true) }}>Use Quality for quick and medium</button>
    {#each slots as slot}
      {const policy = $derived(values[slot])}
      <section>
        <div class="row wrap">
          <h3 class="grow">{workloads[slot]}</h3>
          <Segmented label={workloads[slot]}>
            <button aria-pressed={!policy.review} onclick={() => style(slot, false)}>Direct</button>
            <button aria-pressed={policy.review} onclick={() => style(slot, true)}>Quality</button>
          </Segmented>
        </div>
        {@render source(slot)}
        {#if policy.review}{@render checks(policy, workloads[slot], slot)}{/if}
        {#if options.length || policy.helpers.length}
          <details>
            <summary>Subagents · {policy.helpers.length ? policy.helpers.length + ' allowed' : 'Off'}</summary>
            <p class="dim">At your direction, DEV can ask these models for read-only advice.</p>
            {#each options as option}
              <Checkbox line value={option.workload} bind:group={values[slot].helpers} onchange={() => own(slot)}>
                <span>{workloads[option.workload]} · {helperLabel(option.expected)}
                  {#if option.expected_fallback}<br/>{fallbackLabel(option.expected_fallback)}{/if}
                </span>
              </Checkbox>
            {/each}
            {#if policy.helpers.length}
              <button class="link" onclick={() => { policy.helpers = []; own(slot) }}>Clear presets</button>
            {/if}
          </details>
          {#if policy.helpers.some(key => !options.some(o => o.workload === key))}
            <p class="warn">A subagent preset is unavailable. Restore it or clear the presets.</p>
          {/if}
        {/if}
      </section>
    {/each}
    <section>
      <div class="row wrap">
        <h3 class="grow">Team sprint</h3>
        <span class="dim">PLN → DEV → REV → PLN</span>
      </div>
      {@render source('sprint')}
      {#if values.sprint}
        <label class="row">DEV work units
          <Picker size="sm" value={String(values.sprint.max_units)}
            onchange={e => { values.sprint!.max_units = Number(e.currentTarget.value) as UnitLimit; own('sprint') }}>
            <option value="1">Single unit</option>
            {#each unitChoices as n}<option value={String(n)}>Up to {n} units</option>{/each}
          </Picker>
        </label>
        {@render checks(values.sprint, 'Team sprint', 'sprint')}
      {:else}
        <button class="link" onclick={() => { values.sprint = { ...quality }; own('sprint') }}>Customize sprint</button>
        <span class="dim">1 DEV unit · Automatic repair · Live drive off</span>
      {/if}
    </section>
    <section>
      <label class="row">Ask me after review rounds without approval
        <Picker size="sm" label="Review rounds before asking" value={String(values.review_rounds)}
          onchange={e => { values.review_rounds = Number(e.currentTarget.value); own('review_rounds') }}>
          {#each Array.from({ length: 20 }, (_, i) => i + 1) as n}<option value={String(n)}>{n}</option>{/each}
        </Picker>
      </label>
      {@render source('review_rounds')}
      <span class="dim">Then every 3 more. Most work needs 3 or 4 rounds.</span>
    </section>
    {#if needsDrive}
      <DevSetup pause={() => ({ defaults: { original: original as DeliveryDefaults, values: values as DeliveryDefaults } })}/>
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

{#snippet source(part: Part)}
  <SourceLine source={values.sources[part]} reset={values.sources[part] === mine ? () => inherit(part) : undefined}/>
{/snippet}

{#snippet checks(policy: Policy, name: string, part: Part)}
  <div class="row wrap">
    <Checkbox line checked={policy.live_drive} aria-label={name + ' Live drive'}
      title={needsDrive ? 'Set up dev environment for Live drive' : undefined}
      onchange={e => { policy.live_drive = e.currentTarget.checked; own(part) }}>Live drive</Checkbox>
    <Checkbox line checked={!!policy.repairs}
      aria-label={name + ' automatic repair'}
      onchange={e => { policy.repairs = e.currentTarget.checked ? 1 : 0; own(part) }}>Automatic repair</Checkbox>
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
  label { min-height: 30px }
  label > :global(.picker) { width: auto; margin-left: auto }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  .warn.small { padding: 6px 18px }
</style>
