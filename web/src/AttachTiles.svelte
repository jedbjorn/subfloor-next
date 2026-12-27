<script lang="ts">
  import X from '@lucide/svelte/icons/x'
  import FileIcon from './FileIcon.svelte'
  import Lightbox from './Lightbox.svelte'
  import { about, size, type Attachments } from './attach.svelte'

  // What will go with the message. Pictures show as pictures.
  let { files, told = false }: { files: Attachments; told?: boolean } = $props()
  let open = $state<number>()
  let shown = $derived(files.items.filter(i => i.picture).map(i => ({ key: i.key, name: i.name, bytes: i.bytes, src: i.src! })))
</script>

{#if files.items.length}
  <div class="tiles">
    {#each files.items as item (item.key)}
      {#if item.picture}
        <figure class={['tile pic', { waiting: !item.saved }]} title="{item.name} · {size(item.bytes)}">
          <button type="button" class="open" aria-label="Open {item.name} large" onclick={() => open = shown.findIndex(s => s.key === item.key)}>
            <img src={item.src} alt="">
          </button>
          {@render remove(item)}
        </figure>
      {:else}
        <div class={['tile doc', { bad: item.bad, waiting: !item.saved && !item.bad }]} title={item.name}>
          <FileIcon name={item.name} unread={!!item.bad || item.saved?.kind === 'raw'}/>
          <span><b>{item.name}</b><small>{item.saved || item.bad ? about({ ...item, kind: item.saved?.kind }) : size(item.bytes)}</small></span>
          {@render remove(item)}
        </div>
      {/if}
    {/each}
    {#if told && files.ready.length}<span class="told">Sent files are deleted when this chat closes, including automatically when work is done.</span>{/if}
  </div>
{/if}

{#snippet remove(item: { key: number; name: string })}
  <button type="button" class="x" aria-label="Remove {item.name}" onclick={() => files.remove(item.key)}><X size={12}/></button>
{/snippet}

{#if open !== undefined && open >= 0}<Lightbox items={shown} start={open} close={() => open = undefined}/>{/if}

<style>
  .tiles { display: flex; flex-wrap: wrap; align-items: flex-start; gap: 10px; padding: 8px 2px 6px }
  .tile { position: relative; flex: none; margin: 0; height: 62px; border-radius: 10px; border: 1px solid var(--line); background: var(--well); animation: rise .24s var(--ease-out) }
  .waiting > :is(.open, span) { opacity: .55 }
  .open { display: block; height: 100%; padding: 0; border-radius: 9px; overflow: hidden; cursor: zoom-in }
  .pic { min-width: 62px; max-width: 132px }
  .pic img { display: block; height: 60px; width: auto; min-width: 60px; max-width: 130px; object-fit: cover }
  .doc { display: grid; grid-template-columns: 26px minmax(0, 1fr); align-items: center; gap: 9px; padding: 0 14px 0 11px; max-width: 232px; text-align: left }
  .doc b { display: block; font-size: 12.5px; font-weight: 560; line-height: 1.3; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .doc small { display: block; font-size: 11.5px; line-height: 1.35; color: var(--dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-variant-numeric: tabular-nums }
  .bad { border-style: dashed; border-color: color-mix(in srgb, var(--danger) 50%, var(--line)); background: transparent }
  .bad b { color: var(--dim); font-weight: 480 }
  .bad small, .bad > :global(.lucide) { color: var(--danger) }
  .x {
    position: absolute; top: -7px; right: -7px; width: 20px; height: 20px; padding: 0; display: grid; place-items: center; border-radius: 50%; color: var(--dim);
    background: var(--raised); border: 1px solid var(--line-2); box-shadow: var(--lift-1); opacity: 0; transition: opacity .12s linear, color .12s linear;
  }
  .tile:hover .x, .tile:focus-within .x, .bad .x { opacity: 1 }
  .x:hover { color: var(--ink); border-color: var(--dim) }
  .told { align-self: center; font-size: 12px; color: var(--faint); margin-left: 2px; animation: sf-fade .4s linear .2s both }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) } to { opacity: 1; transform: none } }
  @media (hover: none) { .x { opacity: 1 } }
  @media (max-width: 600px) {
    .x { width: 24px; height: 24px; top: -9px; right: -9px }
    /* A finger needs more than the round mark. */
    .x::after { content: ""; position: absolute; inset: -10px }
  }
</style>
