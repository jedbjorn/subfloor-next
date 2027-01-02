import { timestamp } from './api.ts'

export const kinds = { local: 'Local', tailscale: 'Tailscale' }
/** What a machine request asks for. Either way the machine joins the tailnet. */
export const requestKinds = { vm: 'VM', tailscale: 'Machine' }
export const platforms = { linux: 'Linux', windows: 'Windows', macos: 'macOS', unknown: 'Setup required' }
export type Platform = keyof typeof platforms
export type Kind = keyof typeof kinds
export const adminViews = ['Environments', 'Test files', 'Add-ons', 'Worktrees', 'Dependencies', 'Services', 'Server', 'Maintenance'] as const
export type AdminView = typeof adminViews[number]
export type EnvironmentView = Extract<AdminView, 'Environments' | 'Add-ons' | 'Server'>
export interface Registration {
  name: string
  kind: Exclude<Kind, 'local'>
  platform: Exclude<Platform, 'unknown'>
  address: string
  runner: string
}
export type Snapshot = {
  checked_at: string | null
  observation: {
    available: boolean | null; runner: boolean; live_drive?: boolean; named_checks?: boolean; tools: string[]; detail: string
    runner_version?: string; pack_versions?: Record<string, number>; revit_years?: string[]
    setup_test?: boolean; test_packs?: string[]; can_prepare?: boolean
    components?: Record<string, { version: string | null; desktop: string; elevated: boolean }>
  } | null
}
/** A program the host installs and keeps current on this machine, as one fixed line. */
export type ComponentLine = {
  id: string; platform: string; name: string; program: string; pack: string; installed: string | null; pinned: string | null
  label: string; level: 'good' | 'warn' | 'accent'; message: string
  /** Owner only: a newer minor or major release waiting for Use. */
  newer?: string | null
  /** Owner only: a download problem the line does not already say. */
  download?: string
  /** Owner only: how an adopted version was checked when nothing upstream signs it. */
  note?: string
}
export type Machine = Snapshot & {
  id: string; name: string; kind: Kind; platform: Platform; address: string; revision: number
  paused: boolean; pause_note: string; box?: TestBox; components?: ComponentLine[]
}
export const guestTasks = { prepare: 'Box setup', update: 'Package update', reboot: 'Box restart' } as const
type GuestTask = keyof typeof guestTasks
/** A machine agents install onto and test on. Holder detail follows the privacy rule. */
export type TestBox = {
  mode: 'rolling' | 'snapshots'
  state: 'idle' | 'in_use' | 'needs_look' | 'paused' | 'offline'
  live?: boolean; capabilities?: string[]; platform?: string; upkeep?: GuestTask
  disk_allocated?: number | null
  desktop_ready?: boolean | null
  sleep_note?: string
  last_seen?: number | null
  sleep_linked?: boolean
  hardware?: { os: string | null; memory_bytes: number | null; graphics: { name: string; dedicated: boolean | null }[] } | null
  /** Owner only. Waiting requests with no other compatible guest. */
  missing?: string[]
  holder: null | { other: true; since: number } |
    { other?: undefined; role: string; title: string; why: string; since: number; project?: string; login?: string }
  waiting: number
  cleanup: { result: keyof typeof cleanupWords; at: number; upkeep?: GuestTask
    reviewed_revision?: number } | null
  look: null | { reason: keyof typeof lookWords; residue?: string[]; more?: number
    credentials?: string[]; note?: string | null; operation?: string; at?: number
    repair?: 'working' | 'blocked'; upkeep?: GuestTask }
  revision: number
  /** A host repair or an unfinished cleanup from a previous version owns the finding. */
  devops?: boolean
  cleanup_status?: 'queued' | 'blocked' | 'running'
  /** The owner can correct the guessed account before the first loan. */
  first_login?: boolean
  account?: string
  /** A VM of this server only: last seen power. Off between loans is normal. */
  power?: keyof typeof powerWords
  /** Snapshot boxes only: the image a take starts from. */
  images?: { kind: 'fresh' | 'ready'; gen: number | null; since: number | null; project?: string }[]
  /** Owner only: the VM and the adopted snapshot kept for recovery. */
  vm?: string
  recovery?: string | null
  /** Owner only: an earlier Fresh image is kept. */
  previous?: boolean
}

