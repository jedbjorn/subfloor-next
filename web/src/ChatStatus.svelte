<script lang="ts">
  import Clock from '@lucide/svelte/icons/clock'
  import Fold from '@lucide/svelte/icons/chevrons-down-up'
  import { untrack } from 'svelte'
  import { api, message, timestamp } from './api'
  import { ago, blocked, cache, size, tokens } from './chatStatus'
  import { chatContext } from './chatContext.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  // `version` changes whenever the chat may have: a new state or page read.
  let { cid, version, newChat }: { cid: string | undefined; version: unknown; newChat?: () => void } = $props()

  // Above the composer: when the chat last spoke, its size against its
  // compaction limit, what it has spent, and Compact. A large chat near or past
  // its cache life gets one plain notice with three choices.
  let now = $state(Date.now())
  let error = $state('')
  let sending = $state(false)
  // "Continue here" hides the notice until the chat is used again.
  let dismissed = $state<string>()

  // The chat's row changes with every word of a running turn. Its id does not.
  let chat = $derived(cid)
  $effect(() => {
    void version
    const id = chat
    untrack(() => void chatContext.read(id))
  })
  $effect(() => {
    const timer = setInterval(() => now = Date.now(), 30_000)
    return () => clearInterval(timer)
  })

  let c = $derived(chatContext.cid === cid ? chatContext.value : undefined)
  let clock = $derived(c ? cache(c, now, chatContext.skew) : { phase: 'none' as const })
  let why = $derived(c ? blocked(c) : null)
  let key = $derived(c ? (cid ?? '') + c.model_activity_at : '')
  let notice = $derived((clock.phase === 'near' || clock.phase === 'cold') && !c?.compact.pending && dismissed !== key)
  let read = $derived(c?.context_tokens ? tokens(c.context_tokens) : '')

  async function compact() {
    error = ''
    sending = true
    try {
      await api(`/conversations/${cid}/compact`, {})
      await chatContext.read(cid)
    } catch (e) { error = message(e) } finally { sending = false }
  }
</script>

{#if c && (c.last_message_at || c.context_tokens !== null || c.burn)}
  {#if notice}
    <div class="cache row wrap small" role="status">
      <span class="grow">
        {#if clock.phase === 'cold'}Cache expired. Your next message is an uncached read of {read} tokens.
        {:else if clock.phase === 'near'}Cache expires in {clock.left} min. After that, your next message is an uncached read of {read} tokens.{/if}
      </span>
      <span class="row choices">
        {#if c.compact.supported}<button class="link" disabled={!!why || sending || ws.stale} onclick={compact}>Compact now</button>{/if}
        <button class="link" onclick={() => dismissed = key}>Continue here</button>
        {#if newChat}<button class="link" disabled={ws.stale} onclick={newChat}>New chat</button>{/if}
      </span>
    </div>
  {/if}
  <div class="status row wrap small dim" aria-label="Chat status">
    {#if c.last_message_at}
      <span class="row item"><Clock size={13}/><time datetime={c.last_message_at} title={timestamp(c.last_message_at, true)}>
        {ago(now + chatContext.skew - Date.parse(c.last_message_at))}</time></span>
    {/if}
    {#if size(c)}
      <span class="item" title="Context in the last request{c.cached_tokens !== null ? ' · ' + c.cached_tokens.toLocaleString() + ' cached' : ''}">{size(c)}</span>
    {/if}
    <span class="item" title="Tokens used by this chat, cached reads included">{tokens(c.burn)} used</span>
    {#if c.compact.pending}<span class="item accent" role="status">Compacting…</span>{/if}
    {#if c.compact.supported && !c.compact.pending && (c.context_tokens === null || c.context_tokens >= c.floor)}
      <span class="grow"></span>
      <Button size="sm" variant="quiet" disabled={!!why || sending || ws.stale} title={why ?? 'Summarise this chat so later turns read less'}
        onclick={compact}><Fold size={13}/> Compact</Button>
    {/if}
  </div>
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
{/if}

<style>
  .status { gap: 4px 12px; padding: 0 4px 6px; font-variant-numeric: tabular-nums }
  .item { gap: 4px; white-space: nowrap }
  .item + .item::before { content: '·'; margin-right: 8px; color: var(--line-strong, var(--dim)) }
  .cache { gap: 4px 10px; margin-bottom: 6px; padding: 6px 4px; color: var(--amber) }
  .cache > .grow { flex: 1 1 18rem }
  .choices { gap: 12px; flex-wrap: wrap }
  .alert { margin-bottom: 6px }
</style>
