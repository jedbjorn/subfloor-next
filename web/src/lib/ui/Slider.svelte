<script lang="ts">
  import type { ClassValue, HTMLInputAttributes } from 'svelte/elements'

  // A value on a scale, picked by dragging or with the arrow keys. Give it `min`, `max`, `step`
  // and a `label`. `format` writes the chosen value beside the track, such as "90%". `onchange`
  // runs once, when the person lets go.
  type Props = Omit<HTMLInputAttributes, 'class' | 'type' | 'value' | 'onchange' | 'min' | 'max' | 'step'> & {
    label: string
    min: number
    max: number
    step?: number
    value?: number
    format?: (value: number) => string
    onchange?: (value: number) => void
    class?: ClassValue
  }
  let { label, min, max, step = 1, value = $bindable(min), format = String, onchange, class: klass, ...rest }: Props = $props()
</script>

<span class={['slider', klass]}>
  <input type="range" aria-label={label} aria-valuetext={format(value)} {min} {max} {step} bind:value
    onchange={() => onchange?.(value)} {...rest}/>
  <output>{format(value)}</output>
</span>

<style>
  .slider { display: flex; align-items: center; gap: 12px; max-width: 360px }
  input { flex: 1; min-width: 0; height: 32px; margin: 0; accent-color: var(--accent); cursor: pointer }
  input:disabled { cursor: default }
  output { min-width: 4ch; text-align: right; font-weight: 600; font-variant-numeric: tabular-nums; color: var(--ink) }
</style>
