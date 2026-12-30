import { setupDraft } from './drafts'
import { workspace as ws } from './workspace.svelte'
import type { ReviewChoice } from './DeliveryFields.svelte'
import type { DeliveryDefaults } from './deliveryDefaults'
import type { Preset, Selection } from './models.svelte'
import type { Mode } from './maintenance'
import type { LaunchKind, LaunchProposal } from './launchOptions'
import type { RepairLimit, UnitLimit } from './api'

/** Everything the launch form holds, so a setup detour can bring it back. */
export type LaunchValues = {
  kind: LaunchKind; scope: string; criteria: string
  selection: Selection; reviewer: Selection; planner: Selection
  /** Seats whose preset the person or a proposal chose: a change of kind keeps them. */
  chosen: { DEV: boolean; REV: boolean; PLN: boolean }
  review: boolean; plan: boolean; drive: boolean; repairs: RepairLimit; maxUnits: UnitLimit
  /** Merge when verified. Unset, the project decides. */
  merge?: boolean
  /** Other switches, by key (`launchOptions.ts`). */
  more: Record<string, boolean>
}
export type LaunchDraft = {
  values: LaunchValues
  lane?: number; plannerLane?: number
  conversation?: string; featureId?: string | null; fromPlan?: string
  snapshot: { settings: string; scope?: string; defaults: DeliveryDefaults; presets: Preset[] }
  submitted?: () => void
  proposal?: { run: string; value: LaunchProposal }
}

type Paused = {
  launch?: LaunchDraft
  review?: ReviewChoice
  defaults?: { original: DeliveryDefaults; values: DeliveryDefaults }
  maintenance?: { project: string; mode: Mode }
}

// A setup detour stays in this tab. The URL and browser history contain
// neither the draft nor any new permission to manage the project.
class DevSetup {
  origin = $state.raw<{ route: typeof ws.route; grant: string; user: string; paused: Paused }>()
  get current() {
    return this.origin && this.origin.grant === ws.data?.delivery_defaults?.grant &&
      this.origin.user === ws.data?.user && this.origin.route.project === ws.project?.id ? this.origin : undefined
  }

  get paused() {
    const from = this.current?.route
    if (from && from.tab === ws.route.tab &&
        (from.tab !== 'Chats' || (from.draft === ws.route.draft && from.lane === ws.route.lane && from.conversation === ws.route.conversation &&
          from.context === ws.route.context)) &&
        from.admin === ws.route.admin && from.settings === ws.route.settings && !ws.route.inbox)
      return this.current?.paused
  }

  open(drive: boolean, paused: Paused = {}, project = ws.project!.id) {
    if (ws.stale || ws.data?.projects.find(p => p.id === project)?.role !== 'admin') return
    // ADM may create this project's very first conversation.
    const route = ws.route.tab === 'Chats' && !ws.thread ? { ...ws.route, draft: ws.role } : ws.route
    this.origin = { route, grant: ws.data!.delivery_defaults!.grant, user: ws.data!.user, paused }
    if (project !== ws.project!.id ||
        (ws.route.tab === 'Chats' && ws.route.draft === 'ADM' && !ws.route.context)) {
      // A different project or an occupied ADM composer needs the setup page.
      ws.navigate({ project, tab: 'Admin', admin: 'Environments', draft: undefined,
        conversation: undefined, context: undefined, stream: undefined })
      return
    }
    setupDraft(drive ? 'Set up and verify Live drive and the usual checks on the active dev target.' : undefined)
  }

  back() {
    const origin = this.current
    if (!origin) return
    if (!Object.keys(origin.paused).length) this.origin = undefined
    ws.navigate(origin.route)
  }
}

export const devSetup = new DevSetup()
