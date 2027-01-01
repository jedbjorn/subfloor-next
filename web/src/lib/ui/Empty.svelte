<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAttributes } from 'svelte/elements'

  // Nothing to show in this place: an icon and a heading if it is the whole page, one line of what
  // to do, one button. Also the line that stands there while the content loads, or why it did not.
  // `column`: an empty column of a board, drawn as the place a card would take.
  let { column = false, class: klass, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, 'class'> & {
    column?: boolean; class?: ClassValue; children: Snippet
  } = $props()
</script>

<div class={['empty', column && 'column', klass]} {...rest}>{@render children()}</div>

<style>
  .empty { margin: auto; padding: 42px 12px; text-align: center; color: var(--dim); font-size: 13px; max-width: 440px }
  .empty :global(:is(h2, h3)) { margin: 12px 0 6px; color: var(--ink) }
  .empty :global(.btn) { margin-top: 18px }
  .empty :global(.btn + .btn) { margin-left: 8px }
  .column { max-width: none; margin: 0; padding: 28px 4px; border: 1px dashed var(--line); border-radius: 9px; color: var(--faint); font-size: 12px }
</style>
