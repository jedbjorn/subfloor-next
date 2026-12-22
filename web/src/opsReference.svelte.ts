import { api, ApiError, timestamp, type CheckIn } from './api'
import { attention } from './attention.svelte'
import type { Fleet } from './environments'
import { examples, machineRows, projectRows, waiting, type Device } from './opsReference'
import { workspace as ws } from './workspace.svelte'

// Workspace updates can come several a second while agents work.
const GAP = 5_000
// The tailnet read runs a program on the server: seldom, or when asked.
const DEVICES = 60_000

// The owner's reference beside the DevOps chat. Every fact is one the server
// already reports to the owner elsewhere: the machine inventory (Server
// machines), tagged tailnet devices (Connections), Check in and the project
// list. All of it is owner-only or the reader's own, as those endpoints rule.
class Reference {
  fleet = $state.raw<Fleet>()
  devices = $state.raw<Device[]>()
  checkin = $state.raw<CheckIn>()
  /** The machine inventory could not be read. */
  failed = $state(false)
  loading = $state(false)
  /** When the panel was last read, for its "as of". */
  readAt = $state('')
  private last = 0
  private lastDevices = 0
  private request?: AbortController
  private trailing?: ReturnType<typeof setTimeout>

  machines = $derived(this.fleet ? machineRows(this.fleet.machines, this.devices, Date.parse(this.readAt), timestamp) : [])
  projects = $derived(projectRows(ws.data?.projects ?? [], attention.badges))
  waits = $derived(waiting(this.checkin, this.fleet?.requests ?? [], this.fleet?.packs ?? []))
  examples = $derived(examples(this.fleet?.machines ?? [], this.machines))
  /** DevOps turns Check in knows about: a change means the chat list moved. */
  signature = $derived([...this.checkin?.questions ?? [], ...this.checkin?.active ?? [], ...this.checkin?.recent ?? []]
    .filter(item => item.role === 'OPS').map(item => item.id + item.status).sort().join())

  /** Read again, at most once per GAP unless asked. `force` also reads the tailnet. */
  refresh(force = false) {
    if (!ws.data?.is_owner || ws.stale) return
    const wait = this.last + GAP - Date.now()
    if (!force && wait > 0) {
      this.trailing ??= setTimeout(() => { this.trailing = undefined; this.refresh() }, wait)
      return
    }
    clearTimeout(this.trailing)
    this.trailing = undefined
    this.request?.abort()
    const request = this.request = new AbortController()
    const signal = AbortSignal.any([request.signal, AbortSignal.timeout(15_000)])
    const now = Date.now()
    this.last = now
    this.loading = true
    const tailnet = force || now - this.lastDevices >= DEVICES
    if (tailnet) this.lastDevices = now
    void Promise.allSettled([
      api<Fleet>('/machines', undefined, signal),
      api<CheckIn>('/check-in', undefined, signal),
      tailnet ? api<{ devices: Device[] }>('/connections/devices', undefined, signal) : Promise.resolve(undefined),
    ]).then(([fleet, checkin, devices]) => {
      if (request.signal.aborted) return
      this.failed = fleet.status === 'rejected'
      if (fleet.status === 'fulfilled') this.fleet = fleet.value
      if (checkin.status === 'fulfilled') this.checkin = checkin.value
      // Tailscale may be off on the server: the panel then shows the inventory alone.
      // A busy check keeps the last list.
      if (devices.status === 'fulfilled') { if (devices.value) this.devices = devices.value.devices }
      else if (!(devices.reason instanceof ApiError && devices.reason.status === 409)) this.devices = undefined
      this.readAt = new Date().toISOString()
      this.loading = false
    })
  }

  /** Forget everything: the next owner to open DevOps reads afresh. */
  stop() {
    clearTimeout(this.trailing)
    this.trailing = undefined
    this.request?.abort()
    this.loading = false
    this.last = this.lastDevices = 0
    this.fleet = this.devices = this.checkin = undefined
    this.failed = false
  }
}

export const reference = new Reference()
