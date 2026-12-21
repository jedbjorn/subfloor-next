<script lang="ts">
  import Info from '@lucide/svelte/icons/info'
  import { docsUrl } from './documentation'

  let { page, section, label = 'How this works' }: {
    page: 'admin' | 'delivery' | 'models' | 'jobs' | 'tailscale' | 'workspace'
    section?: string
    label?: string
  } = $props()
</script>

<a class="help-link" href={docsUrl('help/' + page + '.html' + (section ? '#' + section : ''))} aria-label={label}
  target="_blank" rel="noopener noreferrer"><Info size={16} aria-hidden="true"/><span class="tip" aria-hidden="true">{label}</span></a>

<style>
  .help-link {
    position: relative;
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
  .tip {
    display: none;
    position: absolute;
    top: calc(100% + 6px);
    right: -4px;
    z-index: 20;
    padding: 5px 9px;
    border: 1px solid var(--edge);
    border-radius: 6px;
    background: var(--raised);
    color: var(--ink);
    box-shadow: 0 4px 14px rgb(0 0 0 / .18);
    font-size: 12px;
    font-weight: 500;
    line-height: 1.3;
    white-space: nowrap;
    pointer-events: none;
  }
  .help-link:hover .tip, .help-link:focus-visible .tip { display: block }
  @media (pointer: coarse) {
    .help-link::after { content: ''; position: absolute; inset: -10px }
  }
</style>
