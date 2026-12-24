<script lang="ts">
  import type { Snippet } from 'svelte'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import type { KeyPage } from './api'

  // The provider's own page for its keys. The server holds the one table of
  // addresses (src/vault/key_pages.rs). `inline`: a word in a sentence.
  let { page, inline = false, children }: { page: KeyPage; inline?: boolean; children: Snippet } = $props()
</script>

<a class={['link', inline ? 'inline' : 'row']} href={page.url} target="_blank" rel="noopener noreferrer"
  title={'Opens ' + page.at + ' in a new tab'}>{@render children()}{#if !inline}<ExternalLink size={13} aria-hidden="true"/>{/if}</a>

<style>
  .inline { font-size: inherit; text-decoration: underline; text-underline-offset: 3px }
</style>
