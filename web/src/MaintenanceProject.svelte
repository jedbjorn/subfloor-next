<script lang="ts">
  import { Button, Card, Status } from './lib/ui'
  import ShieldAlert from '@lucide/svelte/icons/shield-alert'
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import MaintenanceEvents from './MaintenanceEvents.svelte'
  import HelpLink from './HelpLink.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { active, complete, github, hasPR, integrationReady, modes, preparing, samePR, sourceLabel, states, type AlertSetting, type Edit, type EventSetting, type Item, type Lead, type Project } from './maintenance'
  import { modes as ciModes } from './github'
  import { workLabel } from './delivery'

  let { project: p, disabled, busy, owner, noPickup, show, sync, configure, lead }: {
    project: Project; disabled: boolean; busy: boolean; owner: boolean; noPickup: boolean; show: (edit: Edit) => void; sync: () => void
    configure: (setting: AlertSetting | EventSetting) => void; lead: Lead | null
  } = $props()
  let open = $derived(p.items.filter(i => i.state !== 'closed'))
  let closed = $derived(p.items.filter(i => i.state === 'closed'))
  let needsSetup = $derived(!p.verify.trim() || (p.mode === 'drive' && !p.live_drive.trim()))
  let hold = $derived(p.paused ? 'Dev target paused.' : needsSetup ? 'Save the required dev checks.'
    : open.some(active) ? 'One fix at a time per project.' : '')
  let fixes = $derived(!p.run_by && preparing(p.mode))
  let pulls = $derived(hasPR(p))
  const alertKinds = { integration: 'Needs integration', blocked: 'Blocked', deployment: 'Needs my deployment' }
  const setup = {
    unconfigured: 'Set up a private ntfy profile on the server.',
    unpaired: 'Pair your Tailscale login in Settings → Connections on the server.',
    invalid: 'Check the private ntfy profile and Tailscale pairing on the server.',
    changed: 'Profile or pairing changed. Check setup and restart alerts.',
  }
  function settings(section: 'github' | 'dev') {
    ws.navigate({ project: p.id, conversation: undefined, draft: undefined, stream: undefined, context: undefined,
      ...(section === 'github' ? { tab: 'Settings', settings: 'github' } : { tab: 'Admin', admin: 'Environments' }) })
  }
  function time(ms: number) {
    return new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })
  }
  function prStatus(item: Item) {
    const source = item.bot_pr
    const receipt = source?.receipt
    if (item.state === 'closed') return ''
    if (item.hold) return item.hold
    if (!source || active(item)) return ''
    if (!samePR(item) || receipt?.result === 'changed') return 'PR changed. Sync and verify the new source.'
    if (source.local) return 'Local repair differs from the PR. Review it separately.'
    if (receipt?.stale) return 'Outdated snapshot. Refresh in Git handoff if available.'
    if (receipt?.result === 'match' && !receipt.ready) return 'Required CI unresolved. Refresh in Git handoff.'
    if (item.state === 'blocked') return 'Check the review evidence before retrying.'
    return ''
  }
</script>

