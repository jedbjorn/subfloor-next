import { mount } from 'svelte'
import './app.css'
import App from './App.svelte'
import { docsUrl } from './documentation'

// Bookmarks from the former guide dialog may include private workspace parameters.
if (new URLSearchParams(location.search).get('guide') === 'tailscale') {
  location.replace(docsUrl('help/tailscale.html#1-set-up-access-in-tailscale'))
} else {
  mount(App, { target: document.getElementById('app')! })
}
