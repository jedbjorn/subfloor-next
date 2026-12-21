<script lang="ts">
  import { Status } from './lib/ui'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import { timestamp, type LiveQuestion } from './api'
  import { providers } from './models.svelte'
  import { workspace as ws } from './workspace.svelte'

  let { batch, unit }: { batch: LiveQuestion; unit?: string } = $props()
  let at = $derived(new Date(batch.sent_ms ?? batch.submitted_ms ?? batch.created_ms).toISOString())
  let status = $derived({
    pending: 'Awaiting reply',
    submitted: batch.answers ? 'Answer submitted' : 'Skip submitted',
    sent: 'Sent to ' + providers[batch.provider],
    skipped: 'Skipped',
    expired: 'Expired',
    interrupted: batch.submitted_ms ? 'Interrupted · Delivery unconfirmed' : 'Interrupted',
  }[batch.status])
  let missed = $derived(batch.status === 'expired' || batch.status === 'interrupted')
  let local = $derived(missed && !batch.submitted_ms && ws.questionDraft?.id === batch.id ? ws.questionDraft : undefined)
  let copied = $state<number>()
  async function copy(index: number, text: string) {
    try {
      await navigator.clipboard.writeText(text)
      copied = index
    } catch { copied = -1 }
  }
</script>

<section class="exchange" aria-label="Question receipt">
  <div class="row wrap small dim">
    <strong class="row">
      <MessageCircleQuestionMark size={14}/>{unit ?? batch.role}
      {#if batch.stage === 'repair' && batch.round} · Repair {batch.round - 1}{/if}
    </strong>
    <Status state={missed ? 'warning' : batch.status === 'sent' ? 'done' : 'waiting'} label={status} size="dense" written/>
    <time datetime={at} title={timestamp(at, true)}>{timestamp(at)}</time>
  </div>
  {#each batch.fields as field, i}
    {const answer = $derived(batch.answers?.[i])}
    {const draft = $derived(local?.answers[i].text)}
    <p>{field.question}</p>
    {#if answer}
      <div class="answer">
        {#each answer.choices as j}<div>{field.options[j].label}</div>{/each}
        {#if answer.text}<div>{answer.text}</div>{/if}
      </div>
    {:else if missed && field.options.length}
      <ul class="dim">
        {#each field.options as option}
          <li>{option.label}{option.description ? ' · ' + option.description : ''}</li>
        {/each}
      </ul>
    {/if}
    {#if draft?.trim()}
      <div class="row small">
        <Status state="warning" label="Unsent draft · This tab" size="dense" written/>
        <button class="link" aria-label="Copy unsent reply" disabled={ws.stale} onclick={() => copy(i, draft!)}>
          <span aria-live="polite">{copied === i ? 'Copied' : 'Copy'}</span>
        </button>
      </div>
      <div class="draft">{draft}</div>
    {/if}
  {/each}
  {#if copied === -1}<span class="warn small" role="status">Select the draft and copy it manually.</span>{/if}
</section>

<style>
  .exchange {
    max-width: min(100%, 42rem); margin-top: 16px; border-left: 2px solid var(--blue-edge);
    padding-left: 12px; font-size: 13px; overflow-wrap: anywhere;
  }
  strong { gap: 5px; color: var(--soft) }
  time { margin-left: auto }
  p { margin-top: 5px }
  .answer { font-weight: 550; color: var(--accent) }
  .answer > div, .draft { white-space: pre-wrap }
  .draft { user-select: all }
  .link { min-height: 36px }
  ul { margin-top: 4px; padding-left: 18px }
</style>
