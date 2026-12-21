<script lang="ts">
  import FilePlus2 from '@lucide/svelte/icons/file-plus-2'
  import type { Run } from './api'
  import { workLabel } from './delivery'
  import { featureLabel, specLabel, streamLabel } from './references'
  import DocumentEditor from './DocumentEditor.svelte'

  let { title, text, run, label }: { title: string; text: string; run?: Run; label?: string } = $props()
  let open = $state(false)

  // Private context is separate from the proposed title and shared Markdown.
  function sourceLabel(item: Run) {
    const source = item.spec_review ?? item
    const scope = source.feature_id || source.feature_ref ? featureLabel(source.feature_ref) : ''
    const label = item.spec_review ? specLabel(item.spec_review)
      : item.stream_split ? streamLabel(item.stream_split) : item.kind === 'ask' ? '' : workLabel(item)
    return [label, scope].filter(Boolean).join(' · ')
  }
</script>

<button class="btn compact" aria-label="Save to Docs" title="Save to Docs" onclick={() => open = true}><FilePlus2 size={14}/><span>Save to Docs</span></button>
{#if open}
  <DocumentEditor source={{ title, body: text, label: label ?? (run && sourceLabel(run)) }} close={() => open = false}/>
{/if}

<style>
  @media (max-width: 580px) { :global(dialog) span { display: none } }
</style>
