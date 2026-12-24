import { api, message } from './api'
import { workspace as ws } from './workspace.svelte'

/** A machine connection DevOps proposed, or one the owner approved. */
export type Trusted = {
  id: string; name: string; platform: string; address: string; account: string
  fingerprint: string; state: 'pending' | 'approved'; created_at: string
}

// Connections to machines, for the server owner only (src/environments/trust.rs).
class Trust {
  devices = $state.raw<Trusted[]>([])
  pending = $derived(this.devices.filter(d => d.state === 'pending'))
  approved = $derived(this.devices.filter(d => d.state === 'approved'))
  signature = $derived(this.devices.map(d => d.id + d.state).join())
  /** The machine whose decision is on its way. */
  busy = $state('')
  error = $state('')

  async read() {
    if (!ws.data?.is_owner || ws.stale) return
    const result = await api<{ devices: Trusted[] }>('/trust', undefined, AbortSignal.timeout(15_000)).catch(() => undefined)
    if (result) this.devices = result.devices
  }

  async decide(device: Trusted, action: 'approve' | 'decline' | 'remove') {
    if (this.busy) return
    this.busy = device.id
    this.error = ''
    try {
      // The server reads the machine's host key again before it approves.
      await api('/trust/' + device.id, action === 'approve' ? { action, fingerprint: device.fingerprint } : { action },
        AbortSignal.timeout(60_000))
    } catch (e) { this.error = message(e) }
    finally {
      await this.read()
      this.busy = ''
    }
  }
}

export const trust = new Trust()
