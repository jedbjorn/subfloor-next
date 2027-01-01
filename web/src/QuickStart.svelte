<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import X from '@lucide/svelte/icons/x'
  import { active } from './api'
  import AttachLine from './AttachLine.svelte'
  import AttachTiles from './AttachTiles.svelte'
  import { intake, type Attachments } from './attach.svelte'
  import { readySpecs, type StarterCard } from './starters'
  import { workspace as ws } from './workspace.svelte'
  import { Button, QuickIcon, StatusIcon } from './lib/ui'
  import { followLayout } from './lib/ui/followLayout'

  // Its own dialog and not the kit's: it opens over the cards it came from, not in the middle.
  // A quick start: a bigger message box, not a form. All of it is optional, and closing keeps what is in it.
  let { anchor, card, draft, files, begin, close }: {
    anchor?: HTMLElement; card: StarterCard; draft: { text: string; pick?: string }; files: Attachments
    begin: () => void; close: () => void
  } = $props()
  const id = $props.id()
  let dialog: HTMLDialogElement
  let text: HTMLTextAreaElement
  let dropping = $state(false)
  let told = $state(false)
  let list = $derived(card.key === 'start-sprint')
  let specs = $derived(list ? readySpecs(ws.plan, active) : [])
  let picked = $derived(specs.find(s => s.id === draft.pick))
  let ask = $derived(list && !specs.length ? 'What should the sprint deliver?' : typeof card.opens === 'object' && 'ask' in card.opens ? card.opens.ask : '')
  untrack(() => { if (specs.length === 1) draft.pick ??= specs[0].id })

  onMount(() => {
    dialog.showModal()
    const unfollow = followLayout(() => {
      // Stay over the cards, even when the chat column moves or the draft grows.
      const over = anchor?.getBoundingClientRect()
      const height = dialog.offsetHeight
      dialog.style.setProperty('--top', over?.width ? over.top - 14 + 'px' : '')
      dialog.style.setProperty('--middle', over?.width ? over.left + over.width / 2 + 'px' : '')
      dialog.style.setProperty('--dialog-height', height + 'px')
    })
    if (list && specs.length && !picked) dialog.querySelector<HTMLElement>('.opt')?.focus()
    else {
      text.focus()
      text.setSelectionRange(text.value.length, text.value.length)
    }
    return () => {
      unfollow()
      dialog.close()
    }
  })
  $effect(() => {
    draft.text
    void tick().then(() => {
      if (!text) return
      text.style.height = 'auto'
      text.style.height = Math.min(text.scrollHeight + 2, 300) + 'px'
    })
  })
  const pick = (spec: { id: string }) => draft.pick = draft.pick === spec.id ? undefined : spec.id
</script>

