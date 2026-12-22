<script lang="ts">
  import CornerDownRight from '@lucide/svelte/icons/corner-down-right'
  import { timestamp, type RoleMessage } from './api'
  import { RoleCode, Status } from './lib/ui'
  import { kindWord, messageState, party, roleName } from './roleMessages'

  // One role's message, compact: who to whom, the body, and the reply when it
  // comes. `ops`: shown in the DevOps chat, where the admin's project matters.
  let { message, ops = false }: { message: RoleMessage; ops?: boolean } = $props()
  let mark = $derived(messageState(message))
  let across = $derived(ops || message.from_role === 'OPS' || message.to_role === 'OPS')
  let from = $derived(party(message.from_role, message.from_seat, message.from_project, across && ops))
  let to = $derived(party(message.to_role, message.to_seat, message.to_project, across && ops))
</script>

<div class={['role-message', message.place]} data-thread={message.thread_id} aria-label={'Message from ' + from + ' to ' + to}>
  <div class="row wrap head">
    <RoleCode code={from} live={message.place === 'woke'}/>
    <span class="dim" aria-hidden="true">→</span>
    <RoleCode code={to} live={message.place === 'sent'}/>
    <span class="kind">{kindWord[message.kind]}</span>
    {#if mark}<Status state={mark.state} label={mark.label} size="dense" written live={false}/>{/if}
    <time class="dim" datetime={message.created_at} title={timestamp(message.created_at, true)}>{timestamp(message.created_at)}</time>
  </div>
  <p class="body">{message.body}</p>
  {#if message.reply}
    <div class="row wrap head answer">
      <CornerDownRight size={13} aria-hidden="true"/>
      <RoleCode code={roleName(message.reply.from_role)}/>
      <span class="kind">{kindWord[message.reply.kind]}</span>
      <time class="dim" datetime={message.reply.created_at} title={timestamp(message.reply.created_at, true)}>{timestamp(message.reply.created_at)}</time>
    </div>
    <p class="body">{message.reply.body}</p>
  {/if}
</div>

<style>
  .role-message {
    display: grid; grid-template-columns: minmax(0,1fr); gap: 5px; max-width: 100%;
    background: var(--well); border: 1px solid var(--line); border-left: 3px solid var(--blue-edge);
    border-radius: 8px; padding: 8px 11px; font-size: 12.5px; overflow-wrap: anywhere;
  }
  .role-message.woke { border-left-color: var(--accent) }
  .head { gap: 4px 7px; font-size: 11.5px }
  .head time { margin-left: auto; font-variant-numeric: tabular-nums }
  .kind { color: var(--faint) }
  .body { white-space: pre-wrap; color: var(--soft); margin: 0 }
  .answer { margin-top: 4px; padding-top: 6px; border-top: 1px solid var(--line); color: var(--faint) }
</style>
