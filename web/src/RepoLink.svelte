<script lang="ts">
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import Copy from '@lucide/svelte/icons/copy'
  import { api, type Project } from './api'

  let { project }: { project: Project } = $props()
  let id = $derived(project.id)
  let role = $derived(project.role)
  let result = $state<{ url: string | null }>()
  let failed = $state(false)
  let copied = $state(false)
  let copyFailed = $state(false)
  let retry = $state(0)

  // Resolve on opening Status or changing projects. Polling does not re-read Git.
  $effect(() => {
    const projectId = id
    void role
    void retry
    const controller = new AbortController()
    result = undefined
    failed = copied = copyFailed = false
    async function load() {
      try {
        const next = await api<{ url: string | null }>('/projects/' + projectId + '/repository', undefined, controller.signal)
        if (!controller.signal.aborted) result = next
      } catch {
        if (!controller.signal.aborted) failed = true
      }
    }
    void load()
    return () => controller.abort()
  })

  async function copy(event: MouseEvent) {
    event.stopPropagation()
    const projectId = id
    try {
      await navigator.clipboard.writeText(project.path)
      if (id === projectId) copied = true
    } catch {
      if (id === projectId) copyFailed = true
    }
  }
</script>

<span class="repository">
  {#if result?.url}
    <a class="link action" href={result.url} target="_blank" rel="noopener noreferrer"
      onclick={event => event.stopPropagation()}>
      <ExternalLink size={14} aria-hidden="true"/>Repository
    </a>
  {:else if result}
    <button class="link action" title="Copy the repository path on the Subfloor host" onclick={copy}>
      <Copy size={14} aria-hidden="true"/><span aria-live="polite">{copied ? 'Copied' : 'Copy path'}</span>
    </button>
    {#if copyFailed}<span class="dim small manual" role="status">{project.path}</span>{/if}
  {:else if failed}
    <button class="link action" onclick={event => { event.stopPropagation(); retry++ }}>Retry repository</button>
  {:else}
    <span class="dim small action" aria-label="Loading repository">Repository</span>
  {/if}
</span>

<style>
  .repository { display: inline-flex; gap: 7px; align-items: center; flex-wrap: wrap; min-width: 0 }
  .action { display: inline-flex; align-items: center; gap: 5px; min-height: 28px }
  .manual { user-select: all; overflow-wrap: anywhere }
</style>