<dialog bind:this={dialog} class={{ dropping, list: specs.length > 0 }} aria-labelledby={id}
  {@attach intake(() => files, on => dropping = on)}
  oncancel={e => { e.preventDefault(); close() }}
  onpointerdown={e => { if (e.target === dialog) { e.preventDefault(); close() } }}
  onkeydown={e => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !e.isComposing) {
      e.preventDefault()
      if (!e.repeat) begin()
    } else if (/^[1-9]$/.test(e.key) && specs[+e.key - 1] && !(e.target as HTMLElement).matches('textarea, input') && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault()
      pick(specs[+e.key - 1])
    }
  }}>
  <div class="in">
    <div class="head">
      <QuickIcon name={card.key} size={30}/>
      <h3 {id}>{card.label}</h3>
      <button type="button" class="icon" aria-label="Close" title="Close (Esc)" onclick={close}><X size={18}/></button>
    </div>
    <div class="body">
      {#if specs.length}
        <div class="specs" role="group" aria-label="Specs that are ready">
          {#each specs as spec, n (spec.id)}
            <button type="button" class="opt" aria-pressed={draft.pick === spec.id} onclick={() => pick(spec)}>
              <span class="n">{n + 1}</span>
              <span class="what"><span class="name"><span class="code">#{spec.number}</span>{spec.title}</span>
                {#if spec.summary.trim()}<span class="note">{spec.summary.trim().split('\n')[0]}</span>{/if}</span>
            </button>
          {/each}
        </div>
      {:else if list}
        <p class="none"><span class="st"><StatusIcon name="hourglass"/></span><span>No spec is ready. PLN writes it with you first.</span></p>
      {/if}
      <textarea bind:this={text} bind:value={draft.text} rows="3" aria-label="{card.label}: what it is about, optional" placeholder={ask}></textarea>
      <AttachTiles {files} {told}/>
    </div>
    <div class="foot">
      <AttachLine {files} {dropping} ontold={() => told = true}/>
      <kbd>Ctrl + Enter</kbd>
      <Button variant="primary" class="go" disabled={ws.stale} onclick={begin}>Start{#if picked} <span class="mono">#{picked.number}</span>{/if}</Button>
    </div>
  </div>
</dialog>

<style>
  dialog {
    --half: min(290px, 50% - 14px); position: fixed; inset: 0 auto auto clamp(var(--half) + 14px, var(--middle, 50%), 100% - var(--half) - 14px); margin: 0;
    top: clamp(14px, var(--top, (100dvh - var(--dialog-height, 0px)) / 2), 100dvh - 14px - var(--dialog-height, 0px));
    transform: translateX(-50%); width: min(580px, calc(100% - 28px)); max-width: none; max-height: calc(100dvh - 28px); padding: 0; overflow: visible;
    background: var(--panel); color: var(--ink); border: 1px solid var(--edge); border-radius: 16px; box-shadow: var(--lit), var(--lift-2), 0 34px 80px -34px rgba(0, 0, 0, .55);
    animation: open .28s var(--ease-out); transform-origin: 50% 40%;
  }
  /* The suggestions of the path line may stand over its edge. */
  dialog[open] { display: grid; grid-template-rows: minmax(0, 1fr) }
  dialog::backdrop { background: color-mix(in srgb, var(--scrim) 58%, transparent); animation: sf-fade .16s var(--ease-out) }
  .in { min-height: 0; max-height: calc(100dvh - 30px); display: flex; flex-direction: column }
  .dropping { border-color: var(--blue); box-shadow: 0 0 0 3px var(--blue-wash), var(--lift-2); background-image: linear-gradient(var(--blue-wash), var(--blue-wash)) }
  @keyframes open { from { opacity: 0; transform: translate(-50%, 8px) scale(.975) } to { opacity: 1; transform: translateX(-50%) } }
  .head { flex: none; display: flex; align-items: center; gap: 11px; padding: 12px 10px 2px 16px }
  h3 { flex: 1; font-size: 16px; font-weight: 620; letter-spacing: -.012em }
  .body { flex: 1; min-height: 0; overflow-y: auto; padding: 2px 14px 0 16px }
  textarea { min-height: 92px; max-height: 300px; padding: 8px 2px 4px; border: 0; background: transparent; resize: none; font-size: 14.5px; line-height: 1.55; box-shadow: none }
  textarea:focus { box-shadow: none }
  .list textarea { min-height: 54px }
  .foot { flex: none; display: flex; align-items: center; gap: 10px; padding: 6px 12px 12px 9px }
  .foot :global(.go) { min-width: 92px }
  kbd { flex: none; font: 500 11px var(--sans); color: var(--faint); white-space: nowrap }
  .specs { display: grid; gap: 6px; margin: 8px 0 6px }
  .opt {
    display: grid; grid-template-columns: 20px minmax(0, 1fr); gap: 10px; align-items: start; justify-content: stretch; width: 100%; text-align: left;
    padding: 9px 12px 9px 10px; border: 1px solid var(--line); background: var(--panel); border-radius: 10px; min-height: 40px;
    transition: border-color .16s var(--ease-out), background-color .16s var(--ease-out);
  }
  @media (hover: hover) { .opt:hover { border-color: var(--line-2) } }
  .n {
    width: 20px; height: 20px; border-radius: 50%; border: 1.5px solid var(--line-2); display: grid; place-items: center; font: 600 10.5px/1 var(--mono); color: var(--faint);
    transition: background-color .16s var(--ease-out), border-color .16s var(--ease-out), transform .2s var(--ease-settle);
  }
  .name { display: block; font-size: 13.5px; font-weight: 520; line-height: 1.45; overflow-wrap: anywhere; white-space: normal }
  .code { margin-right: 8px; font: 500 11.5px var(--mono); color: var(--faint) }
  .note { display: block; font-size: 12.5px; font-weight: 420; line-height: 1.45; color: var(--dim); margin-top: 1px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .opt[aria-pressed=true] { border-color: var(--blue-edge); background: var(--selection) }
  .opt[aria-pressed=true] .n { background: var(--blue); border-color: var(--blue); color: var(--on-blue) }
  .opt[aria-pressed=true] .code { color: var(--blue-text) }
  .opt:active .n { transform: scale(.9) }
  .none { display: flex; align-items: center; gap: 10px; margin: 8px 0 4px; padding: 11px 12px; border: 1px dashed var(--line-2); border-radius: 10px; font-size: 13px; color: var(--soft) }
  .none .st { color: var(--dim) }
  /* A phone: it comes up from the bottom. */
  @media (max-width: 600px) {
    dialog { inset: auto 0 0; transform: none; width: 100%; max-height: calc(100dvh - 40px); border-radius: 18px 18px 0 0; border-width: 1px 0 0; animation-name: up }
    .in { max-height: calc(100dvh - 41px) }
    textarea { font-size: 16px }
    .foot { position: relative; padding-bottom: max(18px, env(safe-area-inset-bottom)) }
    .foot :global(.go) { height: 44px; min-width: 104px }
    kbd { display: none }
  }
  @keyframes up { from { transform: translateY(40px); opacity: 0 } to { transform: none; opacity: 1 } }
</style>
