<script lang="ts">
  import QuestionWidget from './QuestionWidget.svelte'
  import { split, touched } from './questions'
  import { drafts, type Questions } from './questions.svelte'

  // The folded panel: its widget rests just above the message box's left corner.
  let { questions, role, conversation, inner = false }: {
    questions: Questions; role: string; conversation?: string
    /** The message box is a centred column. */
    inner?: boolean
  } = $props()
  let view = $derived(split(questions.live, role, conversation))
  let open = $derived([...view.here, ...view.earlier].filter(q => q.status === 'open'))
  const show = () => questions.show(role, open[0]?.id)
</script>

{#if open.length && !questions.out(role)}
  <div class={['dock', { inner }]}>
    <span><QuestionWidget open={open.length} unsent={open.filter(q => touched(drafts.all[q.id])).length} out={false} onclick={show}/></span>
  </div>
{/if}

<style>
  .dock { position: relative; height: 0; z-index: 5; flex: none; padding-inline: var(--gutter) }
  .inner { margin-inline: auto; width: min(100%, 945px) }
  span { position: absolute; bottom: 2px; animation: sf-rise .28s var(--ease-out) }
  /* It never lies on the last reply. */
  :global(:is(section, main):has(.dock) [role="log"]) { padding-bottom: 52px }
  @keyframes sf-rise { from { opacity: 0; transform: translateY(6px) } }
</style>
