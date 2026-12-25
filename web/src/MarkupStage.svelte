<script lang="ts">
  import { flushSync, onDestroy, tick } from 'svelte'
  import { api, message } from './api'
  import { attachments, LIMIT, queued } from './attach.svelte'
  import { draftKey } from './drafts'
  import { burn, COMMENT, frame, GENERAL, hit, labelled, MOST, moved, NAMES, paint, TEXT, written, type Mark, type Point, type Size } from './redline'
  import type { Markup } from './markup.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  // The picture with its marks, and the words that go with them. `done`: it is in the chat's message box.
  let { markup, src, name, zoom, onerror, done }: {
    markup: Markup; src: string; name: string; zoom: number; onerror: () => void; done: () => void
  } = $props()

  let image: HTMLImageElement
  let canvas: HTMLCanvasElement | undefined = $state()
  let field: HTMLInputElement | undefined = $state()
  let comments = $state<Record<number, HTMLInputElement>>({})
  // The first mark is being drawn: the list waits, so that the picture does not move under the pointer.
  let first = $state(false)
  let listed = $derived(markup.marks.length > 0 && !first)
  let natural = $state.raw<Size>()
  // The picture's box, laid out as the viewer lays out a picture nobody marks. The canvas covers what is painted in it.
  let sheet = $state.raw<DOMRectReadOnly>()
  let adding = $state(false)
  let error = $state('')
  let mounted = true
  onDestroy(() => mounted = false)
  let scale = $derived(natural && sheet ? Math.min(sheet.width / natural.w, sheet.height / natural.h) : 0)
  let width = $derived(natural ? natural.w * scale : 0)
  let height = $derived(natural ? natural.h * scale : 0)
  let left = $derived(sheet ? (sheet.width - width) / 2 : 0)
  let top = $derived(sheet ? (sheet.height - height) / 2 : 0)

  // For the toolbar: a choice made there gives the keys back to the picture.
  $effect(() => { markup.refocus = stage })

  $effect(() => {
    if (!canvas || !natural || !width || !height) return
    const sharp = Math.min(devicePixelRatio, 4096 / Math.max(width, height))
    canvas.width = Math.round(width * sharp)
    canvas.height = Math.round(height * sharp)
    const context = canvas.getContext('2d')!
    context.setTransform(canvas.width / natural.w, 0, 0, canvas.height / natural.h, 0, 0)
    paint(context, markup.marks, natural, markup.selected, markup.editing)
  })

  // The mark whose words are in a field, and where the field stands.
  let writing = $derived(markup.find(markup.editing))
  let place = $derived.by(() => {
    const mark = writing
    if (!mark || !canvas || !natural) return
    const { rect, label, size: font } = frame(canvas.getContext('2d')!, mark, natural)
    const r = label ?? rect
    const size = Math.max(13, font * scale)
    const wide = Math.min(width, Math.max(150, (mark.text.length + 3) * size * .6))
    return {
      size, wide,
      x: left + Math.min(Math.max((r.x + r.w / 2) * scale, wide / 2), width - wide / 2),
      y: top + Math.min(Math.max((r.y + r.h / 2) * scale, size), height - size),
    }
  })

  // ---- Words in a mark. `before`: what they were, or nothing for a mark just made.
  let before: string | undefined
  function edit(mark: Mark, more = '', fresh = false) {
    if (!labelled(mark.kind)) return
    if (!fresh) markup.keep()
    before = fresh ? undefined : mark.text
    mark.text = (mark.text + more).slice(0, TEXT)
    markup.selected = markup.editing = mark.id
    // Now, not later: a key that starts a composed letter goes on into the field.
    flushSync()
    field?.focus({ preventScroll: true })
    field?.setSelectionRange(mark.text.length, mark.text.length)
  }

  function commit() {
    const mark = markup.find(markup.editing)
    markup.editing = undefined
    if (!mark) return
    mark.text = mark.text.trim()
    // A text with no words is nothing. One just made leaves no step to take back.
    if (mark.kind === 'text' && !mark.text) {
      markup.marks = markup.marks.filter(m => m.id !== mark.id)
      markup.selected = undefined
      if (before === undefined) markup.unkeep()
    } else if (before === mark.text) markup.unkeep()
  }

  const stage = () => canvas?.focus({ preventScroll: true })
  async function comment(id: number) {
    await tick()
    comments[id]?.focus({ preventScroll: true })
  }

  // ---- Drawing, choosing and moving.
  let drag: { from: Point; x: number; y: number } & (
    { move: Mark; moved: boolean } | { move?: undefined; drawn?: number; inside?: Mark }) | undefined
  function at(event: MouseEvent): Point {
    const r = canvas!.getBoundingClientRect()
    return {
      x: Math.min(Math.max((event.clientX - r.left) * natural!.w / r.width, 0), natural!.w),
      y: Math.min(Math.max((event.clientY - r.top) * natural!.h / r.height, 0), natural!.h),
    }
  }
  function found(event: MouseEvent) {
    const reach = 7 * natural!.w / canvas!.getBoundingClientRect().width
    return hit(canvas!.getContext('2d')!, markup.marks, natural!, at(event), reach)
  }

  function down(event: PointerEvent) {
    if (event.button || !natural || adding) return
    event.preventDefault()
    stage()
    const from = at(event)
    let { on, inside } = found(event)
    // What is chosen is also held by its middle.
    if (!on && inside?.id === markup.selected) on = inside
    drag = { from, x: event.clientX, y: event.clientY, ...on ? { move: $state.snapshot(on) as Mark, moved: false } : { inside } }
    if (on) markup.selected = on.id
    canvas!.setPointerCapture(event.pointerId)
  }

  function move(event: PointerEvent) {
    if (!drag || !natural) return
    const to = at(event)
    const far = Math.hypot(event.clientX - drag.x, event.clientY - drag.y) > 4
    if (drag.move) {
      if (!drag.moved && !far) return
      const mark = markup.find(drag.move.id)
      if (!mark) return
      if (!drag.moved) markup.keep()
      drag.moved = true
      mark.at = moved(drag.move, to.x - drag.from.x, to.y - drag.from.y, natural).at
      return
    }
    let mark = markup.find(drag.drawn)
    if (!mark) {
      if (!far || markup.full || markup.tool === 'text') return
      first = !markup.marks.length
      mark = markup.add([drag.from, to])
      drag.drawn = mark.id
    }
    mark.at = mark.kind === 'pen' ? [...mark.at, to] : [drag.from, to]
  }

  function up() {
    const was = drag
    drag = undefined
    first = false
    if (!was || was.move) return
    if (was.drawn) return void comment(was.drawn)
    // A click where nothing is drawn.
    if (markup.tool === 'text' && !markup.full) edit(markup.add([was.from]), '', true)
    else markup.selected = was.inside?.id
  }

  function twice(event: MouseEvent) {
    const { on, inside } = found(event)
    const mark = on ?? inside
    if (mark) edit(mark)
  }

  // ---- Keys. A field keeps its own: nothing typed there removes a mark or closes the viewer.
  function keys(event: KeyboardEvent) {
    if (event.defaultPrevented || adding || (event.target as HTMLElement).closest('input, textarea, select')) return
    if ((event.ctrlKey || event.metaKey) && !event.shiftKey && event.key.toLowerCase() === 'z') {
      event.preventDefault()
      markup.undo()
      return
    }
    const mark = markup.chosen
    if (!mark || event.ctrlKey || event.metaKey || event.altKey) return
    const here = event.target === canvas
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault()
      markup.remove(mark.id)
      stage()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      markup.selected = undefined
    } else if (labelled(mark.kind) && (event.key === 'Dead' || here && event.key === 'Enter' || event.key.length === 1 && (here || event.key !== ' '))) {
      if (event.key === 'Dead') edit(mark)
      else {
        event.preventDefault()
        edit(mark, event.key === 'Enter' ? '' : event.key)
      }
    }
  }

  function words(event: KeyboardEvent) {
    event.stopPropagation()
    const mark = writing!
    if (event.isComposing || (event.key !== 'Enter' && event.key !== 'Escape')) return
    event.preventDefault()
    const fresh = before === undefined && mark.kind === 'text' && !!mark.text.trim()
    commit()
    if (fresh && event.key === 'Enter') void comment(mark.id)
    else stage()
  }

  function leave(event: KeyboardEvent) {
    const enter = event.key === 'Enter' && event.target instanceof HTMLInputElement
    if (event.isComposing || (event.key !== 'Escape' && !enter)) return
    event.preventDefault()
    event.stopPropagation()
    stage()
  }

  // Once pressed, the picture and its comments arrive together, or neither does: the viewer may close before the
  // upload ends, and another picture open. So what is sent is taken now, and only a viewer still there is changed.
  async function add() {
    commit()
    const thread = ws.thread, project = ws.project
    if (!thread || !project || adding) return
    const picture = image, title = name, general = markup.general, marks = $state.snapshot(markup.marks) as Mark[]
    const words = written(marks, general, title)
    adding = true
    error = ''
    try {
      const key = draftKey(ws.role, thread.id)
      const png = await burn(picture, marks, general)
      if (png.size > LIMIT) {
        error = 'With its marks this picture is over 25 MB.'
        return
      }
      const box = attachments(key, project.id)
      const held = new Set(box.items.map(i => i.key))
      box.add([new File([png], 'redline-' + title.replace(/\.[^.]*$/, '') + '.png', { type: 'image/png' })], false, true)
      const added = box.items.find(i => !held.has(i.key))!.key
      await box.settled()
      if (!box.items.find(i => i.key === added)?.saved) {
        // With the viewer gone, the tile left in the message box says that it did not arrive.
        if (mounted) {
          box.remove(added)
          error = 'It could not be added. Try again.'
        }
        return
      }
      if (words) queued[key] = [queued[key], words].filter(Boolean).join('\n')
      if (thread.closed_at) {
        await api('/conversations/' + thread.id + '/reopen', {})
        await ws.refresh()
      }
      if (!mounted) return
      markup.marks = []
      done()
    } catch (e) {
      error = message(e)
    } finally {
      adding = false
    }
  }
