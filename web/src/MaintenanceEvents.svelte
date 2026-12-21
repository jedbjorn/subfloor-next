<script lang="ts">
  import CheckSequence from './CheckSequence.svelte'
  import HelpLink from './HelpLink.svelte'
  import { describeLead } from './models.svelte'
  import { github, preparing, sourceLabel, type EventSetting, type GitHubEvents, type Lead, type Project } from './maintenance'
  import { workLabel } from './delivery'
  import { modes as ciModes } from './github'

  let { project, events, lead, disabled, configure }: {
    project: Project; events: GitHubEvents; lead: Lead | null; disabled: boolean; configure: (setting: EventSetting) => void
  } = $props()
  const actions = { off: 'Off', sync: 'Sync only', prepare: 'Reviewed fixes',
    verify_pr: 'Verify supported PRs', prepare_and_verify: 'Fixes + PR verification' }
  const scope = {
    prepare: 'Fix eligible alerts. PR events only sync.',
    verify_pr: 'Supported npm PRs only. Alerts only sync.',
    prepare_and_verify: 'Eligible alerts or supported npm PRs.',
  }
  const outcomes = { held: 'Held', queued: 'Queued', synced: 'Synced' }
  let action = $state<Exclude<EventSetting['action'], 'off'>>('sync')
  // Keep the numeric ID as text all the way to the host.
  let repository = $state('')
  let valid = $derived(/^[1-9][0-9]{0,18}$/.test(repository) &&
    (repository.length < 19 || repository <= '9223372036854775807'))
  let canFix = $derived(preparing(project.mode) && !!lead && !!project.verify.trim() &&
    (project.mode !== 'drive' || !!project.live_drive.trim()))
  let canVerify = $derived(canFix && project.pr_local)
  let allowed = $derived(action === 'sync' || (action === 'prepare' ? canFix : canVerify))
  let enabled = $derived(events.action !== 'off')
  let automatic = $derived(events.action !== 'off' && events.action !== 'sync')
  let ready = $derived(events.availability === 'ready' && !!events.installation_id)
  let last = $derived(events.last)

  function enable() {
    if (disabled || enabled || !ready || !events.installation_id || !valid || !allowed) return
    configure({ revision: events.revision, action, repository_id: repository, installation_id: events.installation_id })
  }
</script>

<details>
  <summary>
    GitHub events · <span class={{ accent: enabled && ready, warn: enabled && !ready }}>
      {enabled && !ready ? 'Paused' : actions[events.action]}
    </span>
    {#if automatic}
      <span class="usage">Automatic starts today (UTC) · {events.today} of 1</span>
    {/if}
  </summary>
  <div class="fields">
    {#if !ready}
      {#if events.availability === 'changed'}
        <p class="warn">Profile or pairing changed. Turn events off and check settings.
          <HelpLink page="delivery" section="connect-an-existing-receiver"/></p>
      {:else}
        <p>{events.availability === 'invalid' ? 'Check' : 'Set up'} the signed GitHub relay on the server.
          <HelpLink page="delivery" section="connect-an-existing-receiver"/></p>
      {/if}
    {:else if enabled}
      <p>GitHub App installation {events.installation_id} · Repository ID {events.repository_id}
        {#if automatic && lead} · DEV · {describeLead(lead)}{/if}
        <HelpLink page="delivery" section="respond-to-events-from-github"/>
      </p>
      {#if events.action !== 'off' && events.action !== 'sync'}
        <p>{scope[events.action]} Model fees may apply.</p>
      {/if}
    {:else}
      <p>GitHub App installation <strong>{events.installation_id}</strong> · <strong>{project.repository}</strong>
        <HelpLink page="delivery" section="connect-an-existing-receiver"/></p>
      <div class="options row wrap">
        <label class="field">Repository ID
          <input inputmode="numeric" autocomplete="off" bind:value={repository} placeholder="Numeric ID" aria-invalid={!!repository && !valid}/>
        </label>
        <label class="field">On import
          <select bind:value={action}>
            <option value="sync">{actions.sync}</option>
            <option value="prepare" disabled={!canFix}>{actions.prepare}</option>
            {#if canVerify}
              <option value="verify_pr">{actions.verify_pr}</option>
              <option value="prepare_and_verify">{actions.prepare_and_verify}</option>
            {/if}
          </select>
        </label>
      </div>
      {#if repository && !valid}<p class="warn" role="alert">Enter the positive numeric ID without spaces or leading zeros.</p>{/if}
      {#if action !== 'sync' && allowed && lead}
        <p>{scope[action]}
          {#if action !== 'prepare'}<strong>Up to one paid Build per project per UTC day.</strong>{/if}
          <HelpLink page="delivery" section="respond-to-events-from-github"/></p>
        <div class="scope">
          {#if action === 'prepare'}
            <p><strong>Up to one automatic start per project per UTC day.</strong> Model fees may apply.</p>
          {/if}
          <p>DEV · {describeLead(lead)} · REV · Medium feature · Up to one repair</p>
          {#if action !== 'prepare'}<p>PR checks · CI {ciModes[project.ci]}</p>{/if}
          <p>Dev check · {project.dev} · <code>{project.verify}</code></p>
          <CheckSequence labels={project.check_labels}/>
          {#if project.mode === 'drive'}<p>Live drive · {project.live_drive}</p>{/if}
        </div>
      {:else}
        <p>Sync makes no model calls.{canFix ? '' : ' Set up reviewed fixes to automate work.'}</p>
      {/if}
    {/if}
    {#if enabled}
      <div class="row wrap">
        <button class="btn" {disabled} onclick={() => configure({ revision: events.revision, action: 'off' })}>Turn off events</button>
        <span class="dim small">Turn off to change the action.</span>
      </div>
    {:else if ready}
      <div class="row wrap">
        <button class="btn primary" disabled={disabled || !valid || !allowed} onclick={enable}>Turn on events</button>
      </div>
    {/if}
  </div>
</details>
{#if last}
  <div class="receipt small" role="status">
    <div class="row wrap">
      <span class="dim">Last import</span>
      <a href={github(project, last)} target="_blank" rel="noopener noreferrer">{sourceLabel(project, last)}</a>
      <strong class={{ warn: last.status === 'held' }}>{outcomes[last.status]}</strong>
      <time class="dim" datetime={new Date(last.at_ms).toISOString()}>
        {new Date(last.at_ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}
      </time>
    </div>
    <p>{last.reason} {#if last.run_id}<a href={'?review=' + last.run_id}>Open review{last.work_ref ? ' · ' + workLabel({ kind: 'build', work_ref: last.work_ref }) : ''}</a>{/if}</p>
  </div>
{/if}

<style>
  summary { color: var(--dim); cursor: pointer; font-size: 12px }
  summary:hover, details[open] summary, strong { color: var(--ink) }
  strong.warn { color: var(--amber) }
  .usage { margin-inline-start: 16px }
  .fields { gap: 10px; margin-top: 10px }
  .options { gap: 10px 16px }
  .field { flex: 0 1 218px; min-width: 0; gap: 4px }
  .scope { background: var(--canvas); border-radius: 8px; padding: 12px }
  .scope p + p { margin-top: 5px }
  .receipt { border-left: 2px solid var(--edge); padding-left: 10px }
  .receipt .row { gap: 2px 10px; margin-bottom: 3px }
  @media (max-width: 760px) {
    summary { padding-block: 8px; margin-block: -8px }
    .usage { display: block; margin: 4px 0 0 12px }
    .field { flex: 1 1 144px }
  }
</style>
