<script lang="ts">
  import Markdown from './Markdown.svelte'

  let { text }: { text: string } = $props()
  const advice = 'Advice only · no operations ran\n\n'
</script>

{#if text.startsWith(advice)}
  <strong class="small dim">Advice only · no operations ran</strong>
  <Markdown text={text.slice(advice.length)}/>
{:else}
  <!-- Host receipts can contain operator-defined display names and check labels. -->
  <div class="receipt">{text}</div>
{/if}

<style>
  .receipt { white-space: pre-wrap; overflow-wrap: anywhere; line-height: 1.65 }
</style>
