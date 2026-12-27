<script lang="ts">
  import Check from '@lucide/svelte/icons/check'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import CornerDownLeft from '@lucide/svelte/icons/corner-down-left'
  import FlagIcon from '@lucide/svelte/icons/flag'
  import { timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { correction, Status } from './lib/ui'
  import QuestionNote from './QuestionNote.svelte'
  import QuestionOptions from './QuestionOptions.svelte'
  import { answerWords, roleName, type Question } from './questions'
  import { drafts } from './questions.svelte'

  // One question in the panel: open with its choices, or one quiet line once
  // it is sent, put off or withdrawn. One from an earlier chat rests as its
  // text and opens in place.
  let { q, earlier = false, expanded = $bindable(true), discuss, move, openChat, openFlag, next, submit }: {
    q: Question; earlier?: boolean; expanded?: boolean
    discuss: (q: Question) => void
    /** Puts a comment on a withdrawn question into the message box. */
    move: (text: string) => void
    openChat: (q: Question) => void
    openFlag: (id: string) => void
    next: (from: HTMLElement) => void
    submit: () => void
  } = $props()
  let draft = $derived(drafts.all[q.id])
  let role = $derived(roleName(q.role))
  let lane = $derived(earlier && ws.data?.conversations.find(t => t.id === q.conversation_id && t.role === q.role)?.lane)
  let name = $derived(earlier ? q.topic || 'question' : 'question ' + q.position)
  let card = $state<HTMLElement>()
  let asked = $derived(new Date(q.created_ms).toISOString())

  function choose(index: number) {
    drafts.set(q, { choice: draft?.choice === index ? undefined : index, way: undefined })
  }
  // Either can be taken back, or swapped for a choice, until Submit.
  function set(way: 'agent' | 'defer') {
    drafts.set(q, { way: draft?.way === way ? undefined : way, choice: undefined })
  }
  const options = () => [...card?.querySelectorAll<HTMLElement>('.opt') ?? []]

  function key(event: KeyboardEvent) {
    if (q.status !== 'open') return
    const target = event.target as HTMLElement
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault()
      submit()
    } else if (target.matches('textarea')) {
      // Enter moves on; Shift + Enter is a new line.
      if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
        event.preventDefault()
        next(card!)
      }
    } else if (/^[1-4]$/.test(event.key) && !event.altKey && !event.ctrlKey && !event.metaKey && options()[+event.key - 1]) {
      event.preventDefault()
      choose(+event.key - 1)
      options()[+event.key - 1].focus()
    }
  }
  function optionKey(event: KeyboardEvent, i: number) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      options()[Math.max(0, Math.min(q.options.length - 1, i + (event.key === 'ArrowDown' ? 1 : -1)))].focus()
    } else if (event.key === 'Enter' && !event.ctrlKey && !event.metaKey) {
      event.preventDefault()
      if (draft?.choice !== i) choose(i)
      next(card!)
    }
  }
</script>

