<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import { onMount } from 'svelte'
  import { api, message, timestamp, type ExposureDirection, type ExposurePattern } from './api'
  import { directionLabels } from './exposure'
  import { Button, Card } from './lib/ui'

  // Settings manage one scope. History groups the places this person can see.
  let { project, server = false }: { project?: string; server?: boolean } = $props()
  let settings = $derived(project || server)
  type Rule = {
    id: string; project: string | null; pattern: ExposurePattern; builtin: string | null
    count: number; enabled: boolean; manage: boolean
  }
  type Match = {
    id: number; at: string; surface: string; direction: ExposureDirection; chat?: string; run?: string
  }
  const path = '/exposure/exceptions'
  let rules = $state.raw<Rule[]>([])
  let expanded = $state('')
  let matches = $state.raw<Match[]>([])
  let busy = $state(false)
  let error = $state('')

  async function load(rule?: Rule) {
    busy = true
    error = ''
    try {
      if (rule) await api(path + '/' + rule.id, { enabled: !rule.enabled })
      rules = await api<Rule[]>(path + (server ? '?server=true' : project ? '?project=' + project : ''))
    } catch (e) { error = message(e) } finally { busy = false }
  }
  onMount(() => { void load() })

  async function places(id: string, more = false) {
    if (!more) {
      expanded = expanded === id ? '' : id
      matches = []
    }
    if (!expanded) return
    busy = true
    error = ''
    try {
      const cursor = more ? '?before=' + matches.at(-1)!.id : ''
      const page = await api<Match[]>(path + '/' + id + '/matches' + cursor)
      matches = [...matches, ...page]
    } catch (e) { error = message(e) } finally { busy = false }
  }
</script>

{#if settings || rules.length || error}
  <Card as="section" pad class="exceptions">
    {#if settings}
      <h2>Secret warning exceptions</h2>
      {#if server}<p class="small dim">Only for DevOps chats and server text outside projects.</p>{/if}
      <p class="small dim">Choose “Not a secret” on a warning to add an exception. <HelpLink page="workspace" section="members-keys" label="How exposure exceptions work"/></p>
    {:else}
      <h4>Exceptions</h4>
    {/if}
    {#if error}<p class="alert small" role="alert">{error}</p>{/if}
    {#each rules as rule (rule.id)}
      <div class="rule small">
        <div class="row wrap">
          <strong class="grow">
            {#if !settings}{rule.project ?? 'Server'} · {/if}
            {rule.builtin ?? (rule.project === null ? 'Server exception' : 'Project exception')}{rule.enabled ? '' : ' · Off'}
          </strong>
          {#if settings}
            <span>{rule.count} {rule.count === 1 ? 'match' : 'matches'}</span>
            {#if rule.manage}
              <Button size="sm" disabled={busy} onclick={() => load(rule)}>
                {rule.builtin ? (rule.enabled ? 'Turn off' : 'Turn on') : 'Remove'}
              </Button>
            {/if}
          {:else}
            <Button size="sm" variant="quiet" disabled={busy} aria-expanded={expanded === rule.id}
              onclick={() => places(rule.id)}>{rule.count} {rule.count === 1 ? 'match' : 'matches'}</Button>
          {/if}
        </div>
        <p>{rule.pattern.rule}{#if rule.pattern.key} · <strong>{rule.pattern.key}</strong>{/if}</p>
        <p class="dim">{rule.pattern.shape ?? 'Exact match only'}</p>
        {#if expanded === rule.id}
          {#each matches as match (match.id)}
            <p><time datetime={match.at}>{timestamp(match.at, true)}</time> · {directionLabels[match.direction]} · {match.surface}
              {#if match.run} · Run {match.run}{:else if match.chat} · Chat {match.chat}{/if}</p>
          {/each}
          {#if matches.length && matches.length < rule.count}
            <Button size="sm" disabled={busy} onclick={() => places(rule.id, true)}>Show more</Button>
          {/if}
        {/if}
      </div>
    {/each}
  </Card>
{/if}

<style>
  .rule { border-top: 1px solid var(--line); padding-top: 10px; overflow-wrap: anywhere }
  .rule p { margin-top: 5px }
</style>