export const boxModes = { rolling: 'Rolling', snapshots: 'Snapshots' } as const

/** Distinguish an unavailable prerequisite from cleanup after a loan. */
export function setupIssue(box: TestBox) {
  return box.state === 'needs_look' && !!box.look && ['access', 'setup', 'capability'].includes(box.look.reason)
}

/** The one state line on a test box card. */
export function boxState(box: TestBox) {
  if (box.live === false) return 'Test tag not verified'
  const h = box.holder
  if (box.state === 'in_use' && box.power === 'starting') return ['Starting', !h?.other && h?.role, !h?.other && h?.title].filter(Boolean).join(' · ')
  if (box.state === 'in_use' && h) {
    const duration = 'for ' + ago(h.since, Date.now())
    return h.other ? 'Another project · ' + duration
      : ['In use', h.role, h.title, duration].filter(Boolean).join(' · ')
  }
  if (box.state === 'needs_look' && box.devops && box.cleanup_status) {
    return { queued: 'Cleanup queued', blocked: 'Cleanup waiting to retry', running: 'Cleanup running' }[box.cleanup_status]
  }
  if (box.look?.upkeep && box.devops) return guestTasks[box.look.upkeep] + ' in progress'
  if (setupIssue(box)) return box.devops ? 'Preparing test box' : 'Setup needs attention'
  if (box.state === 'needs_look' && box.devops) return 'Cleanup pending'
  if (box.state === 'idle' && box.power === 'off') return 'Off, starts when needed'
  return { idle: 'Idle', offline: 'Offline', needs_look: 'Needs a look', paused: 'Paused', in_use: 'In use' }[box.state]
}

const cleanupWords = { clean: 'Last cleanup passed', left: 'Last run left changes', credentials: 'Saved credentials found',
  unreachable: 'Could not check after the last run', accepted: 'Accepted as normal', reset: 'Reset to its image',
  unknown: 'Reset outcome unknown', reset_failed: 'Reset refused', no_answer: 'No answer after a reset',
  no_client: 'Could not connect after a reset', not_let_in: 'Connection refused after a reset' } as const
export const lookWords = { access: 'Check the test box connection.', capability: 'A required capability is missing.',
  setup: 'Box setup needs attention.',
  changes: 'Box left changes after a run.', credentials: 'Box has saved credentials.',
  unreachable: 'The host could not check the box after a run.', unknown: 'The host could not confirm the last reset.',
  reset_failed: 'The last reset was refused.', no_answer: 'The box did not answer after a reset.',
  no_client: 'The server could not start its connection to the box. The server log has the reason.',
  not_let_in: 'The box refused the connection after a reset. Check its Tailscale SSH rule and account.' } as const
export const powerWords = { off: 'Off', starting: 'Starting', running: 'On', paused: 'Paused', unknown: 'Power unknown' } as const
/** The VM itself did not start or answer, in any mode. */
export const notStarted = (look: TestBox['look']) => look?.operation === 'start' && ['reset_failed', 'no_answer'].includes(look.reason)
/** Reasons a snapshot box waits for the owner's Reset now. */
export const resetReasons = ['unknown', 'reset_failed', 'no_answer', 'no_client', 'not_let_in', 'access', 'setup', 'capability'] as const

export function ago(seconds: number, now: number) {
  const minutes = Math.max(0, Math.round((now / 1000 - seconds) / 60))
  return minutes < 60 ? minutes + ' min' : minutes < 2880 ? Math.round(minutes / 60) + ' h' : Math.round(minutes / 1440) + ' d'
}

export function boxCleanup(box: TestBox, now: number) {
  if (!box.cleanup) return ''
  const action = box.cleanup.upkeep
  return (action ? guestTasks[action] + ' verified' : cleanupWords[box.cleanup.result]) + ' · ' + ago(box.cleanup.at, now) + ' ago'
}

