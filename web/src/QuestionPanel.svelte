<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import ChevronLeft from '@lucide/svelte/icons/chevron-left'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import FlagIcon from '@lucide/svelte/icons/flag'
  import Undo from '@lucide/svelte/icons/undo-2'
  import { Button, NavItem, RoleCode, SectionLabel, Status, Working } from './lib/ui'
  import QuestionCard from './QuestionCard.svelte'
  import QuestionWidget from './QuestionWidget.svelte'
  import { pages, plan, plural, roleName, split, submitLabel, touched, type Question } from './questions'
  import { drafts, type Questions } from './questions.svelte'
  import { workspace as ws } from './workspace.svelte'

  // What the agent of this chat asks, beside the chat. It opens when a
  // question arrives and stays until none is open; only the person folds it.
  let { questions, role, conversation, working, code, shown = $bindable(false), discuss, move, openChat }: {
    questions: Questions; role: string; conversation?: string
    /** The agent of this chat is at work. */
    working: boolean
    /** The seat's own name, such as DEV 2. */
    code?: string
    /** The panel takes room beside the chat. */
    shown?: boolean
    discuss: (q: Question) => void
    move: (text: string) => void
    openChat: (q: Question) => void
  } = $props()
  let view = $derived(split(questions.live, role, conversation))
  let hereOpen = $derived(view.here.some(q => q.status === 'open'))
  let open = $derived([...view.here, ...view.earlier].filter(q => q.status === 'open'))
  let unsent = $derived(open.filter(q => touched(drafts.all[q.id])).length)
  let going = $derived(view.here.some(q => q.status === 'answered' && !q.delivered))
  let undo = $derived(questions.undo && questions.undo.items[0]?.role === role ? questions.undo : undefined)
  // Nothing open, on its way or to take back: a moment later the panel goes.
  let done = $derived(!open.length && !going && !undo)
  let kept = $state(untrack(() => !done))
  $effect(() => {
    if (!done) { kept = true; return }
    const timer = setTimeout(() => kept = false, 1500)
    return () => clearTimeout(timer)
  })
  let out = $derived(kept && questions.out(role))
  $effect.pre(() => { shown = out })
  let sections = $derived(pages(view.here))
  let index = $state(untrack(() => Math.max(0, sections.findIndex(p => p.some(q => q.status === 'open')))))
  let at = $derived(Math.min(index, sections.length - 1))
  let section = $derived(sections[at] ?? [])
  let last = $derived(at === sections.length - 1)
  let earlier = $derived(last ? view.earlier : [])
  let next = $derived(plan(section, earlier, drafts.all))
  let label = $derived(submitLabel(next))
  let ready = $derived(next.send.length + next.defer.length > 0)
  let submits = $derived(section.some(q => q.status === 'open') || earlier.some(q => expanded[q.id] || touched(drafts.all[q.id])))
  let expanded = $state<Record<string, boolean>>({})
  let said = $state('')
  let panel: HTMLElement
  let body: HTMLElement

  const card = (id: string) => body?.querySelector<HTMLElement>(`[data-question="${id}"]`)
  function focus(q?: Question) {
    const target = q && card(q.id)
    if (!target) return
    target.querySelector<HTMLElement>('.opt, .row-open, textarea')?.focus({ preventScroll: true })
    target.scrollIntoView({ block: 'nearest' })
  }
  function onward(from: HTMLElement) {
    let el: Element | null = from
    while ((el = el.nextElementSibling)) {
      const target = el.matches('.q') && el.querySelector<HTMLElement>('.opt, .row-open')
      if (target) {
        target.focus()
        el.scrollIntoView({ block: 'nearest' })
        return
      }
    }
    panel.querySelector<HTMLElement>('.submit:not(:disabled), .next:not(:disabled), .widget')?.focus()
  }
  async function turn(to: number) {
    index = to
    await tick()
    body.scrollTop = 0
    focus(section.find(q => q.status === 'open'))
  }
  async function submit() {
    if (!ready || questions.busy || ws.stale) return
    const inside = panel.contains(document.activeElement)
    const { send, defer } = next
    if (!await questions.submit(send, defer, conversation)) return
    void ws.refresh()
    // A finished page turns to the next one with something open.
    if (!section.some(q => q.status === 'open')) {
      const open = (p: Question[]) => p.some(q => q.status === 'open')
      const to = sections.findIndex((p, i) => i > at && open(p))
      index = to >= 0 ? to : Math.max(0, sections.findIndex(open))
    }
    said = (send.length ? plural(send.length, 'answer') + ' sent. ' : '') + (defer.length ? defer.length + ' deferred. ' : '') +
      (open.length ? open.length + ' still open.' : 'Nothing is open.')
    await tick()
    if (inside) focus([...section, ...earlier].find(q => q.status === 'open'))
  }
  function fold() {
    const inside = panel.contains(document.activeElement)
    questions.fold(role)
    if (inside) void tick().then(() => document.querySelector<HTMLElement>('.dock button')?.focus())
  }
  function key(event: KeyboardEvent) {
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); fold() }
  }

  // A link to one question: its page, open, in view.
  $effect(() => {
    const goal = questions.goal
    if (!goal || !out) return
    untrack(() => {
      const page = sections.findIndex(p => p.some(q => q.id === goal))
      if (page >= 0) index = page
      else index = sections.length - 1
      expanded[goal] = true
      questions.goal = undefined
      void tick().then(() => focus(open.find(q => q.id === goal)))
    })
  })
  // Say what arrives, and what is gone, to someone who does not see it.
  let before = untrack(() => new Set(open.map(q => q.id)))
  $effect(() => {
    const ids = open.filter(q => q.conversation_id === conversation)
    const fresh = ids.filter(q => !before.has(q.id)).length
    before = new Set(open.map(q => q.id))
    if (fresh) said = roleName(role) + ' asks ' + plural(fresh, 'question') + '.'
  })
  onMount(() => {
    const leave = () => questions.flush(true)
    window.addEventListener('pagehide', leave)
    return () => window.removeEventListener('pagehide', leave)
  })
