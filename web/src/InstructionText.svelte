<script lang="ts">
  /** A boot document or skill, shown as the agent reads it: plain text in its
   *  standard format, never through MD Converter (`instructionFile`). */
  let { text, label }: { text: string; label?: string } = $props()
</script>

<pre class="instruction-text" aria-label={label}>{text}</pre>

<style>
  pre {
    margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; tab-size: 4;
    font: 12.5px/1.55 var(--mono); color: var(--ink);
  }
</style>
