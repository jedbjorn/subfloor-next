<script lang="ts">
  import type { Snippet } from 'svelte'
  import Search from '@lucide/svelte/icons/search'
  import X from '@lucide/svelte/icons/x'

  let {
    title, search, query = $bindable(''), onquery, filters, actions, info, tabs, children,
    panes = false, detail = false, full = false,
  }: {
    title: string
    search?: string
    query?: string
    onquery?: () => void
    filters?: Snippet
    actions?: Snippet
    info?: Snippet
    tabs?: Snippet
    children: Snippet
    panes?: boolean
    detail?: boolean
    full?: boolean
  } = $props()
  let input = $state<HTMLInputElement>()
  function clearSearch() {
    query = ''
    onquery?.()
    input?.focus()
  }
</script>

<main class={['workspace-page', { panes }]} aria-label={title}>
  <header class={['page-toolbar', { detail, searching: !!search, filtered: !!filters }]}>
    <div class="page-heading">
      <h1>{title}</h1>
      {#if actions}<div class="page-actions">{@render actions()}</div>{/if}
    </div>
    {#if search}
      <div class="search">
        <Search size={15}/>
        <input class="control" type="search" aria-label={search} placeholder={search + '…'}
          autocomplete="off" bind:this={input} bind:value={query} oninput={onquery}/>
        {#if query}
          <button type="button" class="icon" aria-label="Clear search" onclick={clearSearch}><X size={14}/></button>
        {/if}
      </div>
    {/if}
    {#if filters || info}
      <div class="page-meta">
        {#if filters}<div class="filters">{@render filters()}</div>{/if}
        {#if info}<div class="info small dim truncate">{@render info()}</div>{/if}
      </div>
    {/if}
  </header>
  {#if panes}
    {@render children()}
  {:else}
    <div class="page-body">
      {@render tabs?.()}
      {#if full}
        {@render children()}
      {:else}
        <div class="page-content">{@render children()}</div>
      {/if}
    </div>
  {/if}
</main>

<style>
  .workspace-page { flex: 1; min-height: 0; min-width: 0; display: flex; flex-direction: column }
  .page-toolbar {
    display: grid;
    grid-template-columns: minmax(0,2fr) minmax(0,1fr);
    align-items: center;
    flex: none;
    gap: var(--tool-gap);
    padding: 14px var(--gutter);
    min-height: calc(29px + var(--control-height));
    border-bottom: 1px solid var(--line);
    background: var(--bg);
  }
  .searching {
    /* Keep equal side columns while reserving space for titles and actions. */
    --search-space: max(170px, calc(100vw - var(--project-rail, 0px) - 2 * var(--gutter) - 2 * var(--tool-gap) - 720px));
    grid-template-columns: minmax(0,1fr) min(var(--search-width), var(--search-space)) minmax(0,1fr);
  }
  /* The page starts beside the project rail. The search stays under the middle of the header's navigation. */
  .searching .search { margin-inline: calc(var(--project-rail, 0px) / -2) calc(var(--project-rail, 0px) / 2) }
  /* Only a page with a list under its title lines its actions up with that list.
     The others give the project rail's width back to their actions. */
  .workspace-page:not(.panes) { --title-give: var(--project-rail, 0px) }
  h1 {
    min-width: calc(var(--role-width) - var(--gutter) - var(--tool-gap) - var(--title-give, 0px));
    font-size: 20px;
    letter-spacing: -.03em;
  }
  .page-heading {
    display: grid;
    grid-template-columns: max-content minmax(0,1fr);
    align-items: center;
    gap: var(--tool-gap);
    min-width: 0;
  }
  .page-actions, .page-meta, .search { display: flex; min-width: 0; align-items: center; gap: var(--tool-gap) }
  .page-actions { flex-wrap: wrap }
  .page-meta { grid-column: 2 }
  .searching .page-meta { grid-column: 3 }
  .info { margin-left: auto; text-align: right }
  .search { position: relative; color: var(--dim); grid-column: 2 }
  .search :global(> svg) { position: absolute; left: 10px; pointer-events: none }
  input { padding-inline: 32px; color: var(--ink) }
  input::-webkit-search-cancel-button { display: none }
  .search button { position: absolute; right: 2px; height: calc(100% - 4px); width: 28px }
  .filters { width: min(var(--filter-width), 100%); min-width: 0 }
  @media (max-width: 860px) {
    .page-toolbar {
      grid-template-columns: minmax(0,1fr) min(40%, var(--filter-width));
      padding-block: 10px;
      min-height: calc(21px + var(--control-height));
    }
    h1 { min-width: 0; font-size: 18px }
    .page-heading { grid-column: 1 / -1; display: flex; flex-wrap: wrap; justify-content: space-between }
    .searching .page-heading { min-height: var(--control-height) }
    .page-actions { margin-left: auto; justify-content: flex-end; max-width: 100% }
    .page-meta, .searching .page-meta { display: contents }
    .search { grid-column: 1 / -1; grid-row: 2 }
    .searching .search { margin-inline: 0 }
    .filtered .search { grid-column: 1 }
    .filters { grid-column: 2; grid-row: 2; width: 100% }
    .info { display: none }
    .detail { display: none }
  }
</style>