{#snippet itemRow(item: Item)}
  {const alert = $derived(item.source === 'alert')}
  {const Icon = $derived(alert ? ShieldAlert : GitPullRequest)}
  {const ready = $derived(!ws.stale && integrationReady(p, item))}
  <li class="item">
    <div class="source">
      <a class="row" href={github(p, item)} target="_blank" rel="noopener noreferrer">
        <Icon size={16}/> {sourceLabel(p, item)} <ExternalLink size={12}/>
      </a>
      {#if item.severity}
        <span class={['severity', { bad: item.severity === 'critical' || item.severity === 'high' }]}>{item.severity}</span>
      {/if}
    </div>
    <div class="facts">
      {#if alert}
        {#if item.version}First patched in <code>{item.version}</code>{:else}<Status state="warning" label="No patch listed" size="dense" written/>{/if}
        <div class="dim small"><bdi>{item.manifest}</bdi> · {item.advisory}</div>
        {#if item.state !== 'closed' && item.covered_by?.length}
          <div class="dim small">Waits for {item.covered_by.map(n => 'PR #' + n).join(', ')}, which may already update this package</div>
        {/if}
      {:else}
        {const source = $derived(item.bot_pr)}
        {const receipt = $derived(source?.receipt)}
        {const reason = $derived(prStatus(item))}
        {#if source}
          <strong>{!samePR(item) ? 'Earlier · ' + source.package : source.from ? 'Locked' : 'Dependency update PR'}</strong>
          {#if source.from}<code>{source.from}</code> → <code>{source.to}</code>{/if}
        {:else}
          <strong>Dependency update PR</strong>
        {/if}
        <div class="dim small">Head <code title={item.head ?? ''}>{item.head?.slice(0, 10)}</code>
          · Base <code title={item.base ?? ''}>{item.base?.slice(0, 10)}</code></div>
        {#if receipt && samePR(item) && !source?.local && !receipt.stale}
          <div class="dim small">CI · {ciModes[p.ci]}
            {#if receipt.ci === 'incomplete'} · <Status state="warning" label="Incomplete" size="dense" written/>
            {:else if receipt.ci === 'skipped'} · Skipped
            {:else if receipt.ci === 'complete'}
              {const passed = $derived(receipt.checks.filter(c => c.state === 'success').length + ' of ' + receipt.checks.length + ' passed')}
              · {#if receipt.checks.some(c => c.state !== 'success')}<Status state="warning" label={passed} size="dense" written/>{:else}{passed}{/if}
            {/if}
            · {time(receipt.checked_ms)}
          </div>
        {/if}
        {#if reason}<p class="warn" role="status">{reason}</p>{/if}
      {/if}
      {#if item.state === 'closed' || (alert ? !complete(p) : p.prs !== 'complete')}
        <div class="dim small">Last checked {time(item.checked_ms)}</div>
      {/if}
    </div>
    <div class="result row wrap">
      <Status state={ready ? 'done' : item.state === 'blocked' ? 'blocked' : active(item) ? 'working' : 'waiting'} live={false} written
        label={item.state === 'integration' && !ready ? 'Recheck before integration' : states[item.state]}/>
      {#if item.run_id && item.conversation_id}
        <a class="link" href={'?project=' + p.id + '&conversation=' + item.conversation_id + '&review=' + item.run_id}
          onclick={e => {
            if (e.button || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
            e.preventDefault()
            ws.openThread(item.conversation_id!, item.run_id!, p.id)
          }}>View evidence{item.work_ref ? ' · ' + workLabel({ kind: 'build', work_ref: item.work_ref }) : ''}
        </a>
        {#if active(item)}
          <button class="link" onclick={() => ws.openThread(item.conversation_id!, undefined, p.id)}>Open chat</button>
        {:else if !alert && ready}
          <a class="link" href={'?review=' + item.run_id + '&integration=1'}>Check integration</a>
        {/if}
      {/if}
      {#if alert && fixes && item.can_prepare}
        <Button {disabled} onclick={() => show({ kind: 'work', project: p, item })}>
          {item.state === 'blocked' ? 'Retry fix' : 'Prepare fix'}
        </Button>
      {:else if !alert && fixes && p.pr_local && lead && item.can_verify}
        <Button disabled={disabled || !!hold} onclick={() => show({ kind: 'work', project: p, item })}>
          Verify PR
        </Button>
      {/if}
    </div>
  </li>
{/snippet}

<Card as="article" pad class="maintained" aria-label={p.name} aria-busy={busy}>
  <header class="row wrap">
    <div class="project row wrap grow">
      <div class="grow">
        <h2>{p.name}</h2>
        <p class="dim">{p.repository || 'No GitHub repository connected'}{#if fixes} · <span class="target">Dev · {p.dev}</span>{/if}</p>
      </div>
      {#if p.repository}
        <Button title="Project maintenance settings" aria-label={'Change mode · ' + modes[p.mode]}
          onclick={() => show({ kind: 'mode', project: p })} disabled={disabled}>
          <Settings2 size={15}/> {modes[p.mode]}
        </Button>
      {:else}
        <span class="dim">Off</span>
        <Button onclick={() => settings('github')}>GitHub settings</Button>
      {/if}
    </div>
    {#if p.run_by}<p class="dim">Run by {p.run_by}. Choose a mode to take over.</p>
    {:else if p.mode !== 'off'}
      <Button disabled={disabled} onclick={sync} title="Read alerts and PRs without starting a Build">
        <RefreshCw size={14} class={busy ? 'spin' : ''}/> Sync GitHub
      </Button>
      {#if fixes}
        <Button variant="primary" disabled={disabled || !!hold}
          onclick={() => show({ kind: 'work', project: p })}>Pick up one</Button>
      {/if}
    {/if}
  </header>
  {#if owner && !p.run_by && p.events && (p.mode !== 'off' || p.events.action !== 'off')}
    <!-- A new authorization requires reviewing the setup and entering the ID again. -->
    {#key p.events.revision}
      <MaintenanceEvents project={p} events={p.events} {lead} {configure} {disabled}/>
    {/key}
  {/if}
  {#if owner && p.notify && (fixes || p.notify.enabled)}
    {const alerts = $derived(p.notify)}
    {const ready = $derived(alerts.availability === 'ready' && fixes)}
    {const last = $derived(alerts.last)}
    <!-- A new profile or setting requires opening the disclosure again. -->
    {#key alerts.revision}
      <details class="notifications">
        <summary>
          Private ntfy alerts ·
          {#if alerts.enabled && !ready}<Status state="warning" label="Paused" size="dense" written/>{:else}<span>{alerts.enabled ? 'On' : 'Off'}</span>{/if}
          {#if last}
            <span class="attempt">
              Last attempt · {alertKinds[last.kind]}
              · {#if last.status === 'accepted'}<span>Accepted by ntfy</span>{:else}<Status state="warning" label="Unconfirmed" size="dense" written/>{/if}
              <time class="dim" datetime={new Date(last.at_ms).toISOString()}>{time(last.at_ms)}</time>
            </span>
          {/if}
        </summary>
        <div class="row wrap">
          <div class="grow">
            {#if alerts.availability !== 'ready'}
              <p>{setup[alerts.availability]} <HelpLink page="delivery" section="get-a-private-ntfy-alert" label="How to set up ntfy"/></p>
            {:else if ready}
              <p>Blocked, ready or marked “Needs my deployment”.{alerts.enabled ? '' : ' ntfy readers see status, hostname and run ID.'}
                <HelpLink page="delivery" section="get-a-private-ntfy-alert" label="How to set up ntfy"/></p>
            {/if}
            {#if last}
              {#if last.status === 'accepted'}
                <p class="dim">Phone delivery unconfirmed.</p>
              {:else}
                <p class="warn">Subfloor won’t retry. View evidence.</p>
              {/if}
            {/if}
          </div>
          {#if ready || alerts.enabled}
            <Button {disabled} onclick={() => configure({ revision: alerts.revision, enabled: !alerts.enabled })}>
              {alerts.enabled ? 'Turn off alerts' : 'Turn on alerts'}
            </Button>
          {/if}
        </div>
      </details>
    {/key}
  {/if}
  {#if p.mode !== 'off'}
    <div class="coverage row wrap small">
      <span>{#if p.alerts === 'incomplete'}<Status state="warning" size="dense" decorative/>{:else}<ShieldAlert size={14}/>{/if} Alerts · {p.alerts === 'never' ? 'unchecked' : p.alerts}</span>
      <span>{#if p.prs === 'incomplete'}<Status state="warning" size="dense" decorative/>{:else}<GitPullRequest size={14}/>{/if} PRs · {p.prs === 'never' ? 'unchecked' : p.prs}</span>
      {#if busy}
        <span role="status">Updating…</span>
      {:else if p.checked_ms}
        <span>Last sync · {time(p.checked_ms)}</span>
      {/if}
    </div>
    {#if p.alerts === 'incomplete' || p.prs === 'incomplete'}
      <p class="warn">{p.alerts === p.prs ? 'Results' : p.alerts === 'incomplete' ? 'Alerts' : 'PRs'} may be stale. Check GitHub access and sync again.</p>
    {:else if !p.checked_ms}
      <p>Sync GitHub to see open alerts and PRs.</p>
    {:else if !open.length}
      <p>No open Dependabot items at the last sync.</p>
    {/if}
    {#if fixes && hold}
      <p class="warn">{hold}
        {#if p.paused || needsSetup}<button class="link" onclick={() => settings('dev')}>Dev settings</button>{/if}
      </p>
    {/if}
    {#if noPickup}<p class="small" role="status">No new fix shown after this sync.</p>{/if}
    {#if pulls && !(fixes && p.pr_local)}
      <p class="small">
        {#if !fixes}
          <button class="link" disabled={disabled} onclick={() => show({ kind: 'mode', project: p })}>Set up reviewed fixes</button>
          to verify PRs.
        {:else}
          PR verification needs local Linux.
          <button class="link" onclick={() => settings('dev')}>Dev settings</button>
        {/if}
      </p>
    {/if}
    {#if open.length}
      <ul>{#each open as item (item.id)}{@render itemRow(item)}{/each}</ul>
    {/if}
    {#if closed.length}
      <details>
        <summary>Recently closed · {closed.length}</summary>
        <ul>{#each closed as item (item.id)}{@render itemRow(item)}{/each}</ul>
      </details>
    {/if}
  {/if}
</Card>

<style>
  :global(.maintained) { font-size: 13px; color: var(--soft); gap: 12px }
  .project { flex-basis: 340px }
  .project > .grow { flex-basis: 140px }
  .target { display: inline-block; max-width: 100% }
  h2, strong { color: var(--ink) }
  .coverage { color: var(--dim); column-gap: 18px }
  .coverage span { display: inline-flex; gap: 6px; align-items: center }
  ul { padding: 0; list-style: none }
  .item { border-top: 1px solid var(--line); display: grid; align-items: center;
    grid-template-columns: minmax(155px, 1.3fr) minmax(0, 2fr) minmax(205px, 1.4fr);
    gap: 8px 18px; padding: 14px 0 }
  .item:last-child { padding-bottom: 0 }
  .source a { width: fit-content; gap: 6px; font-weight: 550; text-decoration: none }
  .source a:hover { text-decoration: underline }
  .severity { font-size: 12px; text-transform: capitalize; margin-left: 22px }
  .facts { line-height: 1.65 }
  .result { justify-content: flex-end; gap: 4px 12px }
  .result a { white-space: normal; max-width: 100%; text-align: right }
  summary { color: var(--dim); cursor: pointer; font-size: 12px }
  details[open] summary { margin-bottom: 10px }
  .notifications summary:hover, .notifications[open] summary { color: var(--ink) }
  .attempt { margin-inline-start: 16px }
  .attempt time { display: inline-block; margin-inline-start: 8px; max-width: 100% }
  .notifications .grow { flex-basis: 340px }
  .notifications .row { gap: 12px 24px }
  .notifications p { max-width: 75ch }
  .notifications p + p { margin-top: 4px }
  @media (max-width: 760px) {
    .project { flex-basis: 100% }
    .notifications summary { padding-block: 8px; margin-block: -8px }
    .attempt { display: block; margin: 4px 0 0 12px }
    .attempt time { display: block; margin: 0 }
    .item { grid-template-columns: minmax(0,1fr) }
    .result { justify-content: space-between }
    .result a { text-align: left }
    .source { display: flex; align-items: center; gap: 10px }
    .severity { margin: 0 }
    .coverage { column-gap: 12px }
  }
</style>
