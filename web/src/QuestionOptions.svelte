<script lang="ts">
  import type { QuestionOption } from './questions'

  // The choices of one question: a number, a label and what it means. The
  // panel and the Flags page show the same.
  let { options, choice, label, agent, role, choose, onkeydown }: {
    options: QuestionOption[]; choice?: number; label: string; role: string
    /** The person left it to the agent: it takes the one it recommended. */
    agent?: boolean
    choose: (index: number) => void
    onkeydown?: (event: KeyboardEvent, index: number) => void
  } = $props()
</script>

<div class="options" role="group" aria-label={label}>
  {#each options as option, i}
    <button type="button" class={['opt', { rec: option.recommended, agent }]} aria-pressed={choice === i}
      aria-label={`${i + 1} of ${options.length}: ${option.label}${option.recommended ? '. Recommended by ' + role : ''}${option.description ? '. ' + option.description : ''}`}
      onclick={() => choose(i)} onkeydown={event => onkeydown?.(event, i)}>
      <span class="n" aria-hidden="true">{i + 1}</span>
      <span>
        <span class="l">{option.label}{#if option.recommended}<span class="mark">{agent ? role + ' takes this' : 'Recommended'}</span>{/if}</span>
        {#if option.description}<span class="d">{option.description}</span>{/if}
      </span>
    </button>
  {/each}
</div>

<style>
  .options { display: grid; gap: 6px }
  .opt {
    display: grid; grid-template-columns: 20px minmax(0,1fr); gap: 10px; align-items: start; justify-content: stretch; width: 100%; text-align: left;
    padding: 9px 12px 9px 10px; border: 1px solid var(--line); background: var(--panel); border-radius: 10px; min-height: 40px; white-space: normal;
    transition: border-color .16s var(--ease-out), background-color .16s var(--ease-out);
  }
  @media (hover: hover) { .opt:hover { border-color: var(--line-2) } }
  .n {
    width: 20px; height: 20px; border-radius: 50%; border: 1.5px solid var(--line-2); display: grid; place-items: center;
    font: 600 10.5px/1 var(--mono); color: var(--dim);
    transition: background-color .16s var(--ease-out), border-color .16s var(--ease-out), transform .2s var(--ease-settle);
  }
  .l { display: block; font-size: 13.5px; font-weight: 520; line-height: 1.45; color: var(--ink); overflow-wrap: anywhere }
  .mark { margin-left: 7px; font-size: 11px; font-weight: 560; color: var(--dim); white-space: nowrap }
  .d { display: block; font-size: 12.5px; font-weight: 420; line-height: 1.45; color: var(--dim); margin-top: 1px; overflow-wrap: anywhere }
  .opt[aria-pressed=true] { border-color: var(--blue-edge); background: var(--selection) }
  .opt[aria-pressed=true] .n { background: var(--blue); border-color: var(--blue); color: var(--on-blue) }
  .opt:active .n { transform: scale(.9) }
  .rec.agent { border-style: dashed; border-color: var(--blue-edge) }
  .rec.agent .n { border-color: var(--blue); color: var(--blue-text) }
  .rec.agent .mark { color: var(--blue-text) }
  @media (max-width: 860px) { .opt { min-height: 46px; padding-block: 11px } }
</style>
