<script lang="ts">
  import FlagIcon from '@lucide/svelte/icons/flag'
  import { timestamp } from './api'
  import { Status } from './lib/ui'
  import { cardLine, roleName, type AnswerCard } from './questions'

  // What the person sent back, in its place in the chat: up to three lines.
  let { card, role }: { card: AnswerCard; role: string } = $props()
  let sent = $derived(card.items.filter(i => i.way !== 'defer'))
  let put = $derived(card.items.filter(i => i.way === 'defer'))
  let at = $derived(new Date(card.created_ms).toISOString())
</script>

<section class="exchange" aria-label={sent.length ? 'Your answers' : 'Deferred'}>
  <div class="head">
    <strong>{sent.length ? 'You answered ' + (card.items.length > sent.length ? sent.length + ' of ' + card.items.length : sent.length) : 'You deferred ' + put.length}</strong>
    <Status state={card.delivered ? 'done' : 'waiting'} label={card.delivered ? roleName(role) + ' has it' : 'On its way to ' + roleName(role)} size="dense"/>
    <time datetime={at} title={timestamp(at, true)}>{timestamp(at)}</time>
  </div>
  {#if sent.length}
    <ul>
      {#each sent.slice(0, 3) as item (item.id)}<li title={item.question}>{#if item.topic}<span class="dim">{item.topic}</span> {/if}{cardLine(item, role)}</li>{/each}
      {#if sent.length > 3}<li class="dim">and {sent.length - 3} more</li>{/if}
    </ul>
  {/if}
  {#if put.length}
    <p class="put"><FlagIcon size={12}/>{put.length} deferred{#each put.slice(0, 3) as item (item.id)}{#if item.flag}<span>#{item.flag}</span>{/if}{/each}{#if put.length > 3}<span>and {put.length - 3} more</span>{/if}</p>
  {/if}
</section>

<style>
  .exchange { align-self: flex-end; max-width: min(100%, 42rem); min-width: 0; margin-top: 14px; border-right: 2px solid var(--blue-edge); padding-right: 12px; font-size: 13px; text-align: right; overflow-wrap: anywhere }
  .head { display: flex; justify-content: flex-end; align-items: center; gap: 8px; color: var(--dim); font-size: 12px }
  strong { color: var(--soft) }
  ul { list-style: none; padding: 0; margin: 4px 0 0 }
  li { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: var(--soft) }
  li .dim { margin-right: 6px; font-size: 12px }
  .put { display: flex; justify-content: flex-end; align-items: center; gap: 8px; color: var(--dim); font-size: 12px; margin-top: 5px }
</style>
