import { api, type Exposure } from './api'
import { exposedRuns } from './exposure'

// Exposure findings this person may see, read with the attention badge.
class Findings {
  items = $state.raw<Exposure[]>([])
  /** Turns whose text was partly unscanned because the scanner was busy. */
  unscanned = $state.raw<Set<string>>(new Set())
  runs = $derived(exposedRuns(this.items))

  async read(signal?: AbortSignal) {
    const result = await api<{ findings: Exposure[]; unscanned_runs: string[]; refresh_in?: number }>('/exposure?open=true', undefined, signal)
    if (signal?.aborted) return
    this.items = result.findings
    this.unscanned = new Set(result.unscanned_runs)
    return result.refresh_in
  }

  /** Change a finding's status and return the server's view. */
  async setHandled(id: string, action: 'handle' | 'reopen' | 'except') {
    const { finding } = await api<{ finding: Exposure }>('/exposure/' + id + '/' + action, {}, AbortSignal.timeout(15000))
    this.items = this.items.map(f => f.id === id ? finding : f)
    return finding
  }
}

export const exposures = new Findings()
