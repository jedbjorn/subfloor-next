import { createSubscriber } from 'svelte/reactivity'
import { workspace as ws } from './workspace.svelte'
import { serverTime } from './timing'

// Share one local timer across visible live clocks. Rebase whenever a fresh
// state arrives, even after phone suspension or a change to the device clock.
const subscribe = createSubscriber(update => {
  const timer = setInterval(update, 1000)
  return () => clearInterval(timer)
})

export function now() {
  subscribe()
  return serverTime(ws.data!.server_ms, ws.receivedAt, performance.now())
}
