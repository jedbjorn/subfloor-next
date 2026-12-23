<script lang="ts">
  import X from '@lucide/svelte/icons/x'
  import { api, message } from './api'
  import { Status } from './lib/ui'

  // The commands you chose "Always allow in this project" for. They count for
  // your own agents only. Nothing is shown while there are none.
  let { project }: { project: string } = $props()
  type Allowed = { id: string; command: string }
  let list = $state<Allowed[]>([])
  let error = $state('')

  $effect(() => {
    const url = '/projects/' + project + '/allowed-commands'
    list = []
    void api<Allowed[]>(url).then(found => { if (url.includes(project)) list = found }, () => {})
  })

  async function remove(item: Allowed) {
    error = ''
    try {
      await api('/projects/' + project + '/allowed-commands/' + item.id + '/remove', {})
      list = list.filter(i => i.id !== item.id)
    } catch (e) { error = message(e) }
  }
</script>

{#if list.length}
  <div class="allowed" role="group" aria-label="Always allowed">
    <small>Always allowed for your agents</small>
    <ul>
      {#each list as item (item.id)}
        <li><code title={item.command}>{item.command}</code>
          <button type="button" class="link" aria-label={'Ask again for ' + item.command} title="Ask again" onclick={() => remove(item)}><X size={14}/></button></li>
      {/each}
    </ul>
    {#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}
  </div>
{/if}

<style>
  .allowed { display: grid; gap: 4px; min-width: 0 }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-height: 180px; overflow-y: auto }
  li { display: flex; align-items: center; gap: 8px; min-width: 0 }
  code { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
</style>
