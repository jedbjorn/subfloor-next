<script lang="ts">
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import CircleAlert from '@lucide/svelte/icons/circle-alert'
  import PackageCheck from '@lucide/svelte/icons/package-check'
  import CirclePause from '@lucide/svelte/icons/circle-pause'
  import Clock from '@lucide/svelte/icons/clock'
  import Files from '@lucide/svelte/icons/files'
  import KeyRound from '@lucide/svelte/icons/key-round'
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request'
  import ShieldAlert from '@lucide/svelte/icons/shield-alert'
  import ScanSearch from '@lucide/svelte/icons/scan-search'
  import { Working } from './lib/ui'
  import { followLayout } from './lib/ui/followLayout'
  import { groups, type Signal } from './activitySignals'
  import ProjectActivityPages from './ProjectActivityPages.svelte'
  import { attention } from './attention.svelte'
  import { onDestroy } from 'svelte'

  let { project, inspected = $bindable() }: {
    project: string
    inspected?: string
  } = $props()
  const icons = {
    needs: MessageCircleQuestionMark, failed: CircleAlert, result: PackageCheck, paused: CirclePause,
    queued: Clock, files: Files, tokens: KeyRound, github: GitPullRequest, exposure: ShieldAlert, audit: ScanSearch,
  }
  let signals = $derived(groups(attention.activity[project], attention.items.filter(i => i.project === project)))
  let position = $state('')
  let leave: ReturnType<typeof setTimeout>
  let detail = $state<HTMLDivElement>()
  let anchor = $state<HTMLButtonElement>()

  function show(button: HTMLButtonElement, key: string) {
    clearTimeout(leave)
    anchor = button
    inspected = key
  }

  function place(button: HTMLButtonElement, drawer: HTMLDialogElement | null) {
    const box = button.getBoundingClientRect()
    // Keep every icon in a wrapped row reachable while inspecting one.
    const row = button.closest('.item')?.getBoundingClientRect() ?? box
    const above = row.top > innerHeight - row.bottom
    const space = above ? row.top : innerHeight - row.bottom
    const width = Math.min(290, innerWidth - 24)
    const height = Math.min(240, space - 18)
    // While the drawer slides, its transform makes it the fixed containing block.
    const frame = drawer && getComputedStyle(drawer).transform !== 'none' ? drawer.getBoundingClientRect() : undefined
    const left = Math.max(12, Math.min(box.left - 10, innerWidth - width - 12)) - (frame?.left ?? 0)
    const edge = above ? (frame?.bottom ?? innerHeight) - row.top + 2 : row.bottom + 2 - (frame?.top ?? 0)
    position = `width:${width}px;left:${left}px;max-height:${height}px;${above ? 'bottom' : 'top'}:${edge}px`
  }

  $effect(() => {
    const node = anchor
    if (!detail || !node) return
    const drawer = node.closest('dialog')
    return followLayout(() => place(node, drawer))
  })

  function hide(key: string) {
    clearTimeout(leave)
    leave = setTimeout(() => {
      if (inspected === key && !detail?.contains(document.activeElement)) inspected = undefined
    }, 130)
  }
  function scroll(event: KeyboardEvent) {
    if (!detail || !['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown'].includes(event.key)) return
    event.preventDefault()
    detail.scrollTop += (event.key.endsWith('Up') ? -1 : 1) * (event.key.startsWith('Page') ? detail.clientHeight : 30)
  }
  const label = (item: Signal) => item.label + (item.total > 1 ? ' · ' + item.total : '')
  onDestroy(() => clearTimeout(leave))
</script>

{#each signals as item (item.state)}
  {const key = $derived(project + '-' + item.state)}
  <button class={['signal', item.state, { urgent: item.urgent, good: item.good }]} aria-label={label(item)}
    aria-expanded={inspected === key} aria-describedby={inspected === key ? key : undefined}
    onpointerenter={e => { if (e.pointerType === 'mouse') show(e.currentTarget, key) }}
    onpointerleave={e => { if (e.pointerType === 'mouse') hide(key) }}
    onfocus={e => show(e.currentTarget, key)} onblur={() => hide(key)}
    onclick={e => show(e.currentTarget, key)} onkeydown={scroll}>
    <span role="img" aria-label={label(item)}>
      {#if item.state === 'running'}<Working size={15}/>
      {:else}
        {const Icon = $derived(icons[item.state])}
        <Icon size={15}/>
      {/if}
    </span>
    {#if item.total > 1}<span>{item.total}</span>{/if}
  </button>
  {#if inspected === key}
    <div bind:this={detail} class="details" id={key} role={item.pages ? 'region' : 'tooltip'} style={position}
      aria-label={item.pages ? label(item) : undefined}
      onfocusin={() => clearTimeout(leave)} onfocusout={() => hide(key)}
      onpointerenter={() => clearTimeout(leave)} onpointerleave={() => hide(key)}>
      {#if item.pages}
        {#key item.pages.revision}
          <ProjectActivityPages {project} {...item.pages} total={item.total} first={item.lines} container={detail}/>
        {/key}
      {:else}
        {#each item.lines as line}<div>{line}</div>{/each}
      {/if}
    </div>
  {/if}
{/each}

<style>
  .signal {
    position: relative; z-index: 1; display: inline-flex; min-width: 24px; min-height: 24px;
    gap: 3px; padding: 3px 4px; font: 600 11px/1 var(--mono); color: var(--amber);
    border-radius: 6px; background: color-mix(in srgb, currentColor 10%, transparent);
  }
  .signal[aria-expanded=true] { box-shadow: inset 0 0 0 1px currentColor }
  .signal span { display: inline-flex }
  .failed, .urgent { color: var(--danger) }
  .result, .good { color: var(--ok) }
  .paused { color: var(--purple-text) }
  .running { color: var(--blue-text) }
  .queued { color: var(--dim) }
  .details {
    position: fixed; z-index: 3; overflow: auto; overscroll-behavior: contain;
    padding: 6px 12px; color: var(--ink); background: var(--raised); border: 1px solid var(--line-2);
    border-radius: 9px; box-shadow: var(--lit), var(--lift-2); font: 450 13px/1.45 var(--sans);
    overflow-wrap: anywhere;
  }
  .details div { padding: 4px 0 }
  .details div + div { border-top: 1px solid var(--line) }
  @media (pointer: coarse) { .signal { min-width: 30px; min-height: 30px } }
</style>
