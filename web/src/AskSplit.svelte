<script lang="ts">
  import { untrack } from 'svelte'
  import Send from '@lucide/svelte/icons/arrow-up'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import RetrySubmission from './RetrySubmission.svelte'
  import { initialSelection, models } from './models.svelte'
  import { message } from './api'
  import { streamLabel } from './references'
  import type { Stream } from './planning'
  import { workspace as ws } from './workspace.svelte'

  let { stream, close }: { stream: Stream; close: () => void } = $props()
  const key = untrack(() => [ws.data!.user, ws.project!.id, 'stream-split', stream.id].join('/'))
  const revision = untrack(() => ws.project!.plan_revision)
  const cards = untrack(() => ws.plan.features.filter(f => f.stream_id === stream.id))
  let selection = $state(initialSelection('PLN'))
  let editing = $state(false)
  let busy = $state(false)
  let error = $state('')
  let pending = $derived(ws.pending[key])
  let issue = $derived.by(() => {
    if (ws.stale) return ws.syncMessage
    if (ws.project!.mode !== 'team') return 'PLN requires a Team project.'
    if (pending) return
    if (ws.project!.plan_revision !== revision || ws.route.stream !== stream.id)
      return 'The plan changed. Reopen this stream.'
    if (cards.length > 80) return 'PLN can review up to 80 features. Split this stream manually.'
    if (editing) return 'Apply or cancel the model edit before sending.'
    return models.resolve('PLN', selection).issue
  })

  async function send() {
    if (busy || issue) return
    busy = true
    error = ''
    try {
      await ws.send(key, pending ?? {
        kind: 'ask', role: 'PLN', conversation_id: null, prompt: '', wake_on_jobs: false,
        selection: models.request('PLN', selection), expected_plan_revision: revision,
        stream_split: { stream_id: stream.id },
      })
      close()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<Dialog title="Ask PLN to suggest a split" close={() => { if (!busy) close() }}>
  <div class="fields" inert={busy}>
    {#if !pending}
      <div>
        <h2>{streamLabel(stream)}</h2>
        {#if stream.purpose}<p class="dim small">{stream.purpose}</p>{/if}
      </div>
    {/if}
    {#if pending}
      <RetrySubmission request={pending} disabled={busy || !!issue} changed={false} retry={send}
        discard={() => { delete ws.pending[key]; error = '' }}/>
    {:else if cards.length <= 80}
      <div>
        <h3>Private, read-only chat · One turn</h3>
        <p class="dim small">PLN sees this stream and all {cards.length} feature IDs, titles and summaries. Charges may apply.</p>
      </div>
      <ModelPicker role="PLN" inlineChat bind:selection bind:editing/>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {/if}
    {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
    <div class="actions">
      <div class="grow"><HelpLink page="delivery" section="keep-roadmap-streams-specific"/></div>
      <button class="btn" onclick={close}>Cancel</button>
      {#if !pending && cards.length <= 80}
        <button class="btn primary" disabled={busy || !!issue} onclick={send}>
          <Send size={14}/>{busy ? 'Sending…' : 'Send'}
        </button>
      {/if}
    </div>
  </div>
</Dialog>

<style>
  .fields { overflow-wrap: anywhere }
  .dim { margin-top: 4px }
</style>