{#snippet flagLink()}
  {#if q.flag}{const flag = $derived(q.flag)}<button type="button" class="flag-link" onclick={() => openFlag(flag.id)}>Flag #{flag.number}</button>{/if}
{/snippet}

{#if q.status === 'open'}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <section bind:this={card} class={['q', draft?.way && 'by-' + draft.way, { rest: earlier && !expanded }]} data-question={q.id}
    aria-label={earlier ? `${q.topic || 'Question'}, from ${q.chat ?? 'a deleted chat'}` : `Question ${q.position}${q.topic ? ', ' + q.topic : ''}`}
    onkeydown={key} {@attach correction(q.was)}>
    <div class="head">
      {#if earlier}
        {#if q.conversation_id}<button type="button" class="chat" title="Open this chat" onclick={() => openChat(q)}>{lane ? role + ' ' + lane + ' · ' : ''}{q.chat}</button>
        {:else}<span class="chat">Deleted chat</span>{/if}
        <time datetime={asked} title={timestamp(asked, true)}>{timestamp(asked)}</time>
      {:else}
        <span class="mono n">{q.position}</span><span class="eyebrow">{q.topic}</span>
        {#if q.was}<Status state="returned" label={'Changed by ' + role} size="dense"/>{/if}
      {/if}
      {#if q.missed}<span class="late" title={role + ' went on without it. Your answer corrects that.'}>{role} went on</span>{/if}
    </div>
    {#if earlier}
      <button type="button" class="row-open" aria-expanded={expanded} onclick={() => expanded = !expanded}>
        <span class="text">{q.question}</span><ChevronDown size={16}/>
      </button>
    {:else}<p class="text">{q.question}</p>{/if}
    {#if !earlier || expanded}
      {#if q.was}<p class="was"><span>Was</span><s title={q.was}>{q.was}</s></p>{/if}
      <div class="fade">
        <QuestionOptions options={q.options} choice={draft?.choice} label={'Answers to ' + name} {role}
          agent={draft?.way === 'agent'} {choose} onkeydown={optionKey}/>
      </div>
      <QuestionNote value={draft?.comment ?? ''} label={'Comment on ' + name} change={comment => drafts.set(q, { comment })}/>
      <div class="ways">
        <button type="button" aria-pressed={draft?.way === 'agent'} onclick={() => set('agent')}
          title={role + ' takes the choice it recommends, and says so at the end'}>{#if draft?.way === 'agent'}<Check size={13}/>{/if}You decide</button>
        <button type="button" aria-pressed={draft?.way === 'defer'} onclick={() => set('defer')}
          title={q.role === 'OPS' ? role + ' goes on without it.' : 'Becomes a low-priority flag. ' + role + ' goes on without it.'}>{#if draft?.way === 'defer'}<FlagIcon size={13}/>{/if}Defer</button>
        <button type="button" aria-label={'Discuss ' + name + ' in the chat'} title={'Ask ' + role + ' about it in the chat'}
          onclick={() => discuss(q)}>Discuss</button>
      </div>
    {/if}
  </section>
{:else}
  <section bind:this={card} class={['q settled', q.status]} data-question={q.id}
    aria-label={`Question ${q.position}, ${q.status === 'answered' ? 'sent' : q.status}`}>
    <div class="brief"><span class="mono n">{q.position}</span><span class="text" title={q.question}>{q.question}</span></div>
    {#if q.status === 'answered'}
      {#if q.delivered}<Status state="done" label={role + ' has it'} size="dense"/>
      {:else}<Status state="waiting" label={'On its way to ' + role} size="dense"/>{/if}
      <p class="answer">{answerWords(q)}{' '}{#if q.comment}<q>{q.comment}</q>{/if}</p>
    {:else if q.status === 'deferred'}
      <FlagIcon size={14} class="faint"/>
      <p class="answer dim">Deferred{#if q.flag}{' · '}{@render flagLink()}{/if}</p>
    {:else}
      <span></span>
      <p class="answer dim">Withdrawn by {role}. {q.reason ?? ''}</p>
      {#if draft?.comment.trim()}
        {const words = $derived(draft.comment.trim())}
        <button type="button" class="link small" onclick={() => { move(words); drafts.drop([q.id]) }}><CornerDownLeft size={13}/> Move your note to the chat</button>
      {/if}
    {/if}
  </section>
{/if}

<style>
  .q { padding: 14px 18px 16px; border-bottom: 1px solid var(--line); display: grid; grid-template-columns: minmax(0,1fr); scroll-margin-block: 12px }
  .head { display: flex; align-items: center; gap: 9px; min-height: 26px; min-width: 0 }
  .n { font-size: 12px; color: var(--dim) }
  .eyebrow { font-size: 10.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; line-height: 1.3 }
  .chat { color: var(--dim); font-size: 12px; font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; display: block }
  button.chat:hover { color: var(--blue-text); text-decoration: underline }
  time, .late { font-size: 12px; color: var(--dim); white-space: nowrap; flex: none }
  .late { margin-left: auto }
  .text { font-size: 14px; line-height: 1.45; font-weight: 560; letter-spacing: -.005em; color: var(--ink); overflow-wrap: anywhere; white-space: normal; text-wrap: pretty }
  .head + .text { margin-top: 2px }
  .was { font-size: 12px; color: var(--dim); margin-top: 8px; display: flex; gap: 6px }
  .was s { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0 }
  .fade { margin-top: 10px }
  .by-defer :is(.fade, .text) { opacity: .5 }
  .ways { display: flex; flex-wrap: wrap; gap: 2px; margin: 7px 0 -7px -8px }
  .ways button { gap: 5px; height: 28px; padding: 0 8px; border-radius: 7px; font-size: 12.5px; font-weight: 500; color: var(--dim) }
  .ways button:hover { color: var(--ink); background: var(--hover) }
  .ways button[aria-pressed=true] { color: var(--ink); font-weight: 600; background: var(--well); box-shadow: inset 0 0 0 1px var(--line-2) }
  /* From an earlier chat: its text alone until it is opened. */
  .row-open { display: grid; grid-template-columns: minmax(0,1fr) 16px; gap: 10px; align-items: start; justify-content: stretch; text-align: left; width: 100% }
  .row-open :global(.lucide) { margin-top: 3px; color: var(--faint); transition: transform .2s var(--ease-out) }
  .row-open[aria-expanded=true] :global(.lucide) { transform: rotate(180deg) }
  .rest { padding-block: 9px 13px }
  .rest .text { font-weight: 480; color: var(--soft); display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden }
  .rest .row-open:hover .text { color: var(--ink) }
  /* Sent, put off or withdrawn: one quiet row. */
  .settled { padding-block: 11px; grid-template-columns: minmax(0,1fr) 18px; column-gap: 10px; align-items: center; animation: sf-fade .3s linear }
  .settled > :not(:nth-child(2)) { grid-column: 1 }
  .settled > :nth-child(2) { justify-self: center }
  .brief { display: flex; align-items: baseline; gap: 9px; min-width: 0 }
  .brief .text { font-size: 13px; font-weight: 420; color: var(--dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0 }
  .withdrawn .brief .text { text-decoration: line-through; text-decoration-color: var(--line-2) }
  .answer { font-size: 13px; font-weight: 520; color: var(--soft); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden }
  .answer q { font-weight: 420; color: var(--dim); quotes: "“" "”" }
  .answer.dim { font-weight: 420; color: var(--dim) }
  .settled .link { justify-self: start; min-height: 26px }
  .flag-link { display: inline; font-size: inherit; color: var(--soft); font-weight: 520 }
  .flag-link:hover { color: var(--blue-text); text-decoration: underline; text-underline-offset: 3px }
  @media (max-width: 860px) {
    .ways button { height: 36px; padding: 0 10px }
    .ways { margin-left: -10px }
  }
</style>
