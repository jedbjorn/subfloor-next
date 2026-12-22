// The open chat's context status, read once per refresh and shared by the
// status line and the transcript's compaction markers.
import { api } from './api'
import type { ChatContext } from './chatStatus'

class Store {
  cid = $state<string>()
  value = $state.raw<ChatContext>()
  /** Server time minus this device's time, from the last read. */
  skew = $state(0)
  private request?: AbortController

  async read(cid: string | undefined) {
    this.request?.abort()
    if (cid !== this.cid) this.value = undefined
    this.cid = cid
    if (!cid) return
    const request = this.request = new AbortController()
    try {
      const value = await api<ChatContext>(`/conversations/${cid}/context`, undefined, request.signal)
      if (request.signal.aborted || this.cid !== cid) return
      this.skew = Date.parse(value.server_time) - Date.now()
      this.value = value
    } catch {
      // A chat the server can't describe keeps no status line; the next refresh retries.
    }
  }
}

export const chatContext = new Store()
