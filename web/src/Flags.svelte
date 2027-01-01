<script lang="ts">
  import { untrack } from 'svelte'
  import FlagIcon from '@lucide/svelte/icons/flag'
  import { featureLabel, reference, streamLabel } from './references'
  import FlagRow from './FlagRow.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { featureFor, flagStream, scopeIds, streamTree } from './planView'
  import { message } from './api'
  import { nextUp, priorities, type Flag, type Next, type Priority } from './planning'
  import MessageReply from '@lucide/svelte/icons/message-square-reply'
  import FlagAnswer from './FlagAnswer.svelte'
  import { projectQuestions } from './questions.svelte'
  import { listOf, type Question } from './questions'
  import { compact } from './viewport.svelte'
  import { groupByStream, groupLabel, labelled } from './streamGroups'
  import { merged, mergedBody } from './lastSave'
  import { Button, Dialog, Empty, Field, GroupLabel, Picker, Segmented, Tabs } from './lib/ui'

  let { items, searching = false }: { items: Flag[]; searching?: boolean } = $props()
  type Tab = Next | 'resolved'
  const tabs: Record<Tab, string> = { you: 'For you', agent: 'For agents', outside: 'Outside', resolved: 'Resolved' }
  const empty: Record<Tab, string> = {
    you: 'Nothing waits for you', agent: 'Nothing waits for an agent', outside: 'Nothing waits outside', resolved: 'No resolved flags',
  }
  // An answered question stays where it was for a moment and says that it went.
  let sent = $state.raw<{ q: Question; tab: Tab }>()
  const tabOf = (flag: Flag): Tab => flag.id === sent?.q.flag?.id ? sent!.tab : flag.resolved ? 'resolved' : flag.next_up
  let flagId = $derived(ws.route.flag)
  let tab = $state<Tab>('you')
  let title = $state('')
  let body = $state('')
  let linked = $state('')
  let stream = $state('')
  let next = $state<Next>('agent')
  let priority = $state<Priority>('medium')
  const rank = Object.keys(priorities)
  let busy = $state(false)
  let error = $state('')
  let draft = $state.raw<Flag>()
  let opened: ReturnType<typeof fields> | undefined
  let lists = $derived.by(() => {
    const lists: Record<Tab, Flag[]> = { you: [], agent: [], outside: [], resolved: [] }
    for (const flag of items) lists[tabOf(flag)].push(flag)
    return lists
  })
  // A search looks everywhere: without a match here, the first list with one shows.
  let shown = $derived(searching && !lists[tab].length ? (Object.keys(tabs) as Tab[]).find(t => lists[t].length) ?? tab : tab)
  // Inside a stream the most urgent, then the newest, is first. Questions asked together keep their order.
  let together = $derived.by(() => {
    const last = new Map<string, number>()
    for (const q of asked.values()) last.set(listOf(q), Math.max(last.get(listOf(q)) ?? 0, q.flag!.number))
    return new Map([...asked].map(([flag, q]) => [flag, { last: last.get(listOf(q))!, position: q.position }]))
  })
  let groups = $derived(groupByStream(
    [...lists[shown]].sort((a, b) => rank.indexOf(a.priority) - rank.indexOf(b.priority) ||
      (together.get(b.id)?.last ?? b.number) - (together.get(a.id)?.last ?? a.number) ||
      (together.get(a.id)?.position ?? 0) - (together.get(b.id)?.position ?? 0)),
    ws.plan.streams, flagStream))
  let named = $derived(labelled(groups, ws.route.stream))
  // A feature brings its stream. Without one the flag has its own.
  let inherited = $derived(featureFor(linked)?.stream_id)
  let own = $derived(ws.plan.streams.find(s => s.id === stream))
  // A question that was put off: answered here, in place.
  let answering = $state('')
  let asked = $derived(new Map(projectQuestions.items.filter(q => q.flag && (q.status === 'deferred' || q.id === sent?.q.id || q.flag.id === answering)).map(q => [q.flag!.id, q])))
  $effect(() => {
    if (!sent) return
    const timer = setTimeout(() => sent = undefined, 6000)
    return () => clearTimeout(timer)
  })
  const close = () => ws.navigate({ flag: undefined, feature: undefined })
  $effect(() => {
    const id = flagId
    untrack(() => {
      draft = ws.plan.flags.find(f => f.id === id)
      opened = draft && fields(draft)
      title = draft?.title ?? ''
      body = draft?.body ?? ''
      priority = draft?.priority ?? 'medium'
      next = draft?.next_up ?? 'agent'
      linked = draft?.feature_id ?? ws.route.feature ?? ''
      const { streams } = ws.plan
      const here = streams.length === 1 ? streams[0] : streams.find(s => s.id === ws.route.stream)
      stream = (draft ? flagStream(draft) : here?.id) ?? ''
      if (draft) tab = tabOf(draft)
      error = ''
    })
  })
  /** A flag as the form shows it: in the stream of its card, which is not the flag's own. */
  function fields(flag: Flag) {
    const { title, body, priority, next_up, feature_id } = flag
    return { title, body, priority, next_up, feature_id, stream_id: flagStream(flag) ?? null }
  }
  const written = () => ({ title: title.trim(), body, priority, next_up: next, feature_id: linked || null, stream_id: stream || null })
  /** What is saved now, with what the person changed in the form. */
  function edited(live: Flag) {
    const save = merged(opened!, written(), fields(live))
    save.body = mergedBody(opened!.body, body, live.body)
    tab = live.resolved ? 'resolved' : save.next_up
    return { ...save, resolved: live.resolved, stream_id: featureFor(save.feature_id)?.stream_id ? undefined : save.stream_id }
  }
  async function save(flag?: Flag) {
    if (busy) return
    busy = true
    error = ''
    try {
      if (flag) await ws.editPlan('flags', flag.id, ({ title, body, feature_id }) => ({ title, body, feature_id, resolved: !flag.resolved }))
      else if (draft) await ws.editPlan('flags', draft.id, edited)
      else {
        await ws.savePlan('flags', { ...written(), ...inherited && { stream_id: undefined }, resolved: false })
        tab = next
      }
      if (!flag) {
        close()
        const scope = scopeIds(ws.route.stream)
        if (scope && !scope.has((inherited ?? stream) || null)) ws.navigate({ stream: undefined })
      }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="page-body">
  <div class="page-tools">
    <Tabs label="Flags" class="flag-tabs" value={shown} onchange={value => tab = value}
      items={(Object.keys(tabs) as Tab[]).map(value => ({ value, label: tabs[value] + (compact.current && value === 'resolved' ? '' : ' · ' + lists[value].length) }))}/>
  </div>
  <div class="page-content">
    {#if error && !ws.route.flag}<p class="alert" role="alert">{error}</p>{/if}
    {#each groups as group (group.key)}
      <div class="group" role={named ? 'group' : undefined} aria-labelledby={named ? 'group-' + group.key : undefined}>
        {#if named}
          <GroupLabel as="h2" id={'group-' + group.key} count={group.items.length} title={group.stream?.purpose || undefined}>{groupLabel(group)}</GroupLabel>
        {/if}
        {#each group.items as flag (flag.id)}
          {const question = $derived(sent?.q.flag?.id === flag.id ? sent.q : flag.resolved ? undefined : asked.get(flag.id))}
          {const here = $derived(answering === flag.id)}
          <FlagRow {flag} {busy} asked={question} toggle={() => void save(flag)}
            children={question && (here || question.status === 'answered') ? reply : undefined}
            actions={question?.status === 'deferred' ? offer : undefined}/>
          {#snippet reply()}{#if question}<FlagAnswer q={question} sent={q => { answering = ''; sent = { q, tab: shown } }}/>{/if}{/snippet}
          {#snippet offer()}
            <Button size="sm" aria-expanded={here} onclick={() => answering = here ? '' : flag.id}>
              {#if here}Not now{:else}<MessageReply size={14}/> Answer{/if}
            </Button>
          {/snippet}
        {/each}
      </div>
    {:else}
      <Empty>
        <FlagIcon size={30}/>
        <h2>{searching ? 'No matching flags' : empty[shown]}</h2>
      </Empty>
    {/each}
  </div>
</div>

{#if ws.route.flag && ws.route.flag !== 'new' && !draft}
  <Dialog title="Flag unavailable" {close}>
    <p>This flag is unavailable.</p>
  </Dialog>
{:else if ws.route.flag}
  <Dialog title={draft ? 'Edit flag' : 'Raise flag'} {close}>
    <form class="fields" onsubmit={e => { e.preventDefault(); void save() }}>
      {#if draft}<h3>{reference(draft, 'Flag')}</h3>{/if}
      <Field label="Flag title"><input data-focus required maxlength="240" bind:value={title} placeholder="What goes wrong?"/></Field>
      <Field label="Details"><textarea rows="5" bind:value={body}></textarea></Field>
      <div class="field">
        <span>Who is next</span>
        <Segmented label="Who is next" bind:value={next}
          options={(Object.keys(nextUp) as Next[]).map(value => ({ value, label: nextUp[value] }))}/>
      </div>
      <div class="field">
        <span>Priority</span>
        <Segmented label="Priority" bind:value={priority}
          options={(Object.keys(priorities) as Priority[]).map(value => ({ value, label: priorities[value] }))}/>
      </div>
      <Field label="Linked feature">
        <Picker wrap label="Linked feature" bind:value={linked} selected={linked ? featureLabel(featureFor(linked)) : 'None'}>
          <option value="">None</option>
          {#each ws.plan.features as f}<option value={f.id}>{featureLabel(f)}</option>{/each}
        </Picker>
      </Field>
      {#if !inherited && ws.plan.streams.length}
        <Field label="Stream">
          <Picker wrap label="Stream" bind:value={stream} selected={own ? streamLabel(own) : 'Unassigned'}>
            <option value="">Unassigned</option>
            {#each streamTree() as entry}<option value={entry.stream.id}>{'↳ '.repeat(entry.level)}{streamLabel(entry.stream)}</option>{/each}
          </Picker>
        </Field>
      {/if}
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={close}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy || !title.trim()}>{draft ? 'Save changes' : 'Raise flag'}</Button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  /* One row on a phone: the four fit, and long counts scroll sideways. */
  @media (max-width: 600px) {
    .page-tools :global(.flag-tabs.tabs) { flex-wrap: nowrap; gap: 0 14px; overflow: auto hidden; scrollbar-width: none }
    .page-tools :global(.flag-tabs .nav-item) { letter-spacing: .06em }
    .page-tools :global(.flag-tabs .nav-item[aria-pressed=true]::after) { bottom: 0 }
  }
  .group + .group { margin-top: calc(var(--section-gap) + 6px) }
  .group :global(.group-label) { margin: 10px 0 12px }
</style>
