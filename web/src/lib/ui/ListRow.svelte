<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue } from 'svelte/elements'

  // One row of a list inside a card: a machine, a project, a thing that waits. The name, its
  // `codes` in mono (a role, a tag), one line of detail under it, and one status in the column at
  // the right end. `note` is a second name at the end of the first line, in its own case: the
  // machine a project runs on. Put the rows in `<ul class="list-rows">`; a hairline parts them.
  // With `onclick` the row is a button and with `href` a link, so a `Status` in it is `embedded`.
  // `mono` sets the detail in mono, for a path or an address. `quiet` is for a row that is settled.
  let { title, codes = [], note, detail, mono = false, quiet = false, lead, status, onclick, href, label, hint, class: klass, ...rest }: {
    title: string
    codes?: string[]
    note?: string
    detail?: string
    mono?: boolean
    quiet?: boolean
    /** An icon before the name. */
    lead?: Snippet
    status?: Snippet
    onclick?: (event: MouseEvent) => void
    href?: string
    /** The accessible name, when the row's own words do not say what pressing it does. */
    label?: string
    /** The tooltip. */
    hint?: string
    class?: ClassValue
    [key: `data-${string}`]: string | undefined
  } = $props()
</script>

{#snippet body()}
  {#if lead}<span class="lead">{@render lead()}</span>{/if}
  <span class="text">
    <span class="t"><span class="name">{title}</span>{#each codes as code (code)}<span class="code">{code}</span>{/each}{#if note}<span class="n">{note}</span>{/if}</span>
    {#if detail}<span class={['d', { mono }]}>{detail}</span>{/if}
  </span>
  {#if status}<span class="s">{@render status()}</span>{/if}
{/snippet}

<li class={['list-row', { quiet }, klass]} {...rest}>
  {#if href}
    <a class="body" {href} target="_blank" rel="noopener noreferrer" aria-label={label} title={hint}>{@render body()}</a>
  {:else if onclick}
    <button class="body" {onclick} aria-label={label} title={hint}>{@render body()}</button>
  {:else}
    <div class="body" title={hint}>{@render body()}</div>
  {/if}
</li>
