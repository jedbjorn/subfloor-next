<script lang="ts">
  import { result } from './visibleResults'
  import { Status } from './lib/ui'
  import Image from '@lucide/svelte/icons/image'
  import Video from '@lucide/svelte/icons/video'
  import Archive from '@lucide/svelte/icons/archive'
  import FileText from '@lucide/svelte/icons/file-text'
  import Presentation from '@lucide/svelte/icons/presentation'
  import { timestamp, type Output } from './api'
  import { retention, unavailable } from './output'
  import { workspace as ws } from './workspace.svelte'

  let { items }: { items: Output[] } = $props()
  const icons = { image: Image, video: Video, markdown: FileText, deck: Presentation, archive: Archive }
</script>

<div class="row wrap">
  {#each items as item (item.id)}
    {const Icon = $derived(icons[item.kind])}
    {const expired = $derived(unavailable(item))}
    <a {@attach result(item.result_id)} class={{expired}} data-output={item.id} href={ws.outputLink(item.id)}
      title={item.evidence ? retention(item) : expired ? 'Expired' : item.kept_at ? 'Kept ' + timestamp(item.kept_at, true) : 'Expires ' + timestamp(item.expires_at!, true)}>
      <Icon size={16}/>
      <span class="truncate">{item.name}</span>
      {#if item.moved_to}<span>Moved</span>{:else if expired}<span>{item.evidence ? 'Deleted' : 'Expired'}</span>{:else if item.kept_at}<Status state="done" label="Kept" size="dense" embedded written/>{/if}
    </a>
  {/each}
</div>

<style>
  a {
    display: flex;
    align-items: center;
    max-width: 100%;
    border: 1px solid var(--blue-edge);
    background: var(--selection);
    text-decoration: none;
    color: var(--accent);
    padding: 6px 10px;
    font-size: 12.5px;
    border-radius: 7px;
    gap: 7px;
  }
  a:hover { border-color: var(--accent) }
  .expired { color: var(--dim); background: var(--raised); border-color: var(--line) }
</style>
