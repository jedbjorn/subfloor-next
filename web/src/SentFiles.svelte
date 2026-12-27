<script lang="ts">
  import Image from '@lucide/svelte/icons/image'
  import FileIcon from './FileIcon.svelte'
  import Lightbox from './Lightbox.svelte'
  import { about, fileUrl, size } from './attach.svelte'
  import type { ChatFile } from './api'
  import { workspace as ws } from './workspace.svelte'

  // What went with a message. Pictures show and open large. Of a deleted file only the name stays; a redline
  // attached to a spec outlives its chat.
  let { files }: { files: ChatFile[] } = $props()
  let open = $state<string>()
  // A loaded older page can outlive a close in this or another window.
  const deleted = (file: ChatFile) => file.deleted || (ws.retainedFiles && !ws.retainedFiles.has(file.id))
  let gone = $derived(files.filter(deleted))
  let here = $derived(files.filter(f => !deleted(f)))
  let pictures = $derived(here.filter(f => f.kind === 'picture'))
  let shown = $derived(pictures.map(f => ({
    name: f.name, bytes: f.bytes, src: fileUrl(f.id), redline: f.redline ? { id: f.id, spec: f.spec } : undefined,
  })))
  let blind = $derived(pictures.find(f => f.sight !== undefined))
</script>

{#if gone.length}
  <div class="gone">
    {#each gone as file (file.id)}
      <span>{#if file.kind === 'picture'}<Image size={13}/>{:else}<FileIcon name={file.name} unread={file.kind === 'raw'} size={13}/>{/if}{file.name} <strong>Deleted</strong></span>
    {/each}
  </div>
{/if}
{#if here.length}
  <div class="sent">
    {#each here as file (file.id)}
      {#if file.kind === 'picture'}
        <button type="button" class="shot" aria-label="Open {file.name} large" title="{file.name} · {size(file.bytes)}"
          onclick={() => open = file.id}><img src={fileUrl(file.id)} alt={file.name}></button>
      {:else}
        <a class="doc" href={fileUrl(file.id)} download={file.name} title="Download {file.name}">
          <FileIcon name={file.name} unread={file.kind === 'raw'}/><span><b>{file.name}</b><small>{about(file)}</small></span>
        </a>
      {/if}
    {/each}
  </div>
  {#if blind}
    <p class="blind">This model can’t see pictures. {blind.sight ? blind.sight + ' described ' + (pictures.length > 1 ? 'them.' : 'it.') : 'It was told so.'}</p>
  {/if}
{/if}
{#if open && pictures.some(f => f.id === open)}
  <Lightbox items={shown} start={pictures.findIndex(f => f.id === open)} close={() => open = undefined}/>
{/if}

<style>
  .sent, .gone { align-self: flex-end; display: flex; flex-wrap: wrap; justify-content: flex-end; max-width: 94%; margin-top: 8px }
  .sent { gap: 8px }
  .shot {
    display: block; flex: none; height: 168px; max-width: 100%; padding: 0; border-radius: 12px; overflow: hidden; border: 1px solid var(--line); background: var(--well); cursor: zoom-in;
    box-shadow: var(--lift-1); transition: transform .2s var(--ease-settle), border-color .18s var(--ease-out);
  }
  .shot:hover { border-color: var(--faint); transform: translateY(-1px) }
  .shot img { display: block; height: 100%; width: auto; min-width: 60px; max-width: 100%; object-fit: cover }
  .doc {
    display: grid; grid-template-columns: 26px minmax(0, 1fr); align-items: center; gap: 9px; height: 56px; max-width: 232px; padding: 0 14px 0 11px; text-align: left;
    border: 1px solid var(--line); border-radius: 10px; background: var(--panel); color: var(--ink); text-decoration: none;
  }
  .doc:hover { border-color: var(--faint) }
  .doc :is(b, small) { display: block; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .doc b { font-size: 12.5px; font-weight: 560; line-height: 1.3 }
  .doc small { font-size: 11.5px; line-height: 1.35; color: var(--dim); font-variant-numeric: tabular-nums }
  .gone { align-items: center; gap: 6px 8px; font-size: 12px }
  .gone span { display: inline-flex; align-items: center; gap: 6px; min-height: 26px; padding: 0 10px 0 8px; border: 1px dashed var(--line-2); border-radius: 8px; color: var(--dim); overflow-wrap: anywhere }
  .gone strong { font-weight: 500 }
  .blind { align-self: flex-end; margin-top: 6px; font-size: 12px; color: var(--faint) }
  @media (max-width: 600px) {
    .sent { max-width: 100% }
    .shot { height: 132px }
  }
  @media (prefers-reduced-motion: reduce) { .shot:hover { transform: none } }
</style>
