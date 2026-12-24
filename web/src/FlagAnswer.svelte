<script lang="ts">
  import { Button, Status } from './lib/ui'
  import QuestionNote from './QuestionNote.svelte'
  import QuestionOptions from './QuestionOptions.svelte'
  import { answered, answerWords, roleName, type Question } from './questions'
  import { drafts, projectQuestions } from './questions.svelte'
  import { workspace as ws } from './workspace.svelte'

  // A question that was put off, answered from its flag. The answer goes to
  // the agent that asked and resolves the flag.
  let { q, sent }: { q: Question; sent: (q: Question) => void } = $props()
  let draft = $derived(drafts.all[q.id])
  let role = $derived(roleName(q.role))
  async function send() {
    // The row may let go of the question once it is answered.
    const [asked, done] = [q, sent]
    if (await projectQuestions.submit([asked], [])) {
      done(projectQuestions.items.find(item => item.id === asked.id) ?? asked)
      void ws.refresh()
    }
  }
</script>

{#if q.status === 'answered'}
  <p class="sent" role="status"><Status state="done" label={'Sent to ' + role} size="dense" written/><span>{[answerWords(q), q.comment].filter(Boolean).join(' · ')}</span></p>
{:else}
  <div class="answer">
    <QuestionOptions options={q.options} choice={draft?.choice} label="Answers" {role}
      choose={i => drafts.set(q, { choice: draft?.choice === i ? undefined : i, way: undefined })}/>
    <QuestionNote value={draft?.comment ?? ''} label="Comment" change={comment => drafts.set(q, { comment, way: undefined })}/>
    {#if projectQuestions.error}<p class="alert" role="alert">{projectQuestions.error}</p>{/if}
    <Button variant="primary" size="sm" disabled={!answered(draft) || projectQuestions.busy || ws.stale} onclick={send}>Send to {role}</Button>
  </div>
{/if}

<style>
  .answer { display: grid; grid-template-columns: minmax(0,1fr); max-width: 660px }
  .answer :global(.btn) { justify-self: start; margin-top: 10px }
  .alert { margin-top: 8px }
  .sent { display: flex; flex-wrap: wrap; align-items: center; gap: 2px 12px; font-size: 13px }
  .sent span { color: var(--soft) }
</style>
