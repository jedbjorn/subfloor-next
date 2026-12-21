<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue } from 'svelte/elements'

  // A labelled control. The control goes inside as children, so its binding stays with the caller.
  // `hint` is one short line under the control. With `for`, the label points at a control by id
  // instead of wrapping it (use this when the field holds more than one control).
  let { label, hint, for: target, class: klass, children }: {
    label: string | Snippet
    hint?: string | Snippet
    for?: string
    class?: ClassValue
    children: Snippet
  } = $props()
</script>

{#snippet text(value: string | Snippet)}
  {#if typeof value === 'string'}{value}{:else}{@render value()}{/if}
{/snippet}

{#if target}
  <div class={['field', klass]}>
    <label for={target}>{@render text(label)}</label>
    {@render children()}
    {#if hint}<small>{@render text(hint)}</small>{/if}
  </div>
{:else}
  <label class={['field', klass]}>
    <span>{@render text(label)}</span>
    {@render children()}
    {#if hint}<small>{@render text(hint)}</small>{/if}
  </label>
{/if}
