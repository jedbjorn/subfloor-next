<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import { Status } from './lib/ui'
  import { plural, roleName } from './questions'

  // The place in the chat where the agent asked. It opens the panel.
  let { asked, role, show }: { asked: { count: number; open: number }; role: string; show: () => void } = $props()
</script>

{#if asked.open}
  <button type="button" class="ask" onclick={show}>
    <Status state="you" size="row" decorative/>
    {roleName(role)} asks {plural(asked.count, 'question')}{asked.open < asked.count ? ' · ' + asked.open + ' open' : ''}<ChevronRight size={14}/>
  </button>
{:else}
  <p class="ask done"><Status state="done" size="dense" decorative/>{roleName(role)} asked {plural(asked.count, 'question')}</p>
{/if}

<style>
  .ask { display: inline-flex; align-items: center; gap: 9px; padding: 4px 10px 4px 4px; border-radius: 999px; font-size: 13px; font-weight: 560; color: var(--ink); justify-self: start }
  button.ask { min-height: 32px }
  button.ask:hover { background: var(--hover) }
  .done { font-weight: 420; color: var(--dim) }
</style>
