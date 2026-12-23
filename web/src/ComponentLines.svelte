<script lang="ts">
  import { api, message } from './api'
  import type { ComponentLine } from './environments'
  import { Button } from './lib/ui'

  // One line per program the host keeps on this machine. The owner can Use
  // a newer release; patches of desktop control are adopted automatically.
  let { lines, owner, busy, checked }: {
    lines: ComponentLine[]; owner: boolean; busy: boolean; checked: () => void
  } = $props()
  let using = $state('')
  let error = $state('')

  async function use(line: ComponentLine) {
    if (!line.newer || line.revision === undefined || using) return
    using = line.id
    error = ''
    try {
      await api('/components/' + line.id + '/adopt', { platform: line.platform, version: line.newer, revision: line.revision },
        AbortSignal.timeout(1_200_000))
      checked()
    } catch (e) { error = message(e) }
    finally { using = '' }
  }
</script>

{#each lines as line (line.id)}
  <div class="component small" role="group" aria-label={line.name}>
    <div class="row wrap">
      <span>{line.name} · {line.program} {line.installed ?? '—'}</span>
      <strong class={line.level}>· {line.label}</strong>
    </div>
    {#if line.message}<span class="dim">{line.message}</span>{/if}
    {#if owner && line.download}<span class="warn">{line.download}</span>{/if}
    {#if owner && line.note}<span class="dim">{line.note}</span>{/if}
    {#if owner && line.newer}
      <div class="row wrap newer">
        <span class="grow">Newer: {line.program} {line.newer}</span>
        <Button disabled={busy || !!using} onclick={() => use(line)}>
          {using === line.id ? 'Downloading…' : 'Use ' + line.newer}
        </Button>
      </div>
    {/if}
    {#if error && using === '' }<span class="warn" role="alert">{error}</span>{/if}
  </div>
{/each}

<style>
  .component { display: grid; gap: 3px; margin-top: 6px; line-height: 1.5 }
  .component .row { gap: 0 6px }
  .newer { margin-top: 4px; gap: 6px 10px }
  .newer .grow { flex-basis: 140px }
</style>
