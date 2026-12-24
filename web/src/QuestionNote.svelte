<script lang="ts">
  import type { ClassValue } from 'svelte/elements'

  // One line that grows with the person's own words. What is typed is kept
  // on this device (`questions.svelte.ts`), so a reload does not lose it.
  let { value, label, change, onkeydown, class: klass }: {
    value: string; label: string; change: (value: string) => void
    onkeydown?: (event: KeyboardEvent) => void; class?: ClassValue
  } = $props()
  let field: HTMLTextAreaElement
  $effect(() => {
    value
    field.style.height = 'auto'
    field.style.height = field.scrollHeight + 2 + 'px'
  })
</script>

<textarea bind:this={field} class={['note', klass]} rows="1" maxlength="4000" placeholder="Comment" aria-label={label} data-kept
  {value} oninput={event => change(event.currentTarget.value)} {onkeydown}></textarea>

<style>
  .note {
    margin-top: 6px; min-height: 36px; resize: none; overflow: hidden; padding: 7px 12px; line-height: 1.5; font-size: 13px;
    background: transparent; border-color: var(--line); border-radius: 10px;
  }
  .note:hover { border-color: var(--line-2) }
  .note:focus, .note:not(:placeholder-shown) { background: var(--well) }
  @media (max-width: 860px) { .note { min-height: 44px; padding-block: 9px; font-size: 16px } }
</style>
