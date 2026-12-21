<script lang="ts">
  import type { ClassValue, HTMLButtonAttributes } from 'svelte/elements'
  import Button from './Button.svelte'

  // Stop something that is running: a turn, a job, a check, a research run. An ordinary action,
  // so an ordinary pill with the stop square in the words' own colour: the quiet pill, grey at
  // rest and ink on hover. It is never red. Red is a status (failed, blocked) and `danger` is for
  // what removes something; a stop is neither. `stopping` once it has been asked: it says so and
  // waits. `confirming` is the second press where a stop is asked twice: the plain pill, in ink.
  type Props = Omit<HTMLButtonAttributes, 'class' | 'children'> & {
    label?: string
    stopping?: boolean
    confirming?: boolean
    size?: 'sm' | 'md' | 'field'
    class?: ClassValue
  }
  let { label = 'Cancel', stopping = false, confirming = false, size = 'sm', disabled, class: klass, ...rest }: Props = $props()
  let square = $derived(size === 'sm' ? 10 : 11)
</script>

<Button variant={confirming ? 'default' : 'quiet'} {size} class={klass} disabled={disabled || stopping} {...rest}>
  <svg viewBox="0 0 24 24" width={square} height={square} aria-hidden="true"><rect x="4" y="4" width="16" height="16" rx="3" fill="currentColor"/></svg>{stopping ? 'Stopping…' : label}
</Button>
