<script lang="ts">
  import Download from '@lucide/svelte/icons/download'
  import { timestamp } from './api'
  import { now } from './clock.svelte'
  import { modes } from './github'
  import { decisions, type Check } from './integration'
  import GitHubResults from './GitHubResults.svelte'
  import { kinds, platforms } from './environments'
  import CheckSequence from './CheckSequence.svelte'
  import CheckReceipts from './CheckReceipts.svelte'

  let { check }: { check: Check } = $props()
  let drive = $derived(check.drive)
  let merge = $derived(check.merge)
  let target = $derived(check.target)
</script>

{#if check.stale}<p class="warn">{check.stale}</p>{/if}
{#if check.status !== 'passed'}<p>{check.detail}</p>{/if}
<dl>
  <dt>Commit</dt><dd><code>{check.commit}</code></dd>
  <dt>Approved tree</dt><dd><code>{check.tree}</code></dd>
  <dt>Reviewed base</dt><dd><code>{check.base}</code></dd>
  {#if merge?.head}
    <dt>PR head</dt><dd><code>{merge.head}</code></dd>
  {/if}
</dl>
<div>
  <strong>Dev · <bdi>{target.name}</bdi></strong>
  <span class="dim small">
    {target.name === kinds[target.kind] ? '' : ' · ' + kinds[target.kind]} · {platforms[target.platform]} · Environment {target.revision}
  </span>
  {#if target.packs.length}<p class="dim small">Add-ons · {target.packs.join(', ')}</p>{/if}
</div>
{#if target.verify}<pre><code>{target.verify}</code></pre>{/if}
{#if !check.checks?.length}
  <CheckSequence labels={target.check_labels}/>
{:else}
  <CheckReceipts checks={check.checks}/>
{/if}
{#if target.live_drive}
  <div>
    <strong>Live drive</strong>
    <pre><code>{target.live_drive}</code></pre>
  </div>
{/if}
{#if check.passed !== null || (check.checks?.length && check.log)}
  <details>
    <summary>Verification log · {check.passed === null ? 'Blocked' : check.passed ? 'Passed' : 'Failed'}</summary>
    <pre>{check.log || 'No check output recorded.'}</pre>
  </details>
{/if}
{#if drive}
  <details>
    <summary>Live drive log · {drive.passed ? 'Passed' : 'Failed'}</summary>
    <pre>{drive.log || 'No interaction output recorded.'}</pre>
    {#each drive.proofs as proof}
      <p class="small">{proof.name} · SHA-256 <code>{proof.sha256}</code></p>
    {/each}
  </details>
  {#if drive.omitted}<p class="warn">Some proof files could not be collected.</p>{/if}
  {#each drive.proofs as proof}
    {const expired = $derived(proof.expires_at && Date.parse(proof.expires_at) <= now())}
    {#if proof.available && !expired}
      <div class="row wrap">
        <a href={'/api/outputs/' + proof.id} download={proof.name}><Download size={14}/> {proof.name}</a>
        <span class="dim small">{proof.expires_at ? 'Expires ' + timestamp(proof.expires_at, true) : 'Stays while the work goes on'}</span>
      </div>
    {:else}
      <p class="dim">{proof.name} · {proof.moved ? 'Moved off the server' : expired ? 'Expired' : 'Unavailable'}</p>
    {/if}
  {:else}
    <p class="small dim">No proof files captured.</p>
  {/each}
{/if}
{#if check.number}
  <div>
    <strong>PR #{check.number} · {check.github.repository} · CI {modes[check.github.ci]}</strong>
    {#if merge}
      <p class={{warn: !merge.ready}}>
        {merge.result === check.detail ? '' : merge.result}
        <time class="dim small" datetime={merge.checked_at}>Checked {timestamp(merge.checked_at, true)}</time>
      </p>
    {/if}
  </div>
  {#if merge}<GitHubResults result={merge}/>{/if}
{:else}
  <p class="dim">Local Git only · No GitHub or CI checks</p>
{/if}
{#if check.decisions.length}
  {const record = $derived(check.decisions[0])}
  <p>
    <strong>Operator record · {decisions[record.decision]}</strong>
    <time class="dim small" datetime={record.confirmed_at}>{timestamp(record.confirmed_at, true)}</time>
  </p>
  {#if check.decisions.length > 1}
    <details>
      <summary>Previous decisions</summary>
      {#each check.decisions.slice(1) as previous}
        <p class="small">{decisions[previous.decision]}
          <time class="dim" datetime={previous.confirmed_at}>{timestamp(previous.confirmed_at, true)}</time>
        </p>
      {/each}
    </details>
  {/if}
{/if}

<style>
  strong { color: var(--ink) }
  summary { cursor: pointer; color: var(--accent) }
  time { display: inline-block }
  pre { max-height: 220px; overflow: auto; margin: 6px 0; padding: 10px; border-radius: 8px;
    background: var(--canvas); font-size: 12px; white-space: pre-wrap }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 4px 14px; margin: 0 0 5px; font-size: 12px }
  dt { color: var(--dim) }
  dd { margin: 0; user-select: all }
  @media (max-width: 560px) {
    dl { display: block }
    dd + dt { margin-top: 6px }
  }
</style>
