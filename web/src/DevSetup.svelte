<script lang="ts">
  import { devSetup } from './devSetup.svelte'
  import { hasDraft } from './drafts'
  import { workspace as ws } from './workspace.svelte'

  let { drive = true, project = ws.project!.id, pause }: {
    drive?: boolean; project?: string; pause?: () => Parameters<typeof devSetup.open>[1]
  } = $props()
  const id = $props.id()
  let text = $derived(drive ? 'Set up dev environment for Live drive' : 'Set up a saved check for review')
  let admin = $derived(ws.data!.projects.find(p => p.id === project)?.role === 'admin')
  let existing = $derived(ws.project!.id === project && hasDraft('ADM') &&
    !(ws.route.tab === 'Chats' && ws.route.draft === 'ADM' && !ws.route.context))
</script>

<div class="setup small row wrap">
  {#if admin}
    <span role="tooltip" {id}>{text}</span>
    <button class="link" type="button" aria-describedby={id} title={text}
      disabled={ws.stale} onclick={() => devSetup.open(drive, pause?.(), project)}>Open Admin</button>
    {#if existing}<span>Opens your ADM draft.</span>{/if}
  {:else}
    Ask a project admin to {drive ? 'set up Live drive' : 'set up a saved check'}.
  {/if}
</div>

<style>
  .setup { color: var(--amber); row-gap: 0 }
  .link { min-height: 32px }
  .setup:focus-within span, .setup:hover span { color: var(--ink) }
</style>
