<script lang="ts">
  import { onMount } from 'svelte'
  import type { Options } from './options'
  import type { convert } from './render'
  import { themes } from '../vendor/md-converter/lib/themes'
  import type { ThemeMode } from '../vendor/md-converter/lib/themes/types'
  import DocLayout from '../vendor/md-converter/lib/renderer/DocLayout.svelte'
  import DeckLayout from '../vendor/md-converter/lib/renderer/DeckLayout.svelte'
  import { navigationIndex } from '../vendor/md-converter/lib/renderer/navigation'
  import base from '../vendor/md-converter/lib/renderer/base.css?raw'
  import deck from '../vendor/md-converter/lib/renderer/deck.css?raw'
  import adjustments from './page.css?raw'

  let { doc, options, ir, bodies, close, openOutput }: ReturnType<typeof convert> & {
    doc: Document; options: Options; close: () => void; openOutput: (id: string) => void
  } = $props()
  let active = $state(0)
  // The app decides its appearance on its own root (App.svelte). Follow that.
  const appearance = (): ThemeMode => document.documentElement.dataset.theme === 'Light' ? 'light' : 'dark'
  let mode = $state(appearance())

  function selectSection(slug: string) {
    const index = ir.tabs.findIndex(tab => tab.slug === slug)
    if (index >= 0) active = index
  }

  function follow(e: MouseEvent) {
    const button = (e.target as Element).closest<HTMLButtonElement>('button.reference')
    if (button?.dataset.section) selectSection(button.dataset.section)
    if (button?.dataset.output) openOutput(button.dataset.output)
  }

  function keydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && e.currentTarget === doc) {
      e.preventDefault()
      close()
      return
    }
    // A nested Save to Docs dialog owns its own keyboard interactions.
    if (e.currentTarget !== doc && (e.target as Element).closest('dialog') !== e.currentTarget) return
    const next = navigationIndex(e, options.profile === 'deck', active, ir.tabs.length)
    if (next !== undefined) active = next
  }

  onMount(() => {
    const dialog = doc.defaultView?.frameElement?.closest('dialog')
    doc.addEventListener('keydown', keydown)
    doc.addEventListener('click', follow)
    dialog?.addEventListener('keydown', keydown)
    const observer = new MutationObserver(() => { mode = appearance() })
    observer.observe(document.documentElement, { attributeFilter: ['data-theme'] })
    return () => {
      observer.disconnect()
      doc.removeEventListener('keydown', keydown)
      doc.removeEventListener('click', follow)
      dialog?.removeEventListener('keydown', keydown)
    }
  })

  $effect(() => {
    const style = doc.createElement('style')
    const theme = themes[options.style]
    // Only application-owned CSS, never document fields.
    style.textContent = [base, deck, theme.css[mode], adjustments].join('\n')
    doc.head.append(style)
    doc.documentElement.dataset.style = theme.id
    doc.documentElement.dataset.mode = mode
    return () => style.remove()
  })

  $effect(() => {
    void active
    const control = doc.querySelector<HTMLElement>(
      options.profile === 'deck' ? '.deck-dock-item.active' : '.tab-nav button.active')
    if (doc.activeElement?.matches('.tab-nav button, .deck-dock-item')) control?.focus({ preventScroll: true })
    control?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    doc.defaultView?.scrollTo(0, 0)
  })
</script>

{#if options.profile === 'deck'}
  <DeckLayout {ir} {bodies} bind:active/>
{:else}
  <DocLayout {ir} {bodies} bind:activeSlug={() => ir.tabs[active].slug, selectSection}/>
{/if}