/** A sleeping box's last seen time in the viewer's local time, like the other times on the page. */
export function sleepNote(box: TestBox) {
  if (!box.sleep_note) return ''
  if (box.last_seen == null) return box.sleep_note
  const time = timestamp(new Date(box.last_seen * 1000).toISOString())
  return 'Asleep or off, last seen ' + time + '. ' + (box.sleep_linked
    ? 'The server can start a powered-off VM. Wake a sleeping VM at its console.'
    : 'Wake it at the machine or turn it on.')
}

/** The images line of a snapshot box, e.g. "Fresh 3 h · Ready 2 d". The owner sees whose Ready it is. */
export function boxImages(box: TestBox, now: number) {
  return (box.images ?? []).filter(i => i.since != null)
    .map(i => [{ fresh: 'Fresh', ready: 'Ready' }[i.kind], i.project, ago(i.since!, now)].filter(Boolean).join(' ')).join(' · ')
}

/** Dev runner hints and actions apply to a test box only when it is also used for dev. */
export function forDev(m: Machine & { runner?: string; selected?: number; active?: boolean; has_runner?: boolean }) {
  if (!m.box) return true
  return Boolean(m.observation?.runner || m.runner || m.selected || m.active !== undefined || (m.has_runner && m.kind !== 'local'))
}

export function sharedRunner(m: Machine) {
  return m.kind === 'tailscale' && !!m.box?.live && (m.platform === 'linux' || m.platform === 'macos')
}

/** A saved runner observation can outlive the boot that produced it. */
export function offBetweenRuns(m: Machine) {
  const b = m.box
  return !!b?.live && b.state === 'idle' && b.power === 'off'
}

/** Before the first probe, an explicit SSH alias already sets has_runner.
 * A managed guest may be off until Test setup boots it. */
export function needsSharedRunner(target: Environment) {
  const probe = target.observation
  if (!sharedRunner(target)) return false
  if (probe?.runner) return target.platform === 'linux' && probe.can_prepare === true
  return probe?.can_prepare ?? (!target.has_runner && (!probe || (probe.available === false && offBetweenRuns(target))))
}

export function runnerSetup(target: Environment) {
  return target.observation?.runner ? target.observation.detail
    : 'Test setup prepares and checks the runner on this shared machine.'
}
type SetupTest = {
  status: 'passed' | 'failed' | 'unknown'; checked_at: string; machine_revision: number
  version: number; runner_version: string | null; observed: string; detail: string
}
type Readiness = {
  state: 'unknown' | 'stale' | 'missing' | 'unsupported' | 'available' | 'passed' | 'failed'
  detail: string; test: SetupTest | null
}
type PackSettings = {
  packs: string[]; pack_versions: Record<string, number>; revit_year: string; readiness: Record<string, Readiness>
}
export type NamedCheck = { label: string; script: string }
export type Environment = Machine & PackSettings & {
  setup_result?: { passed: boolean; at: string; revision: number } | null
  active: boolean; has_runner: boolean; verify: string; live_drive: string; settings_revision: number
  named_checks?: NamedCheck[]
}
export type Assignments = { in_flight: number; queued: number; follow_ups: number }
export type ServerMachine = Machine & Assignments & {
  pooled?: boolean; runner: string; pause_revision: number; selected: number
  projects: (Assignments & PackSettings & { id: string; name: string; active: boolean; attached: boolean })[]
}
export interface Pack {
  id: string; name: string; summary: string; requires: string | null; platforms: Platform[]; setup: string
  version: number; test: string
}
export interface MachineRequest extends Pick<Registration, 'platform'> {
  kind: keyof typeof requestKinds
  project_id: string; project_name: string; revision: number; packs: string[]; note: string; requested_at: string
  status: 'pending' | 'offered' | 'blocked'; answer: string; answered_at: string | null; machine_id: string | null
}
export type Match = { id: string; missing: string[] | null; recommended: boolean }
export type PendingRequest = MachineRequest & { matches: Match[] }
export interface Inventory {
  boxes: (Pick<Machine, 'id' | 'name' | 'platform'> & { box: TestBox })[]
  environments: Environment[]; packs: Pack[]; request: MachineRequest | null; request_revision: number
}
export interface Fleet { as_of: string; machines: ServerMachine[]; requests: PendingRequest[]; packs: Pack[] }
export type RequestChange =
  | { action: 'request' | 'cancel'; inventory: Inventory }
  | { action: 'block'; request: PendingRequest }
  | { action: 'offer'; request: PendingRequest; machine: ServerMachine; match: Match; asOf: string }

