import { mount, unmount } from 'svelte'
import './app.css'
import App from './App.svelte'
import Reveal from './lib/ui/Reveal.svelte'
import { revealDue } from './lib/ui/reveal'
import { docsUrl } from './documentation'

// Bookmarks from the former guide dialog may include private workspace parameters.
if (new URLSearchParams(location.search).get('guide') === 'tailscale') {
  location.replace(docsUrl('help/tailscale.html#1-set-up-access-in-tailscale'))
} else {
  mount(App, { target: document.getElementById('app')! })
  reveal()
}

// The reveal plays over the app once per browser session. The app loads behind it.
function reveal() {
  const key = 'subfloor:reveal'
  let seen = true
  try {
    seen = sessionStorage.getItem(key) !== null
    sessionStorage.setItem(key, '1')
  } catch { /* No session storage: skip the reveal rather than repeat it on every load. */ }
  const asked = new URLSearchParams(location.search).has('reveal')
  if (!revealDue({ seen, automated: navigator.webdriver, asked })) return
  const overlay = mount(Reveal, { target: document.body, props: { done: () => void unmount(overlay) } })
}
