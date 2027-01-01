<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import { api, message } from './api'
  import type { Inventory } from './environments'
  import Environments from './Environments.svelte'
  import TestBox from './TestBox.svelte'
  import { Button, Card } from './lib/ui'

  let owner = $derived(ws.data!.is_owner)
  let projects = $derived(ws.data!.projects.filter(p => p.role === 'admin'))
  let boxes = $state.raw<Inventory['boxes']>()
  let error = $state('')
  let refresh = $state(0)

  // A project admin sees only the pool's project-safe view. Other projects'
  // holder details, host addresses and recovery images stay on the owner API.
  $effect(() => {
    refresh
    ws.anywhere('machines')
    if (owner || !projects.length) return
    const controller = new AbortController()
    api<Inventory>('/projects/' + projects[0].id + '/environments', undefined, controller.signal)
      .then(data => { if (!controller.signal.aborted) { boxes = data.boxes; error = '' } })
      .catch(e => { if (!controller.signal.aborted) { boxes = undefined; error = message(e) } })
    return () => controller.abort()
  })
  function open(project: string) {
    ws.navigate({ tab: 'Admin', admin: 'Environments', project, conversation: undefined, draft: undefined, context: undefined, stream: undefined })
  }
</script>

<section class="machines" aria-label="VM pool">
  <header>
    <h2>VM pool</h2>
    <p class="dim">All projects share compatible test boxes. Each project chooses its own dev target and checks.</p>
    <p>{owner ? 'As server owner, you can manage machines and pause new work across projects.' :
      'As a project admin, you can check availability and request a dev machine from Environments. Only the server owner can change a shared machine.'}</p>
  </header>
  {#if projects.length}
    <Card as="details" pad class="targets" open={!owner}>
      <summary>Project dev targets · {projects.length}</summary>
      {#each projects as p (p.id)}
        <div class="row wrap target">
          <div class="grow">
            <h3>{p.name}</h3>
            <p class="dim">{p.dev} · {p.verify.trim() ? 'Dev check saved' : 'No dev check'}{p.dev_paused ? ' · New work paused' : ''}</p>
          </div>
          <Button size="sm" aria-label={'Environments for ' + p.name} onclick={() => open(p.id)}>Environments</Button>
        </div>
      {/each}
    </Card>
  {/if}
  {#if owner}
    <Environments view="Server" globalPool/>
  {:else}
    <div class="row wrap">
      <h3 class="grow">Shared test boxes</h3>
      <Button onclick={() => refresh++}>Reload</Button>
    </div>
    {#if error}
      <p class="warn" role="alert">Couldn’t read shared test boxes. {error} Reload to check your access.</p>
    {:else if boxes}
      {#each boxes as machine (machine.id)}
        <Card as="article" pad aria-label={machine.name}>
          <h3>{machine.name}</h3>
          <TestBox {machine} now={Date.now()} changed={() => refresh++}/>
        </Card>
      {:else}
        <p class="dim">No shared test boxes available. The server owner can connect a tagged test guest.</p>
      {/each}
    {:else}
      <p role="status">Reading shared test boxes…</p>
    {/if}
  {/if}
</section>

<style>
  .machines { overflow-wrap: anywhere; min-width: 0; font-size: 13px }
  header, :global(.record.targets) { margin-bottom: var(--section-gap) }
  p { margin-top: 5px }
  summary { cursor: pointer; font-weight: 550 }
  .target { padding-top: 10px; border-top: 1px solid var(--line) }
  .target .grow { flex-basis: 210px }
</style>