</script>

<svelte:window onkeydown={keys}/>

<div class="markup">
  <div class="view">
    <div class="sheet" bind:contentRect={sheet} style:width={zoom * 100 + '%'} style:height={zoom * 100 + '%'}>
      <img bind:this={image} {src} alt={name} draggable="false" {onerror}
        onload={() => { if (image.naturalWidth) natural = { w: image.naturalWidth, h: image.naturalHeight } }}>
      {#if natural}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions, a11y_no_interactive_element_to_noninteractive_role -->
        <canvas bind:this={canvas} tabindex="0" role="application" aria-label="Markup of {name}" class={{ full: markup.full }}
          onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up} ondblclick={twice}
          style:left="{left}px" style:top="{top}px" style:width="{width}px" style:height="{height}px"></canvas>
      {/if}
      {#if place && writing}
        <input bind:this={field} class="words" aria-label="Text in mark" maxlength={TEXT} bind:value={writing.text}
          style:left="{place.x}px" style:top="{place.y}px" style:width="{place.wide}px" style:font-size="{place.size}px"
          style:border-color={writing.color} onkeydown={words} onblur={commit}>
      {/if}
    </div>
  </div>
  {#if listed}
    <aside aria-label="Comments">
      <ol>
        {#each markup.marks as mark, i (mark.id)}
          <li class={{ chosen: mark.id === markup.selected }}>
            <span class={['number', { dark: mark.color === '#f5b800' }]} style:--swatch={mark.color}>{i + 1}</span>
            <input bind:this={comments[mark.id]} aria-label="Comment {i + 1}, {NAMES[mark.kind]}" placeholder="{NAMES[mark.kind]}: comment, optional"
              maxlength={COMMENT} bind:value={mark.comment} onfocus={() => markup.selected = mark.id} onkeydown={leave}>
          </li>
        {/each}
      </ol>
      <label for="redline-general">General comments</label>
      <textarea id="redline-general" rows="6" maxlength={GENERAL} bind:value={markup.general} onkeydown={leave}></textarea>
      {#if markup.full}<p class="dim small" role="status">{MOST} marks is the most. Delete one to draw another.</p>
      {:else if markup.chosen && labelled(markup.chosen.kind)}<p class="dim small">To put text in it, click it on the picture and type.</p>{/if}
      {#if error}<p class="alert small" role="alert">{error}</p>{/if}
      <Button variant="primary" disabled={adding || ws.stale} onclick={add}>{adding ? 'Adding…' : 'Add to chat'}</Button>
    </aside>
  {/if}
</div>

<style>
  .markup { display: flex; height: 100%; min-height: 0 }
  .view { flex: 1; min-width: 0; display: flex; overflow: auto }
  .sheet { position: relative; flex: none; margin: auto; user-select: none; -webkit-user-select: none }
  img { display: block; width: 100%; height: 100%; object-fit: contain }
  canvas { position: absolute; touch-action: none; cursor: crosshair; outline-offset: -2px }
  canvas.full { cursor: default }
  canvas:focus-visible { outline: 1px solid var(--line-2) }
  /* On the picture, not on the app: white like the label it becomes. */
  .words {
    position: absolute; transform: translate(-50%, -50%); padding: 1px 6px; text-align: center; border-width: 2px; border-radius: 5px;
    background: white; color: black; font-weight: 600; line-height: 1.4;
  }
  aside { flex: none; width: 360px; display: flex; flex-direction: column; gap: 10px; padding: 14px; overflow: auto; background: var(--panel); border-left: 1px solid var(--line) }
  ol { display: flex; flex-direction: column; gap: 6px; margin: 0; padding: 0; list-style: none }
  li { display: flex; align-items: center; gap: 8px }
  .number { display: grid; flex: none; place-items: center; width: 22px; height: 22px; border-radius: 50%; background: var(--swatch); color: white; font-size: 12px; font-weight: 700 }
  .number.dark { color: black }
  li.chosen input { border-color: var(--blue) }
  textarea { resize: none }
  p { overflow-wrap: anywhere }
</style>