</script>

<p class="sr-only" aria-live="polite">{said}</p>
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class={['wrap', { out }]} inert={!out}>
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <aside bind:this={panel} class="panel" aria-label={`Questions from ${roleName(role)}, ${open.length} open`} onkeydown={key}>
    <div class="pane-bar top">
      <QuestionWidget open={open.length} {unsent} out onclick={fold}/>
      <h2>{#if open.length}<RoleCode live code={hereOpen && code || roleName(role)}/> {hereOpen ? 'asks' : 'asked'}{:else}Nothing open{/if}</h2>
      {#if working && hereOpen}
        <span class="agent" role="img" aria-label="Keeps working" title={roleName(role) + ' works on what does not depend on your answers'}><Working size={16}/></span>
      {/if}
    </div>
    {#if sections.length > 1}
      {const sent = $derived(view.here.filter(q => q.status !== 'open').length)}
      {const drafted = $derived(view.here.filter(q => q.status === 'open' && touched(drafts.all[q.id])).length)}
      <div class="progress" role="progressbar" aria-label="Done" aria-valuemin="0" aria-valuenow={sent} aria-valuemax={view.here.length} title={`${sent} of ${view.here.length} done`}>
        <span style:flex-grow={sent}></span><span class="drafted" style:flex-grow={drafted}></span><i style:flex-grow={view.here.length - sent - drafted}></i>
      </div>
      <div class="tabs" role="group" aria-label="Pages">
        {#each sections as p, i}
          {const left = $derived(p.filter(q => q.status === 'open'))}
          {const waiting = $derived(left.filter(q => touched(drafts.all[q.id])).length)}
          <NavItem pressed={i === at} onclick={() => turn(i)}
            aria-label={`Questions ${p[0].position} to ${p.at(-1)!.position}, ${left.length ? left.length + ' open' + (waiting ? ', ' + waiting + ' not sent' : '') : 'done'}`}>
            {p[0].position}–{p.at(-1)!.position}
            {#if !left.length}<Status state="done" size="dense" decorative/>{:else if waiting}<span class="count">{waiting}</span>{/if}
          </NavItem>
        {/each}
      </div>
    {/if}
    <div class="body" bind:this={body}>
      {#each section as q (q.id)}
        <QuestionCard {q} {discuss} {move} {openChat} openFlag={flag => ws.navigate({ tab: 'Flags', flag })} next={onward} {submit}/>
      {/each}
      {#if earlier.length || undo}
        <div class="group">
          <SectionLabel as="h3">From earlier chats</SectionLabel>
          {#if earlier.length}<span class="mono dim">{earlier.length}</span>{/if}
          {#if earlier.length > 1}<button type="button" class="link small" disabled={questions.busy} onclick={() => questions.deferAll(earlier)}>Defer all</button>{/if}
        </div>
        {#if undo}
          <div class="gone small" role="status"><FlagIcon size={14}/><span>{undo.items.length} deferred</span>
            <button type="button" class="link" onclick={() => questions.takeBack()}><Undo size={13}/> Undo</button></div>
        {/if}
        {#each earlier as q (q.id)}
          <QuestionCard {q} earlier bind:expanded={() => !!expanded[q.id], open => expanded[q.id] = open} {discuss} {move} {openChat}
            openFlag={flag => ws.navigate({ tab: 'Flags', flag })} next={onward} {submit}/>
        {/each}
      {/if}
    </div>
    {#if questions.error}<p class="alert" role="alert">{questions.error}</p>{/if}
    {#if submits || sections.length > 1}
      <div class="foot">
        {#if sections.length > 1}
          <Button round variant="quiet" aria-label="Previous page" disabled={!at} onclick={() => turn(at - 1)}><ChevronLeft size={16}/></Button>
          <Button class="next" disabled={last} onclick={() => turn(at + 1)}>Next <ChevronRight size={15}/></Button>
        {/if}
        {#if submits}
          <Button variant="primary" class="submit" disabled={!ready || questions.busy || ws.stale} onclick={submit}
            title="Submit (Ctrl + Enter)" aria-label={label.name}>{questions.busy ? 'Sending…' : label.text}</Button>
        {/if}
      </div>
    {/if}
  </aside>
</div>

<style>
  /* The right-hand column of the chat. It pushes the chat and never covers it. */
  .wrap { --q-width: clamp(340px, 24.5vw, 470px); flex: none; position: relative; width: 0; overflow: hidden; visibility: hidden; transition: width var(--slide-close), visibility 0s linear var(--slide-close-time) }
  .wrap.out { width: var(--q-width); visibility: visible; transition: width var(--slide-open), visibility 0s }
  .panel { position: absolute; inset: 0 auto 0 0; width: var(--q-width); display: flex; flex-direction: column; background: var(--bg); border-left: 1px solid var(--line) }
  .top { gap: 10px; padding-inline: 9px 16px }
  h2 { display: flex; align-items: baseline; gap: 7px; font-size: 15px; font-weight: 600; letter-spacing: -.01em; white-space: nowrap }
  .agent { margin-left: auto; display: inline-flex }
  .progress { flex: none; display: flex; height: 2px; background: var(--line); margin-top: -1px; position: relative; z-index: 1 }
  .progress span { background: var(--sunset); transition: flex-grow .5s var(--ease-out) }
  .progress .drafted { opacity: .34 }
  .tabs { flex: none; display: flex; gap: 20px; height: 38px; padding: 0 18px; border-bottom: 1px solid var(--line) }
  .tabs :global(.nav-item) { letter-spacing: .06em; font: 500 12px/1 var(--mono) }
  .count { min-width: 16px; height: 16px; padding: 0 4px; border-radius: 999px; background: var(--blue-wash); color: var(--blue-text); font: 600 10px/16px var(--mono); letter-spacing: 0; text-align: center }
  .body { flex: 1; min-height: 0; overflow-y: auto; overscroll-behavior: contain }
  .group { display: flex; align-items: center; gap: 8px; padding: 18px 18px 8px; min-height: 46px }
  .group .mono { font-size: 11px }
  .group::after { content: ""; flex: 1; height: 1px; background: var(--line) }
  .group .link { color: var(--dim) }
  .gone { display: flex; align-items: center; gap: 10px; padding: 8px 18px; min-height: 45px; color: var(--dim); border-bottom: 1px solid var(--line) }
  .alert { margin: 0 18px 10px }
  .foot { flex: none; display: flex; align-items: center; gap: 8px; padding: 10px 18px max(14px, env(safe-area-inset-bottom)); border-top: 1px solid var(--line); background: var(--bg) }
  .foot :global(.submit) { margin-left: auto; min-width: 104px }
  @media (max-width: 860px) {
    /* A phone: the panel fills the chat's place, coming up from below. */
    .wrap, .wrap.out { position: absolute; inset: 0; z-index: 20; width: auto }
    .wrap { transform: translateY(100%); transition: transform var(--slide-close), visibility 0s linear var(--slide-close-time) }
    .wrap.out { transform: none; transition: transform var(--slide-open), visibility 0s }
    .panel { width: 100%; border-left: 0 }
    .top { min-height: 52px; padding-inline: 8px 14px }
    .foot :global(.btn) { min-height: 44px }
    .foot :global(.btn.round) { width: 44px }
    .foot :global(.submit) { min-width: 128px }
  }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap }
  @media (prefers-reduced-motion: reduce) { .wrap, .wrap.out { transition: none } }
</style>
