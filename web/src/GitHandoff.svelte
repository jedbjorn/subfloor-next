<script lang="ts">
  import { Button, Segmented, Status } from './lib/ui'
  import Copy from '@lucide/svelte/icons/copy'
  import Download from '@lucide/svelte/icons/download'
  import type { Run, DeliveryRound } from './api'
  import { changedDev, workLabel } from './delivery'
  import { featureLabel } from './references'
  import { workspace as ws } from './workspace.svelte'
  import CheckReceipts from './CheckReceipts.svelte'
  import OpenPR from './OpenPR.svelte'

  let { run, round, canCheck, linked }: { run: Run; round: DeliveryRound; canCheck: boolean; linked: boolean } = $props()
  let tab = $derived<'local' | 'github' | 'integration'>(linked ? 'integration' : 'local')
  let source = $derived(run.delivery?.bot_pr)
  let filename = $derived('subfloor-' + run.id + '.bundle')
  let download = $derived('scripts/subfloor cli bundle ' + run.id + ' --output ' + filename)
  let branch = $derived('subfloor-' + run.id.slice(0, 8))
  // unbundle imports objects without updating FETCH_HEAD. git branch refuses an existing name.
  let create = $derived([
    'file="$HOME/Downloads/' + filename + '"',
    'git bundle verify "$file" &&',
    'tip=$(git bundle unbundle "$file" refs/heads/subfloor-reviewed) &&',
    'git branch ' + branch + ' "${tip%% *}"',
  ].join('\n'))
  let compare = $derived('ref=refs/heads/' + branch + '\ngit rev-parse "$ref^{tree}" "$ref^" HEAD')
  let copied = $state('')
  let failed = $state('')
  async function copy(label: string, text: string) {
    copied = failed = ''
    try {
      await navigator.clipboard.writeText(text)
      copied = label
    } catch { failed = label }
  }
</script>

{#snippet commands(title: string, label: string, text: string)}
  <div class="row wrap">
    <h3 class="grow">{title}</h3>
    <button class="link" aria-label={'Copy ' + label + ' commands'} onclick={() => copy(label, text)}>
      <Copy size={14}/><span aria-live="polite">{copied === label ? 'Copied' : 'Copy'}</span>
    </button>
  </div>
  <pre><code>{text}</code></pre>
  {#if failed === label}<p class="warn" role="status">Select and copy the commands manually.</p>{/if}
{/snippet}

<div class="panel">
  <div>
    <h3>{workLabel(run)}</h3>
    {#if source && source.tree !== round.tree}
      <p class="warn">Local repair · Use a separate PR for this tree.</p>
    {/if}
    {#if run.feature_ref || run.feature_id}<span class="small dim">{featureLabel(run.feature_ref)}</span>{/if}
  </div>
  <Segmented label="Git handoff options" fill>
    <button aria-pressed={tab === 'local'} onclick={() => tab = 'local'}>Pull request</button>
    <button aria-pressed={tab === 'github'} onclick={() => tab = 'github'}>Existing PR</button>
    {#if canCheck}
      <button aria-pressed={tab === 'integration'} onclick={() => tab = 'integration'}>Integration</button>
    {/if}
  </Segmented>
  {#if canCheck && tab === 'integration'}
    {#await import('./Integration.svelte')}
      <p class="dim" role="status">Opening integration details…</p>
    {:then integration}
      <integration.default runId={run.id} {source}/>
    {:catch}
      <p class="alert" role="alert">Couldn’t open integration details. Reload this page to try again.</p>
    {/await}
  {:else if tab === 'github'}
    {#await import('./GitHubPR.svelte')}
      <p class="dim" role="status">Opening PR details…</p>
    {:then githubPR}
      <githubPR.default runId={run.id} round={run.delivery!.rounds.length} {source}/>
    {:catch}
      <p class="alert" role="alert">Couldn’t open PR details. Reload this page to try again.</p>
    {/await}
  {:else}
    <OpenPR runId={run.id} {round} rounds={run.delivery?.rounds.length}/>
    <section>
      <h3><Status state="done" size="heading" decorative/> Round {run.delivery?.rounds.length} · Approved</h3>
      {#if changedDev(run, ws.project!)}<p class="warn">Dev target changed. Verify on the current target.</p>{/if}
      <dl>
        <dt>Approved tree</dt><dd><code>{round.tree}</code></dd>
        <dt>Parent commit</dt><dd><code>{round.base}</code></dd>
      </dl>
      {#if round.checks?.length}
        <h3>Dev checks · {run.dev} · Environment {run.environment_revision}</h3>
        <CheckReceipts checks={round.checks}/>
      {/if}
    </section>
    <section class="other">
      <div class="row wrap">
        <h3 class="grow dim">Other ways</h3>
        <Button class="bundle" href={'/api/runs/' + run.id + '/bundle'} download><Download size={15}/> Download bundle</Button>
      </div>
      <p>Keep the bundle private. Import into a clone with the parent commit.</p>
      {#if run.worktree_may_be_newer}<p class="warn">This bundle excludes later worktree edits.</p>{/if}
      <div>
        <button class="link" onclick={() => copy('download', download)}>
          <Copy size={14}/><span aria-live="polite">{copied === 'download' ? 'Copied' : 'Copy server download command'}</span>
        </button>
        {#if failed === 'download'}<pre><code>{download}</code></pre>{/if}
      </div>
      {@render commands('Create a local branch', 'import', create)}
      <p>Set <code>file</code> to the download path.</p>
      {@render commands('Compare tree, parent and HEAD', 'comparison', compare)}
    </section>
  {/if}
</div>

<style>
  .panel, section { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px }
  .other { border-top: 1px solid var(--line); padding-top: 14px }
  .panel { gap: 18px; font-size: 13px; overflow-wrap: anywhere; color: var(--soft) }
  h3.grow { min-width: max-content }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 4px 14px; margin: 4px 0 0 }
  dt { color: var(--dim) }
  dd { margin: 0 }
  code { color: var(--ink); font-size: 12px; user-select: all }
  pre { background: var(--canvas); border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; white-space: pre-wrap }
  @media (max-width: 560px) {
    .panel > :global(.segments button) { padding-inline: 3px; min-height: 36px }
    dl { display: block }
    dd + dt { margin-top: 6px }
    .panel :global(.btn.bundle) { flex: auto; height: 38px }
    .link { min-height: 32px }
  }
</style>
