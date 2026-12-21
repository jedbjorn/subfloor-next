<script lang="ts">
  import Clock3 from '@lucide/svelte/icons/clock-3'

  let { seconds }: { seconds: number } = $props()
</script>

<span class={['row small', { warn: seconds <= 30 }]} role="timer">
  <Clock3 size={14}/>
  {#if seconds > 0}
    {Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, '0')} left
  {:else}
    Time up
  {/if}
</span>

<style>
  span { gap: 5px; font-variant-numeric: tabular-nums; white-space: nowrap }
</style>
