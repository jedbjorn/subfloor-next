<script lang="ts" generics="T extends string">
  import type { Component, Snippet } from 'svelte'
  import type { ClassValue, HTMLAttributes } from 'svelte/elements'

  // The switch: two or three choices, the chosen one is blue. Give it `options` and a `value`,
  // or put your own `<button aria-pressed>` children inside when a choice needs more than a label.
  // For more than three choices, or for the sections of a page, use Tabs. `fill` is for a dialog or
  // a form: the choices share the full width and stand 32 px high.
  type Option = { value: T; label: string; icon?: Component<{ size?: number }>; title?: string; disabled?: boolean }
  let { label, options, value = $bindable(), onchange, disabled = false, fill = false, class: klass, children, ...rest }: Omit<HTMLAttributes<HTMLDivElement>, 'class' | 'onchange'> & {
    label: string
    options?: Option[]
    value?: T
    onchange?: (value: T) => void
    disabled?: boolean
    fill?: boolean
    class?: ClassValue
    children?: Snippet
  } = $props()
</script>

<div class={['segments', fill && 'fill', klass]} role="group" aria-label={label} {...rest}>
  {#if options}
    {#each options as option (option.value)}
      {const Icon = $derived(option.icon)}
      <button type="button" aria-pressed={value === option.value} title={option.title} disabled={disabled || option.disabled}
        onclick={() => { value = option.value; onchange?.(option.value) }}>
        {#if Icon}<Icon size={14}/>{/if}{option.label}
      </button>
    {/each}
  {:else}
    {@render children?.()}
  {/if}
</div>
