import { MediaQuery } from 'svelte/reactivity'

// Same breakpoint as the shared toolbar and split view in app.css.
export const compact = new MediaQuery('(max-width: 860px)')

export function fitChat() {
  // Mobile keyboards often shrink only the visual viewport, leaving
  // 100dvh and the send button behind the keyboard.
  $effect(() => {
    const viewport = window.visualViewport
    if (!compact.current || !viewport) return
    const style = document.documentElement.style
    const fit = () => {
      if (viewport.scale === 1 && viewport.height < window.innerHeight - 1) {
        style.setProperty('--chat-height', viewport.height + 'px')
      } else style.removeProperty('--chat-height')
    }
    fit()
    viewport.addEventListener('resize', fit)
    return () => {
      style.removeProperty('--chat-height')
      viewport.removeEventListener('resize', fit)
    }
  })
}
