<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ApiError, message, type LiveQuestion, type QuestionAnswer, type Run } from './api'
  import { unitLabel, workLabel } from './delivery'
  import { draftScope, workspace as ws } from './workspace.svelte'
  import { now } from './clock.svelte'
  import QuestionTime from './QuestionTime.svelte'
  import { Button, SectionLabel } from './lib/ui'

  // A stopped command: allow it, deny it, or allow it from now on.
  let { batch, run }: { batch: LiveQuestion; run: Run } = $props()
  // The parent keys the card by the host-issued request ID. Keep the same
  // answers and retry ID through live updates and same-tab navigation.
  const draft = untrack(() => {
    if (ws.questionDraft?.id !== batch.id) {
      ws.questionDraft = {
        id: batch.id, project: ws.project!.id, scope: draftScope(ws.data!),
        answers: batch.fields.map(() => ({ choices: [], text: '' })),
      }
    }
    return ws.questionDraft
  })
  let seconds = $derived(Math.ceil((batch.expires_ms - now()) / 1000))
  let locked = $derived(ws.stale || seconds <= 0 || draft.busy || draft.submitted)
  let ready = $derived(draft.answers.every(a => a.choices.length))

  function change(index: number, answer: QuestionAnswer) {
    draft.answers[index] = answer
    draft.error = ''
    draft.retry = undefined
  }

  async function submit(skip: boolean) {
    if (locked || (!skip && !ready) || ws.question?.id !== batch.id || batch.expires_ms <= now()) return
    if (draft.retry?.skip !== skip) draft.retry = { id: crypto.randomUUID(), skip }
    const id = draft.retry.id
    const body = skip ? { id, skip } : { id, answers: draft.answers }
    draft.busy = true
    draft.error = ''
    try {
      await api('/runs/' + batch.run_id + '/held/' + batch.id, body, AbortSignal.timeout(15000))
      // Only a refreshed transcript can show that the provider was sent
      // this reply. A lost HTTP response may still yield a receipt there.
      draft.submitted = true
    } catch (e) {
      draft.error = e instanceof ApiError && e.status < 500 ? message(e) : 'No receipt yet. Retry the same reply.'
    } finally {
      draft.busy = false
      void ws.refresh()
    }
  }
</script>

<section class="live-question" aria-label="Allow a command?">
  {#if run.work_ref || batch.unit}
    <p class="context small dim">
      {workLabel(run)}{batch.unit ? ' · ' + unitLabel(batch.unit, run.delivery?.units) : ''}
    </p>
  {/if}
  {#each batch.fields as field, i}
    {const answer = $derived(draft.answers[i])}
    {const options = $derived(field.options)}
    <fieldset disabled={locked}>
      <legend>
        {#if field.header || batch.fields.length > 1}
          <SectionLabel class="row step">
            {#if batch.fields.length > 1}{i + 1} of {batch.fields.length}{field.header ? ' · ' : ''}{/if}{field.header}
          </SectionLabel>
        {/if}
        {field.question}
      </legend>
      {#if options.length}
        <div class="options">
          {#each options as option, j}
            {const selected = $derived(answer.choices.includes(j))}
            <label class={{ selected }}>
              <input type="radio" name={batch.id + '-' + i} checked={selected}
                onchange={() => change(i, { choices: [j], text: '' })}/>
              <span>{option.label}{#if option.description}<small>{option.description}</small>{/if}</span>
            </label>
          {/each}
        </div>
      {/if}
    </fieldset>
  {/each}
  <footer>
    {#if draft.error}
      <p class="small bad" role="alert">{draft.error}</p>
    {/if}
    <div class="row actions">
      <div class="grow">
        {#if draft.submitted || draft.busy}
          <span class="small" role="status">{draft.submitted ? 'Submitted' : 'Sending…'}</span>
        {:else}
          <QuestionTime {seconds}/>
        {/if}
      </div>
      <Button disabled={locked} onclick={() => submit(true)}>{batch.fields.length > 1 ? 'Skip all' : 'Skip'}</Button>
      <Button variant="primary" disabled={locked || !ready} onclick={() => submit(false)}>Answer</Button>
    </div>
  </footer>
</section>

<style>
  .live-question {
    width: min(100%, 42rem); margin-top: 12px; overflow-wrap: anywhere; scroll-margin-top: 10px;
    border-radius: 12px; border: 1px solid var(--blue-edge); background: var(--panel);
    --pad: 16px;
  }
  .context { margin: var(--pad) var(--pad) 0 }
  fieldset { border: 0; min-width: 0; padding: 0 var(--pad) var(--pad); margin: var(--pad) 0 0 }
  fieldset + fieldset { margin-top: 0 }
  legend { width: 100%; padding: 0; font-size: 15px; font-weight: 600 }
  legend :global(.step) { color: var(--accent); margin-bottom: 4px }
  small { display: block; font-weight: 400; margin-top: 2px; color: var(--dim) }
  .options { display: grid; gap: 8px; margin-top: 8px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 248px), 1fr)) }
  label {
    display: flex; align-items: center; gap: 10px; cursor: pointer;
    padding: 9px 11px; border: 1px solid var(--line); background: var(--bg);
    border-radius: 8px; min-height: 44px;
  }
  @media (hover: hover) { label:hover { background: var(--hover) } }
  label.selected { border-color: var(--blue-edge); background: var(--selection) }
  label:focus-within { outline: 2px solid var(--accent); outline-offset: 1px }
  input { scroll-margin-block: 36px 138px }
  footer {
    position: sticky; bottom: 0; border-top: 1px solid var(--line);
    background: var(--panel); padding: 8px var(--pad) 12px; border-radius: 0 0 12px 12px;
    display: grid; gap: 7px;
  }
  .actions { color: var(--soft); gap: 8px }
  /* Answering is the one thing to do here: the two actions get a larger target. */
  .actions :global(.btn) { min-height: 36px }
  .actions :global(.primary) { min-width: 92px }
  @media (max-width: 600px) {
    .live-question { --pad: 12px }
    label { padding-block: 6px }
    .actions :global(.btn) { min-height: 44px }
    .actions :global(.primary) { min-width: 80px }
  }
</style>
