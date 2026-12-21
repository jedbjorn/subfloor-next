<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open'
  import { docsUrl } from './documentation'

  let { page, section, label = 'Docs' }: {
    page: 'admin' | 'delivery' | 'models' | 'jobs' | 'tailscale' | 'workspace'
    section: string
    label?: string
  } = $props()
</script>

<a class="link help-link" href={docsUrl('help/' + page + '.html#' + section)}
  target="_blank" rel="noopener noreferrer">
  <BookOpen size={14} aria-hidden="true"/>{label}
</a>

<style>
  .help-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-height: 24px;
    white-space: nowrap;
    font-weight: 500;
    font-size: 13px;
  }
</style>
