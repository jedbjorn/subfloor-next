<script lang="ts">
  import { timestamp } from './api'
  import { ops } from './ops.svelte'
  import type { WaitAction, WaitRow } from './opsReference'
  import { reference } from './opsReference.svelte'
  import { opsQuestions, projectQuestions } from './questions.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card, GroupLabel, ListRow, SectionLabel, Status, Working } from './lib/ui'

  // What the owner needs in view to talk to DevOps: what waits, the machines,
  // the projects and what can be asked. A machine or a project puts its name
  // into the message; an example puts a starting sentence there. Nothing here
  // sends, and nothing here changes the server.
  let { put, leave, drawer = false }: {
    /** Put words into the composer, unsent. A name follows what is already typed. */
    put: (text: string, name?: boolean) => void
    /** A row opened something else: a drawer holding this panel closes first. */
    leave?: () => void
    /** Inside a drawer that carries the title. */
    drawer?: boolean
  } = $props()

  /** Rows shown before the rest is folded away. */
  const WAITS = 5
  const MACHINES = 6
  let allMachines = $state(false)
  let waits = $derived(reference.waits)
  // A list folds only when that hides at least two rows.
  let folds = $derived(reference.machines.length > MACHINES + 1)
  let machines = $derived(allMachines || !folds ? reference.machines : reference.machines.slice(0, MACHINES))
  let added = $derived(reference.machines.filter(m => m.added).length)
  let hidden = $derived(waits.total - Math.min(waits.you.length, WAITS))

  function open(action: WaitAction) {
    if ('ask' in action) return put(action.ask)
    leave?.()
    if ('ops' in action) {
      if (action.asks) opsQuestions.show('OPS')
      return ops.visit(action.ops)
    }
    if ('chat' in action && action.asks) projectQuestions.showIn(action.asks, action.project)
    if ('chat' in action) ws.openThread(action.chat, undefined, action.project)
  }
  // The header's Check in, as the tray opens it. It waits for a drawer to close.
  function checkIn() {
    leave?.()
    setTimeout(() => window.dispatchEvent(new Event('subfloor:check-in')))
  }
</script>

{#snippet wait(row: WaitRow)}
  {const action = $derived(row.action)}
  <ListRow title={row.title} detail={row.detail} data-wait={row.key}
    href={action && 'url' in action ? action.url : undefined}
    onclick={action && !('url' in action) ? () => open(action) : undefined}
    hint={!action ? undefined : 'url' in action ? 'Open on GitHub' : 'ask' in action ? 'Put in your message' : 'Open chat'}>
    {#snippet status()}<Status state={row.state} label={row.label} embedded live={false}/>{/snippet}
  </ListRow>
{/snippet}

{#if !drawer}
  <div class="head row">
    <SectionLabel as="h2" class="grow">Reference</SectionLabel>
    {#if reference.loading && !reference.fleet}
      <Working/>
    {:else if reference.readAt}
      <time class="mono small" datetime={reference.readAt} title={'Read ' + timestamp(reference.readAt, true)}>{timestamp(reference.readAt)}</time>
    {/if}
  </div>
{/if}

<section aria-label="Waiting on you">
  <GroupLabel count={reference.checkin ? waits.total : undefined}>Waiting on you</GroupLabel>
  {#if waits.you.length}
    <Card>
      <ul class="list-rows">
        {#each waits.you.slice(0, WAITS) as row (row.key)}{@render wait(row)}{/each}
        {#if hidden > 0}
          <ListRow title={hidden + ' more in Check in'} quiet onclick={checkIn}/>
        {/if}
      </ul>
    </Card>
  {:else if reference.checkin}
    <p class="none"><Status state="done" size="dense" decorative/>Nothing waiting.</p>
  {/if}
</section>

{#if waits.devops.length}
  <section aria-label="Waiting on DevOps">
    <GroupLabel count={waits.devops.length}>Waiting on DevOps</GroupLabel>
    <Card>
      <ul class="list-rows">
        {#each waits.devops as row (row.key)}{@render wait(row)}{/each}
      </ul>
    </Card>
  </section>
{/if}

<section aria-label="Machines">
  <GroupLabel count={reference.fleet ? reference.machines.length : undefined}>Machines</GroupLabel>
  {#if reference.fleet}
    <Card>
      <ul class="list-rows">
        {#each machines as m (m.key)}
          <ListRow title={m.name} codes={m.codes} detail={m.detail} quiet={!m.added} data-machine={m.name}
            hint="Put its name in your message" onclick={() => put(m.name, true)}>
            {#snippet status()}{#if m.status}<Status state={m.status.state} label={m.status.label} name={m.status.name} embedded live={false}/>{/if}{/snippet}
          </ListRow>
        {/each}
        {#if folds}
          <ListRow title={allMachines ? 'Show fewer' : reference.machines.length - MACHINES + ' more'} quiet
            onclick={() => allMachines = !allMachines}/>
        {/if}
      </ul>
    </Card>
    {#if added < 2}
      <p class="none">No dev machines yet. <button class="link" onclick={() => put('Help me connect a dev machine.')}>Add one with DevOps</button></p>
    {/if}
  {:else if reference.failed}
    <p class="none" role="status">Couldn’t read the machines. Refresh to try again.</p>
  {/if}
</section>

<section aria-label="Projects">
  <GroupLabel count={reference.projects.length}>Projects</GroupLabel>
  {#if reference.projects.length}
    <Card>
      <ul class="list-rows">
        {#each reference.projects as p (p.key)}
          <ListRow title={p.name} note={p.machine} detail={p.where} mono data-project={p.name}
            hint={p.path + ' · On ' + p.machine + ' · Put its name in your message'} onclick={() => put(p.name, true)}>
            {#snippet status()}{#if p.status}<Status state={p.status.state} label={p.status.label} embedded live={false}/>{/if}{/snippet}
          </ListRow>
        {/each}
      </ul>
    </Card>
  {:else}
    <p class="none">No projects yet. <button class="link" onclick={() => { leave?.(); ws.navigate({ ops: undefined }) }}>Add a project</button></p>
  {/if}
</section>

<section aria-label="Ask DevOps">
  <GroupLabel>Ask DevOps</GroupLabel>
  <div class="examples">
    {#each reference.examples as example (example.label)}
      <Button size="sm" title={example.text} onclick={() => put(example.text)}>{example.label}</Button>
    {/each}
  </div>
</section>

<style>
  .head { flex: none; min-height: var(--pane-bar-height); padding: 0 4px; gap: 10px }
  .head time { color: var(--faint) }
  section { display: grid; grid-template-columns: minmax(0,1fr); gap: 10px }
  section + section { margin-top: 20px }
  section > :global(.group-label) { padding: 0 4px }
  .none { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 6px; margin: 0; padding: 0 4px; font-size: 12.5px; color: var(--dim) }
  .examples { display: flex; flex-wrap: wrap; gap: 8px; padding: 0 2px }
</style>
