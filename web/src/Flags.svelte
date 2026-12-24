<script lang="ts">
  import { untrack } from 'svelte'
  import FlagIcon from '@lucide/svelte/icons/flag'
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw'
  import Check from '@lucide/svelte/icons/check'
  import { featureLabel, reference } from './references'
  import Dialog from './Dialog.svelte'
  import Markdown from './Markdown.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { featureFor, openFeature, scopeIds } from './planView'
  import { message, timestamp } from './api'
  import MessageReply from '@lucide/svelte/icons/message-square-reply'
  import QuestionIcon from '@lucide/svelte/icons/message-circle-question-mark'
  import FlagAnswer from './FlagAnswer.svelte'
  import { projectQuestions } from './questions.svelte'
  import { priorities, type Flag, type Priority } from './planning'
  import { groupByStream, groupLabel, labelled } from './streamGroups'
  import { Button, Card, Field, GroupLabel, Picker, Segmented } from './lib/ui'

  let { items }: { items: Flag[] } = $props()
  let flagId = $derived(ws.route.flag)
  let resolved = $state(false)
  let title = $state('')
  let body = $state('')
  let linked = $state('')
  let priority = $state<Priority>('medium')
  const rank = Object.keys(priorities)
  let busy = $state(false)
  let error = $state('')
  let draft = $state.raw<Flag>()
  // A flag sits with its feature's stream. Inside a stream the most urgent, then the newest, is first.
  let streamOf = $derived(new Map(ws.plan.features.map(f => [f.id, f.stream_id])))
  let groups = $derived(groupByStream(
    items.filter(f => f.resolved === resolved).sort((a, b) => rank.indexOf(a.priority) - rank.indexOf(b.priority) || b.number - a.number),
    ws.plan.streams, f => streamOf.get(f.feature_id ?? '')))
  let named = $derived(labelled(groups, ws.route.stream))
  // A question that was put off: answered here, in place.
  let answering = $state('')
  let asked = $derived(new Map(projectQuestions.items.filter(q => q.flag && q.status !== 'open').map(q => [q.flag!.id, q])))
  const close = () => ws.navigate({ flag: undefined, feature: undefined })
  $effect(() => {
    const id = flagId
    untrack(() => {
      draft = ws.plan.flags.find(f => f.id === id)
      title = draft?.title ?? ''
      body = draft?.body ?? ''
      priority = draft?.priority ?? 'medium'
      linked = draft?.feature_id ?? ws.route.feature ?? ''
      error = ''
    })
  })
  async function save(flag?: Flag) {
    if (busy) return
    busy = true
    error = ''
    try {
      const update = flag
        ? { id: flag.id, revision: flag.revision, title: flag.title, body: flag.body, feature_id: flag.feature_id, resolved: !flag.resolved }
        : { id: draft?.id, revision: draft?.revision, title: title.trim(), body, priority, feature_id: linked || null, resolved: draft?.resolved ?? false }
      await ws.savePlan('flags', update)
      if (!flag) {
        resolved = update.resolved
        close()
        const scope = scopeIds(ws.route.stream)
        if (scope && !scope.has(featureFor(linked)?.stream_id ?? null)) ws.navigate({ stream: undefined })
      }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="page-body">
  <div class="page-tools">
    <Segmented label="Flag status">
      {#each [false,true] as value}
        <button aria-pressed={resolved === value} onclick={() => resolved = value}>
          {value ? 'Resolved' : 'Open'} · {items.filter(f => f.resolved === value).length}
        </button>
      {/each}
    </Segmented>
  </div>
  {#if error && !ws.route.flag}<p class="alert" role="alert">{error}</p>{/if}
  {#each groups as group (group.key)}
    <div class="group" role={named ? 'group' : undefined} aria-labelledby={named ? 'group-' + group.key : undefined}>
      {#if named}
        <GroupLabel as="h2" id={'group-' + group.key} count={group.items.length} title={group.stream?.purpose || undefined}>{groupLabel(group)}</GroupLabel>
      {/if}
      {#each group.items as flag (flag.id)}
        {const feature = $derived(featureFor(flag.feature_id))}
        {const question = $derived(flag.resolved ? undefined : asked.get(flag.id))}
        <Card as="article" pad>
          <div class="row">
            {#if question}<QuestionIcon size={16} class="dim"/>{:else}<FlagIcon size={16} class={flag.resolved ? 'dim' : 'warn'}/>{/if}
            <button class="grow name" onclick={() => ws.navigate({ flag: flag.id })}>{reference(flag, 'Flag')}</button>
          </div>
          {#if question && (answering === flag.id || question.status === 'answered')}<FlagAnswer q={question} close={() => answering = ''}/>
          {:else if flag.body}<Markdown text={flag.body}/>{/if}
          <div class="row wrap small dim">
            {#if flag.priority !== 'medium'}<strong class={flag.priority}>{priorities[flag.priority]}</strong>{/if}
            <time title={timestamp(flag.updated_at,true)}>{timestamp(flag.updated_at)}</time>
            {#if flag.changed_by}<span class="truncate">{flag.changed_by}</span>{/if}
            {#if feature}<button class="link feature" onclick={() => openFeature(feature.id)}>{featureLabel(feature)}</button>{/if}
            <span class="grow"></span>
            <span class="row">
              <button class="link" onclick={() => ws.navigate({ flag: flag.id })}>Edit</button>
              {#if question?.status === 'deferred'}
                <Button size="sm" aria-expanded={answering === flag.id} onclick={() => answering = answering === flag.id ? '' : flag.id}>
                  {#if answering === flag.id}Not now{:else}<MessageReply size={14}/> Answer{/if}
                </Button>
              {/if}
              <Button size="sm" disabled={busy} onclick={() => save(flag)}>
                {#if flag.resolved}<RotateCcw size={14}/> Reopen{:else}<Check size={14}/> Resolve{/if}
              </Button>
            </span>
          </div>
        </Card>
      {/each}
    </div>
  {:else}
    <div class="empty">
      <FlagIcon size={30}/>
      <h2>{resolved ? 'No resolved flags' : 'No open flags'}</h2>
      <p>Flag a feature or project issue.</p>
    </div>
  {/each}
</div>

{#if ws.route.flag && ws.route.flag !== 'new' && !draft}
  <Dialog title="Flag unavailable" {close}>
    <p>This flag is unavailable.</p>
  </Dialog>
{:else if ws.route.flag}
  <Dialog title={draft ? 'Edit flag' : 'Raise flag'} {close}>
    <form class="fields" onsubmit={e => { e.preventDefault(); void save() }}>
      {#if draft}<h3>{reference(draft, 'Flag')}</h3>{/if}
      <Field label="Flag title"><input data-focus required maxlength="240" bind:value={title}/></Field>
      <Field label="Details"><textarea rows="5" bind:value={body} placeholder="What needs attention?"></textarea></Field>
      <div class="field">
        <span>Priority</span>
        <Segmented label="Priority">
          {#each Object.entries(priorities) as [value, label]}
            <button type="button" aria-pressed={priority === value} onclick={() => priority = value as Priority}>{label}</button>
          {/each}
        </Segmented>
      </div>
      <Field label="Linked feature">
        <Picker wrap label="Linked feature" bind:value={linked} selected={linked ? featureLabel(featureFor(linked)) : 'Project-wide'}>
          <option value="">Project-wide</option>
          {#each ws.plan.features as f}<option value={f.id}>{featureLabel(f)}</option>{/each}
        </Picker>
      </Field>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={close}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy || !title.trim()}>{draft ? 'Save changes' : 'Raise flag'}</Button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .fields { overflow-wrap: anywhere }
  .group + .group { margin-top: calc(var(--section-gap) + 6px) }
  .group :global(.group-label) { margin: 10px 0 12px }
  .name { text-align: left; justify-content: flex-start; font-weight: 580 }
  .name:hover { color: var(--accent) }
  .high { color: var(--text) }
  .low { font-weight: 500 }
  .feature { white-space: normal; text-align: left; max-width: 100%; justify-content: flex-start }
  @media (max-width: 540px) {
    .feature { flex-basis: 100%; order: -1 }
  }
</style>
