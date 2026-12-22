<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import { timestamp } from './api'
  import { ops } from './ops.svelte'
  import { chatState } from './statusMap'
  import { workspace as ws } from './workspace.svelte'
  import { Button, ConversationRow, SectionLabel, Status } from './lib/ui'

  // The DevOps chats, newest first: the column beside the chat, and the same
  // list in a drawer on a phone.
  let { current, pick, drawer = false }: {
    /** The chat in view; empty for the one being drafted. */
    current: string
    /** Open a chat, or start a new one with an empty id. */
    pick: (id: string) => void
    /** Inside a drawer that carries the title. */
    drawer?: boolean
  } = $props()
</script>

<div class={['head row', { drawer }]}>
  {#if !drawer}
    <SectionLabel as="h2" class="grow">Chats</SectionLabel>
    {#if ops.chats.length}<small class="mono dim">{ops.chats.length}</small>{/if}
  {/if}
  <Button variant="primary" size="sm" disabled={ops.busy || !current} onclick={() => pick('')}><Plus size={14}/> New chat</Button>
</div>
<div class="chats" role="list" aria-label="DevOps chats">
  {#if !current}
    <div role="listitem">
      <ConversationRow as="div" title="New chat" current data-chat="">
        {#snippet meta()}Draft{/snippet}
      </ConversationRow>
    </div>
  {/if}
  {#each ops.chats as chat (chat.id)}
    {const mark = $derived(chatState(chat, ws.stale))}
    <div role="listitem">
      <ConversationRow title={chat.title} current={chat.id === current} data-chat={chat.id} onclick={() => pick(chat.id)}>
        {#snippet status()}{#if mark}<Status state={mark.state} label={mark.label} embedded/>{/if}{/snippet}
        {#snippet meta()}<time datetime={chat.updated_at} title={timestamp(chat.updated_at, true)}>{timestamp(chat.updated_at)}</time>{/snippet}
      </ConversationRow>
    </div>
  {:else}
    {#if current}<p class="hint">No chats yet.</p>{/if}
  {/each}
</div>

<style>
  /* New chat stays in reach above a long history. */
  .head { flex: none; position: sticky; top: 0; z-index: 1; min-height: var(--pane-bar-height); padding: 0 4px 0 6px; gap: 10px; background: var(--bg) }
  .head.drawer { position: static; min-height: 0; padding: 0 0 14px }
  .chats { display: grid; grid-template-columns: minmax(0,1fr); gap: 6px; align-content: start }
  .hint { margin: 12px 8px; font-size: 12px; color: var(--faint) }
</style>
