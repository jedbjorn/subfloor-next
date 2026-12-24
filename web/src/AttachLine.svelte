<script lang="ts">
  import Paperclip from '@lucide/svelte/icons/paperclip'
  import Folder from '@lucide/svelte/icons/folder'
  import FileText from '@lucide/svelte/icons/file-text'
  import { StatusIcon } from './lib/ui'
  import { compact } from './viewport.svelte'
  import { told, type Attachments, type Match } from './attach.svelte'

  // The quiet line of the attach part: the paperclip, and a path typed or pasted. The box around it takes drops and
  // pasted files (`dropping`).
  let { files, dropping = false, disabled = false, ontold }: {
    files: Attachments; dropping?: boolean; disabled?: boolean; ontold?: () => void
  } = $props()
  const id = $props.id()
  let picker: HTMLInputElement
  let field: HTMLInputElement
  let found = $state<Match[]>([])
  let at = $state(0)
  let request = 0
  // What the suggestions belong to: a key pressed since makes them old.
  let read = ''
  let list = $derived(files.missing ? files.missing.near ? [{ path: files.missing.near, folder: false }] : [] : found)

  $effect(() => {
    if (files.ready.length && !told.once) {
      told.once = true
      ontold?.()
    }
  })

  function quiet() {
    found = []
    at = 0
    request++
  }
  async function typed(value: string) {
    files.path = value
    files.missing = undefined
    const mine = ++request
    // A key a moment later asks again.
    await new Promise(done => setTimeout(done, 90))
    if (mine !== request) return
    const next = await files.matches(value)
    if (mine !== request) return
    read = value
    found = next.filter(m => m.path !== value)
    // What is typed is a file already: the others are one arrow key away, and Enter takes this one.
    at = next.some(m => m.path === value && !m.folder) ? -1 : 0
  }
  function take(match: Match) {
    if (match.folder) {
      field.focus()
      void typed(match.path)
      return
    }
    quiet()
    void files.take(match.path).then(() => field?.focus())
  }
  function keys(e: KeyboardEvent) {
    if (e.isComposing) return
    if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && list.length) {
      e.preventDefault()
      at = e.key === 'ArrowDown' ? (at + 1) % list.length : (at > 0 ? at : list.length) - 1
    } else if (e.key === 'Tab' && !e.shiftKey && list[at] && files.path) {
      e.preventDefault()
      const match = list[at]
      if (match.folder) void typed(match.path)
      else {
        files.path = match.path
        files.missing = undefined
        quiet()
      }
    } else if (e.key === 'Enter' && !e.ctrlKey && !e.metaKey) {
      // Never sends the message.
      e.preventDefault()
      e.stopPropagation()
      const match = files.missing || read === files.path ? list[at] : undefined
      if (match) take(match)
      else {
        quiet()
        void files.take()
      }
    } else if (e.key === 'Escape' && (list.length || files.missing || files.path)) {
      // First the list, then what was typed, then the dialog around it.
      e.preventDefault()
      e.stopPropagation()
      if (list.length || files.missing) {
        files.missing = undefined
        quiet()
      } else files.path = ''
    }
  }
</script>

<div class={['line', { bad: files.missing, dropping }]}>
  <input bind:this={picker} type="file" multiple hidden onchange={() => {
    files.add(picker.files ?? [])
    picker.value = ''
  }}>
  <button type="button" class="icon clip" aria-label="Add files" title="Add files" {disabled} onclick={() => picker.click()}><Paperclip size={17}/></button>
  <input bind:this={field} class="path" type="text" role="combobox" aria-label="Path of a file on this machine" aria-expanded={list.length > 0}
    aria-controls={id} aria-autocomplete="list" aria-activedescendant={list[at] ? id + '-' + at : undefined} aria-invalid={!!files.missing}
    placeholder={dropping ? 'Drop to add' : compact.current ? 'Paste, or type a path' : 'Drop or paste files, or type a path'}
    autocomplete="off" autocapitalize="off" spellcheck="false" {disabled} readonly={files.looking}
    value={files.path} oninput={e => void typed(e.currentTarget.value)} onkeydown={keys} onblur={quiet}>
  <div class="pop" id={id} role="listbox" aria-label="Files that match" hidden={!list.length && !files.missing}>
    {#if files.missing}
      <div class="miss" role="alert"><span class="st st--14"><StatusIcon name="x"/></span><span>Not found{files.missing.near ? '. Did you mean' : ''}</span></div>
    {/if}
    {#each list as match, n (match.path)}
      <button type="button" role="option" id="{id}-{n}" tabindex="-1" aria-selected={n === at} onpointerdown={e => e.preventDefault()} onclick={() => take(match)}>
        {#if match.folder}<Folder size={14}/>{:else}<FileText size={14}/>{/if}<span class="truncate">{match.path}</span>
      </button>
    {/each}
  </div>
  <span class="sr" role="status">{files.said}</span>
</div>

<style>
  .line { position: relative; flex: 1; min-width: 0; display: flex; align-items: center; gap: 2px }
  input[type=file] { display: none }
  .clip { flex: none }
  .path {
    flex: 1; min-width: 0; width: 100%; height: 34px; padding: 0 8px 0 4px; border: 0; border-radius: 8px; background: transparent; box-shadow: none;
    font-size: 12.5px; color: var(--ink); text-overflow: ellipsis;
  }
  .path:not(:placeholder-shown) { font-family: var(--mono); font-size: 12px; font-feature-settings: "calt" 0; padding-left: 8px }
  .path::placeholder { color: var(--faint) }
  .path:hover::placeholder { color: var(--dim) }
  .path:focus { box-shadow: none; background: var(--well); padding-left: 8px }
  .bad .path { color: var(--danger); background: color-mix(in srgb, var(--danger) 8%, transparent) }
  .dropping .path::placeholder, .dropping .clip { color: var(--blue-text) }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap }
  .miss { display: flex; align-items: center; gap: 8px; height: 28px; padding: 0 10px 0 8px; font-size: 12px; font-weight: 560; color: var(--danger) }
  .pop {
    position: absolute; left: 30px; bottom: calc(100% + 4px); z-index: 6; min-width: min(360px, calc(100% - 30px)); max-width: calc(100% - 30px); padding: 4px; border-radius: 11px;
    background: var(--raised); border: 1px solid var(--line-2); box-shadow: var(--lit), var(--lift-2); animation: rise .16s var(--ease-out);
  }
  .pop[hidden] { display: none }
  .pop button {
    display: flex; width: 100%; justify-content: flex-start; gap: 9px; height: 30px; padding: 0 10px 0 8px; border-radius: 7px;
    font: 500 12px var(--mono); font-feature-settings: "calt" 0; color: var(--soft); white-space: nowrap;
  }
  .pop button :global(.lucide) { color: var(--faint); flex: none }
  .pop button[aria-selected=true], .pop button:hover { background: var(--hover); color: var(--ink) }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) } to { opacity: 1; transform: none } }
  @media (max-width: 600px) {
    .clip { width: 44px; height: 44px }
    .path { height: 44px; font-size: 16px }
    .path:not(:placeholder-shown) { font-size: 16px }
    /* As wide as the row, not as the short field. */
    .line { position: static }
    .pop { left: 0; right: 0; min-width: 0; max-width: none }
    .pop button { height: 44px }
  }
</style>
