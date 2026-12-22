<script lang="ts">
  import Markdown from './Markdown.svelte'

  // `receipt`: how much of the text the host wrote (UTF-16 units). The rest is the agent's answer.
  let { text, receipt }: { text: string; receipt?: number } = $props()
  // Answers saved before 0.4 began with this stamp and had no receipt length.
  const stamp = 'Advice only · no operations ran\n\n'
  let parts = $derived(typeof receipt === 'number'
    ? { host: text.slice(0, receipt).trim(), answer: text.slice(receipt).trim() }
    : text.startsWith(stamp) ? { host: '', answer: text.slice(stamp.length) } : { host: text, answer: '' })
</script>

<!-- Host receipts can contain operator-defined display names and check labels. -->
{#if parts.host}<div class="receipt">{parts.host}</div>{/if}
{#if parts.answer}<Markdown text={parts.answer}/>{/if}

<style>
  .receipt { white-space: pre-wrap; overflow-wrap: anywhere; line-height: 1.65 }
  .receipt + :global(*) { margin-top: .75rem }
</style>
