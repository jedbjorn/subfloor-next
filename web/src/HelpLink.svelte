<script lang="ts">
  import Info from '@lucide/svelte/icons/info'
  import { docsUrl } from './documentation'

  let { page, section, label = 'How this works' }: {
    page: 'admin' | 'delivery' | 'models' | 'jobs' | 'tailscale' | 'workspace'
    section?: string
    label?: string
  } = $props()
</script>

<a class="help-link" href={docsUrl('help/' + page + '.html' + (section ? '#' + section : ''))} aria-label={label} title={label}
  target="_blank" rel="noopener noreferrer"><Info size={16} aria-hidden="true"/></a>

<style>
  .help-link {
    display: inline-flex;
    flex: none;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    vertical-align: middle;
    border-radius: 50%;
    color: var(--dim);
    text-decoration: none;
  }
  .help-link:hover { color: var(--accent); background: var(--hover) }
  .help-link:focus-visible { color: var(--accent) }
  @media (pointer: coarse) {
    .help-link { position: relative }
    .help-link::after { content: ''; position: absolute; inset: -10px }
  }
</style>
