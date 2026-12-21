<script lang="ts">
  import { kinds, platforms } from './environments'
  import type { Check, Preview } from './integration'
  import CheckSequence from './CheckSequence.svelte'
  import CheckReceipts from './CheckReceipts.svelte'

  let { source }: { source: Preview | Check } = $props()
  let target = $derived(source.target)
</script>

<dl>
  <dt>{'head_tree' in source ? 'Server HEAD' : 'Commit'}</dt><dd><code>{source.commit ?? 'Unavailable'}</code></dd>
  {#if 'head_tree' in source && source.head_tree && source.head_tree !== source.tree}
    <dt>HEAD tree</dt><dd class="warn"><code>{source.head_tree}</code></dd>
  {/if}
  <dt>Approved tree</dt><dd><code>{source.tree}</code></dd>
  <dt>Reviewed base</dt><dd><code>{source.base}</code></dd>
  {#if 'merge' in source && source.merge?.head}
    <dt>PR head</dt><dd><code>{source.merge.head}</code></dd>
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
{#if 'head_tree' in source || !source.checks?.length}
  <CheckSequence labels={target.check_labels}/>
{:else}
  <CheckReceipts checks={source.checks}/>
{/if}
{#if target.live_drive}
  <div>
    <strong>Live drive</strong>
    <pre><code>{target.live_drive}</code></pre>
  </div>
{/if}

<style>
  strong { color: var(--ink) }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 4px 14px; margin: 0 0 5px; font-size: 12px }
  dt { color: var(--dim) }
  dd { margin: 0; user-select: all }
  pre { white-space: pre-wrap; background: var(--canvas); border: 1px solid var(--line);
    border-radius: 8px; padding: 8px 10px; font-size: 12px; max-height: 12em; overflow: auto }
  strong + pre { margin-top: 6px }
  @media (max-width: 560px) {
    dl { display: block }
    dd + dt { margin-top: 6px }
  }
</style>
