<script lang="ts">
  import type { Snippet } from 'svelte'
  import { api, message, type Refusal } from './api'
  import { Button } from './lib/ui'
  import { allowable, findingKind, findingPlace } from './refusal'
  import { workspace as ws } from './workspace.svelte'

  // What the secret check found, with what can be done: allow one key in
  // this repository, or hand it back to DEV. A vault value has no Allow.
  let { refusal, aside = false, busy = $bindable(false), onchange, children }: {
    refusal: Refusal
    /** Offer Set aside, which takes it off Check in. */
    aside?: boolean
    busy?: boolean
    onchange?: () => void
    /** One more action beside these. */
    children?: Snippet
  } = $props()
  let error = $state('')
  let doing = $state('')
  let allows = $derived(allowable(refusal))
  let details = $derived(refusal.findings.every(f => f.stand_in))

  async function act(what: 'allow' | 'repair' | 'set-aside', key?: string) {
    if (busy) return
    busy = true
    doing = what + (key ?? '')
    error = ''
    try {
      // Allowing the last one sends the work.
      await api('/runs/' + refusal.run_id + '/github/' + what, key ? { key } : {}, AbortSignal.timeout(240000))
      onchange?.()
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = false
      doing = ''
    }
  }
</script>

<ul>
  {#each refusal.findings as finding, i (i)}
    <li>
      <div><code>{findingPlace(finding)}</code><span class="small dim">{findingKind(finding)}</span></div>
      {#if refusal.can_allow && finding.key && allows.has(i)}
        <Button size="sm" title={'Allow this value in ' + refusal.repository} aria-label={'Allow ' + findingPlace(finding)}
          disabled={busy || ws.stale} onclick={() => act('allow', finding.key!)}>{doing === 'allow' + finding.key ? 'Allowing…' : 'Allow'}</Button>
      {/if}
    </li>
  {/each}
</ul>
{#if refusal.reason}<p class="small reason"><span class="dim">DEV:</span> {refusal.reason}</p>{/if}
{#if !refusal.can_allow && allows.size}<p class="small dim">{details ? 'A project admin can allow this.' : 'A project admin can allow a key that isn’t real.'}</p>{/if}
{#if error}<p class="alert small" role="alert">{error}</p>{/if}
{#if refusal.can_repair || aside || children}
  <div class="row wrap actions">
    {#if refusal.can_repair}
      <Button size="sm" disabled={busy || ws.stale} onclick={() => act('repair')}>{doing === 'repair' ? 'Asking…' : 'Ask DEV to remove'}</Button>
    {/if}
    {#if aside}
      <Button size="sm" variant="quiet" title="Take this off Check in. Nothing is sent." disabled={busy || ws.stale}
        onclick={() => act('set-aside')}>{doing === 'set-aside' ? 'Saving…' : 'Set aside'}</Button>
    {/if}
    {@render children?.()}
  </div>
{/if}

<style>
  ul { list-style: none; margin: 4px 0; padding: 0; display: grid; gap: 8px }
  li { display: flex; align-items: center; justify-content: space-between; gap: 10px }
  li div { display: grid; gap: 1px; min-width: 0 }
  li :global(.btn) { flex: none }
  code { color: var(--ink); font-size: 12px; overflow-wrap: anywhere }
  .reason { margin: 6px 0; white-space: pre-line; overflow-wrap: anywhere }
  .actions { gap: 8px; margin: 6px 0 }
</style>
