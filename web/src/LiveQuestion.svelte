<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ApiError, message, type LiveQuestion, type QuestionAnswer, type Run } from './api'
  import { unitLabel, workLabel } from './delivery'
  import { draftScope, workspace as ws } from './workspace.svelte'
  import { now } from './clock.svelte'
  import HelpLink from './HelpLink.svelte'
  import QuestionTime from './QuestionTime.svelte'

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
  const bytes = new TextEncoder()
  let seconds = $derived(Math.ceil((batch.expires_ms - now()) / 1000))
  let locked = $derived(ws.stale || seconds <= 0 || draft.busy || draft.submitted)
  let sizes = $derived(draft.answers.map(a => bytes.encode(a.text.trim()).length))
  let tooLong = $derived(sizes.reduce((a, b) => a + b, 0) > 16384)
  let counts = $derived(draft.answers.map(a => a.choices.length + Number(!!a.text.trim())))
  let ready = $derived(!tooLong && batch.fields.every((f, i) =>
    counts[i] >= f.min && counts[i] <= f.max && sizes[i] <= 4096))

  function change(index: number, answer: QuestionAnswer) {
    draft.answers[index] = answer
    draft.error = ''
    draft.retry = undefined
  }

  async function submit(skip: boolean) {
    if (locked || (!skip && !ready) || ws.question?.id !== batch.id || batch.expires_ms <= now()) return
    if (draft.retry?.skip !== skip) draft.retry = { id: crypto.randomUUID(), skip }
    const id = draft.retry.id
    const body = skip ? { id, skip } : { id, answers: draft.answers.map(a => ({ choices: a.choices, text: a.text.trim() })) }
    draft.busy = true
    draft.error = ''
    try {
      await api('/runs/' + batch.run_id + '/questions/' + batch.id, body, AbortSignal.timeout(15000))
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

<section class="live-question" aria-label="Live question">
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
          <span class="row eyebrow">
            {#if batch.fields.length > 1}{i + 1} of {batch.fields.length}{field.header ? ' · ' : ''}{/if}{field.header}
          </span>
        {/if}
        {field.question}
        {#if field.multiple}
          <span class={['hint small', { warn: counts[i] > field.max }]}>
            Choose {field.min}{field.max !== field.min ? '–' + field.max : ''} · {counts[i]} selected
          </span>
        {/if}
      </legend>
      {#if options.length}
        <div class="options">
          {#each options as option, j}
            {const selected = $derived(answer.choices.includes(j))}
            <label class={{ selected }}>
              <input type={field.multiple ? 'checkbox' : 'radio'} name={batch.id + '-' + i}
                checked={selected} onchange={event => change(i, field.multiple
                  ? { ...answer, choices: event.currentTarget.checked ? [...answer.choices, j] : answer.choices.filter(x => x !== j) }
                  : { choices: [j], text: '' })}/>
              <span>{option.label}{#if option.description}<small>{option.description}</small>{/if}</span>
            </label>
          {/each}
        </div>
      {/if}
      {#if field.custom}
        {const label = $derived(!options.length ? 'Your answer' : field.multiple ? 'Add your own answer' : 'Or type your own answer')}
        <input type="text" autocomplete="off" placeholder={label} aria-label={label} value={answer.text}
          aria-invalid={sizes[i] > 4096}
          oninput={event => change(i, { choices: field.multiple ? answer.choices : [], text: event.currentTarget.value })}/>
        {#if sizes[i] > 4096}<p class="bad small" role="alert">Shorten this answer to 4 KiB or less.</p>{/if}
      {/if}
    </fieldset>
  {/each}
  <footer>
    <div class="row small dim">
      <span class="grow">No approvals or secrets here.</span>
      <HelpLink page="delivery" section="answer-a-live-question"/>
    </div>
    {#if draft.error || tooLong}
      <p class="small bad" role="alert">{draft.error || 'Shorten your answers to 16 KiB total.'}</p>
    {/if}
    <div class="row actions">
      <div class="grow">
        {#if draft.submitted || draft.busy}
          <span class="small" role="status">{draft.submitted ? 'Submitted' : 'Sending…'}</span>
        {:else}
          <QuestionTime {seconds}/>
        {/if}
      </div>
      <button class="btn" disabled={locked} onclick={() => submit(true)}>{batch.fields.length > 1 ? 'Skip all' : 'Skip'}</button>
      <button class="btn primary" disabled={locked || !ready} onclick={() => submit(false)}>Answer</button>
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
  .eyebrow { color: var(--accent); margin-bottom: 4px }
  .hint, small { display: block; font-weight: 400; margin-top: 2px }
  .hint:not(.warn), small { color: var(--dim) }
  .options { display: grid; gap: 8px; margin-top: 8px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 248px), 1fr)) }
  label {
    display: flex; align-items: center; gap: 10px; cursor: pointer;
    padding: 9px 11px; border: 1px solid var(--line); background: var(--bg);
    border-radius: 8px; min-height: 44px;
  }
  @media (hover: hover) { label:hover { background: var(--hover) } }
  label.selected { border-color: var(--blue-edge); background: var(--selection) }
  label:focus-within { outline: 2px solid var(--accent); outline-offset: 1px }
  label input { flex: none; width: 17px; height: 17px; margin: 0; padding: 0; accent-color: var(--accent); cursor: pointer }
  input { scroll-margin-block: 36px 138px }
  input[type=text] { margin-top: 8px }
  footer {
    position: sticky; bottom: 0; border-top: 1px solid var(--line);
    background: var(--panel); padding: 8px var(--pad) 12px; border-radius: 0 0 12px 12px;
    display: grid; gap: 7px;
  }
  .actions { color: var(--soft); gap: 8px }
  .btn { min-height: 36px }
  .primary { min-width: 92px }
  @media (max-width: 600px) {
    .live-question { --pad: 12px }
    label { padding-block: 6px }
    input[type=text] { font-size: 16px }
    .btn { min-height: 44px }
    .primary { min-width: 80px }
  }
</style>
