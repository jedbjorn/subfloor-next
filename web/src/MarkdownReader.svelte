<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import type { Output } from './api'
  import type { Snippet } from 'svelte'
  import Markdown from './Markdown.svelte'

  /** `children` follows the text in the same reading style. */
  let { text, outputs, children }: { text: string; outputs?: Output[]; children?: Snippet } = $props()
  let prefs = $derived(ws.data!.preferences)
</script>

<div class="reader" data-style={prefs.style} data-profile={prefs.profile}>
  <article><Markdown {text} {outputs}/></article>
  {@render children?.()}
</div>

<style>
  .reader { min-height: 100%; padding: var(--gutter); font-size: 16px }
  article { margin: auto; min-width: 0 }
  [data-profile=Compact] { font-size: 14px; padding: var(--section-gap) }
  [data-profile=Reading] { font: 20px Georgia, serif }
  [data-profile=Reading] article { max-width: 680px }
  [data-style=Light], [data-style=Sepia] {
    background: white; color: #24242b;
    --canvas: #00000006; --line: #0002; --edge: #0003; --code: #0001; --accent: #165fb8;
  }
  [data-style=Sepia] { background: #f3ead4; color: #48362c; --accent: #8a421e }
</style>
