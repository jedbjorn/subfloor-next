<script lang="ts">
  // What was still in a merged run's worktree when the server cleared it away.
  import type { Leftover } from './api'
  import { size } from './attach.svelte'
  let { run, leftovers }: { run: string; leftovers: Leftover[] } = $props()
  const dropped = (left: Leftover) => left.files.filter(file => file.dropped)
  const files = (n: number) => n + (n === 1 ? ' file' : ' files')
</script>

{#each leftovers as left (left.id)}
  <div class="small dim leftover">
    {#if left.saved}
      <p>
        {files(left.count)} left in the worktree after the merge ·
        <a href={'/api/runs/' + run + '/leftovers/' + left.id} download>Download patch</a> · kept 30 days
      </p>
    {/if}
    {#if dropped(left).length}
      <details>
        <summary>{files(left.saved ? dropped(left).length : left.count)} removed with the worktree, not kept</summary>
        <ul>
          {#each dropped(left) as file (file.path)}<li><code>{file.path}</code> · {size(file.size)}</li>{/each}
        </ul>
      </details>
    {/if}
  </div>
{/each}

<style>
  .leftover { overflow-wrap: anywhere; margin-bottom: 12px }
  ul { margin: 0; padding-left: 1.2em }
</style>
