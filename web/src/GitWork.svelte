<script module lang="ts">
  let shut: (() => void) | undefined
</script>

<script lang="ts">
  import { onDestroy, tick } from 'svelte'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import type { Project } from './api'
  import { GitIcon, worstGit } from './lib/ui'
  import { followLayout } from './lib/ui/followLayout'
  import { gitEntries, gitName, offWords, type ChatGit } from './gitWork'
  import { canConnect, connect } from './gitHubLink'
  import { workspace as ws } from './workspace.svelte'

  // The Git icon of one chat. Pointing at it shows its pull requests, a click
  // or Enter keeps them open. It lies over a row that is a button itself, so
  // it is that button's neighbour and not inside it.
  let { git, project, conversation, class: extra }: {
    git: ChatGit | undefined; project: Project; conversation: string; class?: string
  } = $props()
  const id = $props.id()
  let list = $derived(gitEntries(git, project.github))
  let stands = $derived(worstGit(list.map(e => e.state)))
  let mayConnect = $derived(canConnect(project))
  // Nothing to list: the icon is the link itself.
  let off = $derived(list.length === 1 && stands === 'off')
  let name = $derived(off ? offWords(project.github, mayConnect) : list.length ? gitName(list) : '')

  let root = $state<HTMLElement>()
  let button = $state<HTMLButtonElement>()
  let panel = $state<HTMLElement>()
  let shown = $state(false)
  let pinned = false
  let timer: ReturnType<typeof setTimeout> | undefined

  function place() {
    if (!button || !panel) return
    const at = button.getBoundingClientRect()
    if (!at.width) return hide()
    const { offsetWidth: width, offsetHeight: height } = panel
    const below = at.bottom + 6
    panel.style.left = Math.max(8, Math.min(at.right - width, innerWidth - width - 8)) + 'px'
    const top = below + height > innerHeight - 8 && at.top > height + 14 ? at.top - height - 6 : below
    panel.style.top = Math.max(8, Math.min(top, innerHeight - height - 8)) + 'px'
  }
  async function show() {
    clearTimeout(timer)
    if (shown) return
    shut?.()
    shut = hide
    shown = true
    await tick()
    if (!shown || !panel) return
    panel.showPopover()
    // Before its first frame: it had no width until now.
    place()
  }
  $effect(() => {
    if (shown && panel) return followLayout(place)
  })
  function hide() {
    clearTimeout(timer)
    if (shut === hide) shut = undefined
    shown = pinned = false
  }
  onDestroy(hide)

  function point(event: PointerEvent) {
    if (event.pointerType !== 'mouse' || off) return
    clearTimeout(timer)
    timer = setTimeout(show, shown ? 0 : 120)
  }
  function leave() {
    clearTimeout(timer)
    if (!pinned) timer = setTimeout(hide, 180)
  }
  function click() {
    if (off) {
      if (mayConnect) connect(project.id)
    } else if (pinned) hide()
    else {
      pinned = true
      void show()
    }
  }
  function keydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !shown) return
    event.stopPropagation()
    event.preventDefault()
    hide()
    button?.focus()
  }
  // A scroll or click elsewhere still dismisses it.
  function elsewhere(event: Event) {
    if (shown && !(event.target instanceof Node && root?.contains(event.target))) hide()
  }
</script>

<svelte:window onscrollcapture={elsewhere} onpointerdowncapture={elsewhere}/>

{#if stands}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <span class={['git-work', extra]} bind:this={root} onpointerenter={point} onpointerleave={leave} onkeydown={keydown}
    onfocusout={event => { if (event.relatedTarget && !root?.contains(event.relatedTarget as Node)) hide() }}>
    {#if off && !mayConnect}
      <GitIcon state={stands} label={name}/>
    {:else}
      <button bind:this={button} type="button" aria-label={name} title={off ? name : undefined}
        aria-expanded={off ? undefined : shown} aria-controls={shown ? id : undefined} onclick={click}>
        <GitIcon state={stands} decorative/>
      </button>
    {/if}
    {#if shown}
      <div {id} class="git-list" popover="manual" bind:this={panel} role="group" aria-label="Pull requests">
        <ul>
          {#each list as entry (entry.key)}
            <li>
              {#snippet line()}
                <GitIcon state={entry.state} decorative/>
                <span class="grow"><span class="title">{entry.title}</span>{#if entry.words}<small>{entry.words}</small>{/if}</span>
              {/snippet}
              {#if entry.url}
                <a href={entry.url} target="_blank" rel="noopener noreferrer" onclick={hide}>{@render line()}<ExternalLink size={13} aria-hidden="true"/></a>
              {:else if entry.state === 'missing'}
                <button type="button" onclick={() => { hide(); ws.openThread(conversation, entry.run, project.id) }}>{@render line()}<span class="go">Open one</span></button>
              {:else if entry.state === 'off' && mayConnect}
                <button type="button" onclick={() => { hide(); connect(project.id) }}>{@render line()}<span class="go">Connect</span></button>
              {:else}
                <span class="plain">{@render line()}</span>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/if}
  </span>
{/if}

<style>
  .git-work { display: inline-grid; line-height: 0 }
  .git-work > button { position: relative; padding: 0; border-radius: 6px }
  /* Room for a finger around a small icon. */
  .git-work > button::after { content: ''; position: absolute; inset: -6px }
  .git-list {
    position: fixed; inset: auto; margin: 0; padding: 5px; width: max-content; min-width: 220px; max-width: min(380px, calc(100vw - 16px));
    max-height: min(360px, 60dvh); overflow-y: auto; line-height: 1.35; color: var(--ink); background: var(--raised); --git-on: var(--raised);
    border: 1px solid var(--line-2); border-radius: 11px; box-shadow: var(--lit), var(--lift-2, var(--lift-1));
  }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 1px }
  li > * { width: 100%; display: flex; align-items: flex-start; justify-content: flex-start; gap: 9px; padding: 7px 8px; border-radius: 7px;
    text-align: left; font-size: 13px; font-weight: 500; color: inherit; text-decoration: none }
  li > a:hover, li > button:hover, li > a:focus-visible, li > button:focus-visible { background: var(--selection) }
  li :global(svg.lucide) { flex: none; color: var(--faint); margin-top: 3px }
  .title { display: block; overflow-wrap: anywhere }
  small { display: block; margin-top: 1px; font-size: 12px; font-weight: 400; color: var(--dim); overflow-wrap: anywhere }
  .go { flex: none; font-size: 12px; color: var(--blue-text); margin-top: 1px }
</style>
