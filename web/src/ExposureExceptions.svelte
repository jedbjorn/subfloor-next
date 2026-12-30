<script lang="ts">
  import { onMount } from 'svelte'
  import { api, message, timestamp, type ExposureDirection, type ExposurePattern } from './api'
  import { directionLabels } from './exposure'
  import { Button, Card } from './lib/ui'

  // Project settings manage rules. History groups the places this person can see.
  let { project }: { project?: string } = $props()
  type Rule = {
    id: string; project: string; pattern: ExposurePattern; builtin: string | null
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
      rules = await api<Rule[]>(path + (project ? '?project=' + project : ''))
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

{#if project || rules.length || error}
  <Card as="section" pad class="exceptions">
    {#if project}
      <h2>Secret warning exceptions</h2>
      <p class="small dim">Choose “Not a secret” on a warning to add a pattern here. Matches go to History instead of Check in. GitHub checks stay on.</p>
    {:else}
      <h4>Exceptions</h4>
    {/if}
    {#if error}<p class="alert small" role="alert">{error}</p>{/if}
    {#each rules as rule (rule.id)}
      <div class="rule small">
        <div class="row wrap">
          <strong class="grow">
            {#if !project}{rule.project} · {/if}
            {rule.builtin ?? 'Project exception'}{rule.enabled ? '' : ' · Off'}
          </strong>
          {#if project}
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
        <p class="dim">{rule.pattern.shape}</p>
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
