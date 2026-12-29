<script lang="ts" generics="T">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLInputAttributes } from 'svelte/elements'

  // A choice in a form, or a pick from a list: the browser's own box in the system's blue, with
  // its words beside it as the label. Bind `checked`, or bind `group` to an array and give each
  // box its `value`. With no children it is the box alone: give it an `aria-label`.
  type Props = Omit<HTMLInputAttributes, 'class' | 'type' | 'checked' | 'value' | 'children'> & {
    checked?: boolean
    line?: boolean
    group?: T[]
    value?: T
    class?: ClassValue
    element?: HTMLInputElement
    children?: Snippet
  }
  let { checked = $bindable(false), line = false, group = $bindable(), value, class: klass, element = $bindable(), title, onchange, children, ...rest }: Props = $props()
  let on = $derived(group ? group.includes(value as T) : checked)

  function change(event: Event & { currentTarget: EventTarget & HTMLInputElement }) {
    const now = event.currentTarget.checked
    if (group) {
      const rest = group.filter((item: T) => item !== value)
      group = now ? [...rest, value as T] : rest
    } else checked = now
    onchange?.(event)
  }
</script>

{#if children}
  <label class={['checkbox', line && 'line', klass]} {title}>
    <input bind:this={element} type="checkbox" checked={on} onchange={change} {...rest}/>{@render children()}
  </label>
{:else}
  <input bind:this={element} class={klass} type="checkbox" checked={on} {title} onchange={change} {...rest}/>
{/if}
