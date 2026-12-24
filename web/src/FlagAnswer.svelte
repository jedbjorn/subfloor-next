<script lang="ts">
  import { Button, Status } from './lib/ui'
  import QuestionNote from './QuestionNote.svelte'
  import QuestionOptions from './QuestionOptions.svelte'
  import { answered, answerWords, roleName, type Question } from './questions'
  import { drafts, projectQuestions } from './questions.svelte'
  import { workspace as ws } from './workspace.svelte'

  // A question that was put off, answered from its flag. The answer goes to
  // the agent that asked and resolves the flag.
  let { q, close }: { q: Question; close: () => void } = $props()
  let draft = $derived(drafts.all[q.id])
  let role = $derived(roleName(q.role))
  async function send() {
    if (await projectQuestions.submit([q], [])) {
      close()
      void ws.refresh()
    }
  }
</script>

{#if q.status === 'answered'}
  <p class="sent"><Status state="waiting" label={'On its way to ' + role} size="dense"/>{[answerWords(q), q.comment].filter(Boolean).join(' · ')}</p>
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
  .sent { display: flex; align-items: center; gap: 8px; color: var(--soft); font-size: 13px; font-weight: 520 }
</style>
