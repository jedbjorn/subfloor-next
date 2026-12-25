<script lang="ts" generics="T extends string">
  import type { Component } from 'svelte'

  // Two to four things to begin with, side by side: an icon, a name and one short line each, centred.
  // In a dialog they go two by two, and `focus` starts on the chosen one. The chosen one is blue.
  // For a switch between views use Segmented, for a list use ListRow.
  type Choice = { value: T; label: string; line: string; icon: Component<{ size?: number }>; title?: string }
  let { label, choices, value, choose, disabled = false, focus = false }: {
    label: string
    choices: Choice[]
    value?: T
    choose: (value: T) => void
    disabled?: boolean
    focus?: boolean
  } = $props()
  const id = $props.id()
</script>

<div class="choice-cards" role="group" aria-label={label} style:--n={choices.length}>
  {#each choices as choice (choice.value)}
    {const Icon = $derived(choice.icon)}
    {const line = $derived(id + '-' + choice.value)}
    <button type="button" aria-pressed={choice.value === value} aria-label={choice.label} aria-describedby={line}
      title={choice.title} {disabled} data-focus={(focus && choice.value === value) || undefined} onclick={() => choose(choice.value)}>
      <span class="row"><Icon size={16}/>{choice.label}</span>
      <small id={line}>{choice.line}</small>
    </button>
  {/each}
</div>

<style>
  .choice-cards { display: grid; grid-template-columns: repeat(var(--n), minmax(0, 224px)); justify-content: center; gap: var(--tool-gap); min-width: 0 }
  button { padding: 8px 6px; gap: 2px; background: var(--panel); border: 1px solid var(--edge); border-radius: 10px; text-align: center; display: grid; grid-template-columns: minmax(0, 1fr); align-content: center; align-items: center; justify-items: center }
  button:hover { background: var(--raised); border-color: var(--faint) }
  button[aria-pressed=true] { border-color: var(--accent); color: var(--accent); background: var(--selection) }
  span { font-size: 13px; font-weight: 580; justify-content: center; gap: 6px }
  small { font-size: 12px; line-height: 1.4; color: var(--dim); white-space: normal }
  :global(dialog) .choice-cards { grid-template-columns: repeat(2, minmax(0, 1fr)) }
  @media (max-width: 1100px) {
    .choice-cards { grid-template-columns: repeat(2, minmax(0, 1fr)) }
    button:last-child:nth-child(odd) { grid-column: 1 / -1 }
  }
</style>
