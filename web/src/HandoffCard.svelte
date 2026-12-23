<script lang="ts">
  // DEV or REV offered to take the work to the role it belongs to. The button
  // opens a new chat there with a draft the person reads and edits first.
  import Forward from '@lucide/svelte/icons/forward'
  import type { Run } from './api'
  import { handoffDraft } from './drafts'
  import { workspace as ws } from './workspace.svelte'
  import { Button, RoleCode } from './lib/ui'

  let { run, offer }: { run: Run; offer: NonNullable<Run['handoff']> } = $props()
</script>

<div class="offer row" role="group" aria-label={'Offered to ' + offer.to}>
  <span class="what grow"><RoleCode code={offer.to}/> <span class="dim">· {offer.what}</span></span>
  <Button size="sm" disabled={ws.stale} title="Opens a new chat with a draft. Nothing is sent." onclick={() => handoffDraft(run, offer)}>
    <Forward size={13}/> Take it to {offer.to}
  </Button>
</div>

<style>
  .offer { gap: 12px; border: 1px solid var(--line); background: var(--well); border-radius: 10px; padding: 8px 8px 8px 12px; font-size: 13px }
  .what { overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
  @media (max-width: 600px) { .what { white-space: normal } }
</style>
