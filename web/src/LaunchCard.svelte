<script lang="ts">
  // A role's proposal on its message: what it would start and Open, so a
  // dismissed form is never lost. Once the person starts it, where it went.
  import Play from '@lucide/svelte/icons/play'
  import { workspace as ws } from './workspace.svelte'
  import { workLabel } from './delivery'
  import { Button } from './lib/ui'
  import { cardLine, launchKinds, type LaunchProposal } from './launchOptions'

  let { proposal, open, disabled = false }: { proposal: LaunchProposal; open: () => void; disabled?: boolean } = $props()
  let started = $derived(proposal.launched)
  let work = $derived(started && [...ws.data!.sprints, ...ws.data!.mini_sprints, ...ws.runs].find(run => run.id === started.id))
</script>

{#if started}
  <div class="proposal started row wrap small" role="group" aria-label="Started from this reply">
    <span class="dim">Started · {work ? workLabel(work) : launchKinds[proposal.kind].label}</span>
    <button class="link" onclick={() => ws.openThread(started.conversation_id, started.id)}>View</button>
  </div>
{:else if !proposal.replaced}
  <div class="proposal row" role="group" aria-label="Proposed launch">
    <span class="what grow"><b>{launchKinds[proposal.kind].label}</b> <span class="dim">· {cardLine(proposal)}</span></span>
    <Button size="sm" {disabled} onclick={open}><Play size={13}/> Open</Button>
  </div>
{/if}

<style>
  .proposal { gap: 12px; border: 1px solid var(--line); background: var(--well); border-radius: 10px; padding: 8px 8px 8px 12px; font-size: 13px }
  .what { overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
  b { font-weight: 580 }
  .started { border: 0; background: none; padding: 0 }
  @media (max-width: 600px) { .what { white-space: normal } }
</style>