export function requirements(request: MachineRequest, packs: Pack[] = []) {
  const device = request.kind === 'vm' ? 'VM' : 'machine'
  const names = request.packs.map(id => packs.find(p => p.id === id)?.name ??
    (id === request.platform ? platforms[request.platform] : id))
  const target = platforms[request.platform] + ' ' + device
  return names.length ? target + ' · ' + (names.length === 1 ? 'Add-on' : 'Add-ons') + ' (' + names.join(', ') + ')' : target
}
export function registration(platform: Registration['platform'] = 'linux'): Registration {
  return { kind: 'tailscale', platform, name: '', address: '', runner: '' }
}
export function expired(checkedAt: string | null, now: number) {
  const age = checkedAt ? now - Date.parse(checkedAt) : NaN
  return !(age >= 0 && age < 300_000)
}

export function toolStatus(machine: Machine, id: string, now: number) {
  const result = machine.observation
  if (expired(machine.checked_at, now) || !result?.available || !result.runner) return 'Check runner'
  return result.tools.includes(id) ? 'Tools found' : 'Tools missing'
}

export function supportsTest(machine: Machine, pack: Pack) {
  const runner = machine.observation
  return runner?.runner && runner.setup_test && runner.test_packs?.includes(pack.id)
    && runner.pack_versions?.[pack.id] === pack.version
}

const labels = {
  unknown: 'Setup unknown', stale: 'Check needed', missing: 'Missing prerequisites',
  unsupported: 'Incompatible setup', available: 'Tools found', passed: 'Test passed', failed: 'Test failed',
}

// Keep the last receipt for inspection. A later machine check cannot extend its lifetime.
export function packStatus(machine: Machine, settings: PackSettings, id: string, now: number) {
  const result = settings.readiness[id]
  const test = result?.test
  let state = result?.state ?? 'unknown'
  let detail = result?.detail ?? 'Check this machine.'
  if (machine.checked_at && expired(machine.checked_at, now)) {
    state = 'stale'
    detail = 'Check this machine to refresh tool detection.'
  } else if ((state === 'passed' || state === 'failed') && (!test || expired(test.checked_at, now))) {
    state = 'stale'
    detail = 'The setup test expired. Test again for a current result.'
  }
  return { state, detail, test, label: labels[state], attention: state !== 'available' && state !== 'passed' }
}

export function ready(target: Environment, packs: Pack[], now: number) {
  const snapshot = target.observation
  const stale = expired(target.checked_at, now)
  const attention = target.packs.find(id => packStatus(target, target, id, now).attention)
  const unsupported = target.kind !== 'local' && target.named_checks?.length && !snapshot?.named_checks
  const detail = !snapshot || stale ? 'Refresh to check this machine.'
    : !snapshot.runner ? snapshot.detail
    : unsupported ? 'Update the paired runner for additional checks, then check this machine again.'
    : attention ? (packs.find(p => p.id === attention)?.name ?? attention) + ' · ' + packStatus(target, target, attention, now).detail
    : !target.verify ? 'Set up a saved check.'
    : snapshot.detail
  const available = stale ? null : snapshot?.available
  const verifiedSetup = available && snapshot?.runner && !unsupported && !attention && !!target.verify
  return { available, detail, ready: !!verifiedSetup, stale }
}
