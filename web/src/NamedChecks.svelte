<script module lang="ts">
  import type { NamedCheck } from './environments'

  export function checkIssue(check: NamedCheck, index: number, checks: NamedCheck[]) {
    const name = check.label.replace(/^ +| +$/g, '')
    if (!name) return 'Enter a name.'
    if ([...name].length > 40) return 'Use up to 40 characters for the name.'
    if (!/^[\p{Alphabetic}\p{N}][\p{Alphabetic}\p{N} ._+()/-]*$/u.test(name))
      return 'Start with a letter or digit. Use letters, digits, spaces or . _ + - ( ) /'
    if (['verification', 'live drive'].includes(name.toLowerCase())) return 'This name is reserved.'
    if (checks.slice(0, index).some(c => c.label.trim().toLowerCase() === name.toLowerCase()))
      return 'Choose a different name for each check.'
    if (!check.script.trim()) return 'Enter a script or remove this check.'
    if (new TextEncoder().encode(check.script).length > 8192) return 'Use up to 8,192 bytes per script.'
    if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(check.script))
      return 'Only tabs and line breaks are allowed as control characters.'
    return ''
  }
</script>

<script lang="ts">
  import { tick } from 'svelte'
  import ArrowDown from '@lucide/svelte/icons/arrow-down'
  import ArrowUp from '@lucide/svelte/icons/arrow-up'
  import Plus from '@lucide/svelte/icons/plus'
  import Trash2 from '@lucide/svelte/icons/trash-2'
  import CheckSequence from './CheckSequence.svelte'
  import HelpLink from './HelpLink.svelte'

  let { checks = $bindable(), windows, needsUpdate }: { checks: NamedCheck[]; windows: boolean; needsUpdate: boolean } = $props()
  let rows: HTMLDivElement
  let add: HTMLButtonElement
  async function focusName(index: number) {
    await tick()
    const field = rows.querySelectorAll('input')[index] ?? add
    field.focus()
  }
  function move(from: number, to: number) {
    const [item] = checks.splice(from, 1)
    checks.splice(to, 0, item)
    void focusName(to)
  }
</script>

<details>
  <summary>
    Additional checks <span class="dim">· Advanced{checks.length ? ' · ' + checks.length + ' of 4' : ''}</span>
    <CheckSequence labels={checks.map((c, i) => c.label.trim() || 'Check ' + (i + 1))}/>
  </summary>
  <div class="rows" bind:this={rows}>
    <p class="dim small">Up to four {windows ? 'PowerShell' : 'shell'} checks on the same candidate. Keep secrets out.
      <HelpLink page="admin" section="run-several-checks-on-one-candidate"/></p>
    {#if needsUpdate}<p class="warn small">Update the paired runner to add checks.</p>{/if}
    {#each checks as check, i (check)}
      {const issue = $derived(checkIssue(check, i, checks))}
      <div class="item">
        <div class="row">
          <input class="grow" aria-label={'Check ' + (i + 1) + ' name'} placeholder="Name, e.g. Lint"
            autocomplete="off" bind:value={check.label}/>
          <button type="button" class="icon" title="Move up" aria-label={'Move check ' + (i + 1) + ' up'}
            disabled={!i} onclick={() => move(i, i - 1)}><ArrowUp size={16}/></button>
          <button type="button" class="icon" title="Move down" aria-label={'Move check ' + (i + 1) + ' down'}
            disabled={i === checks.length - 1} onclick={() => move(i, i + 1)}><ArrowDown size={16}/></button>
          <button type="button" class="icon remove" title="Remove" aria-label={'Remove check ' + (i + 1)}
            onclick={() => { checks.splice(i, 1); void focusName(i) }}><Trash2 size={16}/></button>
        </div>
        <textarea class="mono" rows="2" aria-label={'Check ' + (i + 1) + ' script'}
          autocapitalize="off" autocomplete="off" spellcheck="false" bind:value={check.script}
          placeholder={windows ? 'dotnet format --verify-no-changes' : 'npm run lint'}></textarea>
        {#if issue}<small class="warn">{issue}</small>{/if}
      </div>
    {/each}
    <button type="button" class="btn" bind:this={add} disabled={checks.length >= 4}
      onclick={() => { checks.push({ label: '', script: '' }); void focusName(checks.length - 1) }}>
      <Plus size={14}/> Add check
    </button>
  </div>
</details>

<style>
  details { padding-block: 10px; border-block: 1px solid var(--line) }
  summary { cursor: pointer; font-size: 13px; font-weight: 500; color: var(--accent) }
  summary .dim { font-size: 12px; font-weight: 400 }
  .rows, .item { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px; margin-top: 8px }
  .row { gap: 4px }
  .item { gap: 6px; margin-block: 4px }
  textarea { min-height: 3em }
  .remove:hover { color: var(--red) }
  .btn { justify-self: start }
  @media (max-width: 600px) {
    .icon { width: 36px; height: 36px }
  }
</style>
