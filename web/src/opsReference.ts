// What the DevOps reference panel shows, worked out from what the server
// already reports to the owner: the machine inventory, the tagged tailnet
// devices, Check in and the project list. Nothing here asks a model anything.
import type { CheckIn, CheckItem, MessageWait, Project, ProjectBadge } from './api'
import type { Pack, PendingRequest, Platform, ServerMachine } from './environments.ts'
import { boxState, expired, forDev, platforms, requirements, setupIssue } from './environments.ts'
import { launchKinds } from './launchOptions.ts'
import type { StatusState } from './lib/ui/status/states.ts'
import { mergeWords } from './merge.ts'
import { featureLabel } from './references.ts'
import { refusalLine } from './refusal.ts'
import { roleName, stalledLine } from './roleMessages.ts'
import { boxStatus, combine, projectStates, runState } from './statusMap.ts'

/** A tagged tailnet device, as GET /api/connections/devices lists it. */
export type Device = { name: string; address: string; platform: Platform; online: boolean | null; role: 'test' | 'prod' }

type Mark = { state: StatusState; label: string; name: string }

export type MachineRow = {
  key: string
  name: string
  /** What the machine is for: SERVER, DEV, TEST BOX, or for a device not added yet TAGGED or PROD. */
  codes: string[]
  /** Its system, then what runs there. */
  detail: string
  status?: Mark
  /** Added to this server. A tagged device that is not is only listed. */
  added: boolean
}

const host = (address: string) => address.trim().replace(/\.$/, '').toLowerCase()

/** The tailnet device a registered machine is, by its address or its short name. */
function deviceOf(machine: ServerMachine, devices: Device[]) {
  const address = host(machine.address)
  if (!address) return undefined
  return devices.find(d => host(d.address) === address || host(d.name) === address ||
    (!address.includes('.') && host(d.address).split('.')[0] === address))
}

function names(list: string[]) {
  return list.length > 2 ? list.slice(0, 2).join(', ') + ' +' + (list.length - 2) : list.join(', ')
}

/**
 * The machines the owner can name to DevOps: this server, every machine
 * added to it, then tagged tailnet devices that are not added yet. One
 * status each: the tailnet's live word on reach wins over the last check.
 */
export function machineRows(machines: ServerMachine[], devices: Device[] | undefined, now: number,
  time: (date: string) => string): MachineRow[] {
  const seen = new Set<Device>()
  const rows = machines.map((m): MachineRow => {
    const local = m.kind === 'local'
    const device = local ? undefined : deviceOf(m, devices ?? [])
    if (device) seen.add(device)
    const codes = local ? ['Server'] : [forDev(m) && 'Dev', m.box && 'Test box', device?.role === 'prod' && 'Prod'].filter(c => !!c) as string[]
    const projects = m.projects.filter(p => p.active).map(p => p.name)
    const detail = [local ? 'This server' : platforms[m.platform], names(projects) || (local || !forDev(m) ? '' : 'No project')]
      .filter(Boolean).join(' · ')
    const available = m.observation?.available
    const checked = m.checked_at ? (expired(m.checked_at, now) ? 'Checked ' + time(m.checked_at) : 'Checked just now') : ''
    const reach: [StatusState, string, string?] | undefined = local ? undefined
      : device?.online === false ? ['offline', 'Offline']
      : available === false ? (device?.online ? ['warning', 'Last check failed', checked] : ['offline', 'Unreachable', checked])
      : available ? ['connected', 'Reachable', checked]
      : device?.online ? ['connected', 'Online']
      : ['waiting', 'Not checked']
    const box = m.box?.live === false ? ['warning', 'Test tag not verified'] as [StatusState, string]
      : m.box && m.box.state !== 'idle' &&
      [boxStatus(m.box), {
        in_use: 'Box in use', paused: 'Box paused', offline: 'Offline',
        needs_look: m.box.devops || setupIssue(m.box) ? boxState(m.box) : 'Box needs a look',
      }[m.box.state]] as [StatusState, string]
    const work = m.in_flight > 0 && ['working', m.in_flight + ' running'] as [StatusState, string]
    const status = combine(reach, box, work, m.paused && ['waiting', 'Paused', m.pause_note || undefined],
      m.queued > 0 && ['waiting', m.queued + ' queued'])
    return { key: m.id, name: local ? 'Local' : m.name, codes, detail, status, added: true }
  })
  for (const d of devices ?? []) {
    if (seen.has(d)) continue
    const prod = d.role === 'prod'
    rows.push({
      key: 'device:' + d.address, name: d.name, codes: [prod ? 'Prod' : 'Tagged'],
      detail: platforms[d.platform] + ' · ' + (prod ? 'Off limits' : 'Not added'),
      status: d.online === null ? { state: 'waiting', label: 'Unknown', name: 'Unknown' }
        : d.online ? { state: 'connected', label: 'Online', name: 'Online' } : { state: 'offline', label: 'Offline', name: 'Offline' },
      added: false,
    })
  }
  return rows
}

/** The end of a path that says where a project lives: its last two folders. */
export function pathTail(path: string) {
  const parts = path.split('/').filter(Boolean)
  return parts.length > 2 ? '…/' + parts.slice(-2).join('/') : path
}

export type ProjectRow = { key: string; name: string; path: string; where: string; machine: string; status?: Mark }

export function projectRows(projects: Project[], badges: Record<string, ProjectBadge>): ProjectRow[] {
  return projects.map(p => {
    const badge = badges[p.id]
    const words = { attention: 'Needs you', running: 'Work running', finished: 'Work finished' }
    return {
      key: p.id, name: p.name, path: p.path, where: pathTail(p.path), machine: p.dev,
      status: badge && badge !== 'idle' ? { state: projectStates[badge], label: words[badge], name: words[badge] } : undefined,
    }
  })
}

/** What pressing a waiting row does. */
export type WaitAction =
  /** With `asks`, the role whose questions open beside the chat. */
  | { ops: string; asks?: string }
  | { chat: string; project: string; asks?: string }
  | { url: string }
  | { ask: string }

export type WaitRow = { key: string; title: string; detail: string; state: StatusState; label: string; action?: WaitAction }

const from = (item: CheckItem) => item.role === 'OPS' ? 'DevOps' : item.project_name + ' · ' + item.role + (item.lane ? ' ' + item.lane : '')
const sent = (m: NonNullable<CheckItem['role_message']>) => roleName(m.from_role) + (m.kind === 'escalation' ? ' escalated' : ' asked')
const chat = (item: CheckItem): WaitAction => item.role === 'OPS' ? { ops: item.conversation_id }
  : { chat: item.conversation_id, project: item.project_id }

function thread(wait: MessageWait): WaitAction | undefined {
  // As Check in opens it: the chat of the role that started the thread, else the other.
  const role = wait.from_conversation ? wait.roles[0] : wait.roles[1]
  const conversation = wait.from_conversation ?? wait.conversation_id
  if (!conversation) return undefined
  return role === 'OPS' || !wait.project_id ? { ops: conversation } : { chat: conversation, project: wait.project_id }
}

/**
 * What waits on the owner and what waits on DevOps. On the owner: approvals
 * on GitHub, work kept from GitHub, threads that stopped waking, open questions, then the rest of Check in's
 * questions. On DevOps: a turn a project admin's message woke, and machine
 * requests with no offer yet.
 */
export function waiting(checkin: CheckIn | undefined, requests: PendingRequest[], packs: Pack[], machines: { id: string; name: string }[] = []) {
  // Its card is in the chat beside this list.
  const you: WaitRow[] = machines.map(m => ({ key: 'trust:' + m.id, title: 'Connection to ' + m.name,
    detail: 'DevOps wants the server to connect to it.', state: 'you', label: 'Needs your approval' }))
  const devops: WaitRow[] = []
  for (const pr of checkin?.merges ?? []) {
    you.push({ key: 'pr:' + pr.run_id, title: pr.project_name + ' · PR #' + pr.number,
      detail: mergeWords(pr), state: 'you',
      label: pr.wait === 'blocked' ? 'Blocked on GitHub' : pr.wait === 'yours' ? 'Ready to merge' : 'Needs your approval', action: { url: pr.url } })
  }
  for (const refusal of checkin?.refusals ?? []) {
    you.push({ key: 'refusal:' + refusal.run_id, title: refusal.project_name + ' · Pull request',
      detail: refusalLine(refusal), state: 'you', label: 'Needs you',
      action: { chat: refusal.conversation_id, project: refusal.project_id } })
  }
  for (const wait of checkin?.messages ?? []) {
    you.push({ key: 'thread:' + wait.thread_id, title: wait.roles.map(roleName).join(' ↔ ') + (wait.project_name ? ' · ' + wait.project_name : ''),
      detail: stalledLine(wait), state: 'you', label: 'Stopped waking', action: thread(wait) })
  }
  for (const wait of checkin?.asked ?? []) {
    const more = wait.count - 1
    you.push({ key: 'asked:' + wait.ids[0],
      title: (wait.role === 'OPS' ? 'DevOps' : wait.project_name + ' · ' + wait.role) + (wait.role_message ? ' · ' + sent(wait.role_message) : ' asks'),
      detail: wait.questions[0] + (more > 0 ? ' And ' + more + ' more.' : ''), state: 'you', label: 'Question for you',
      action: !wait.conversation_id ? undefined : wait.role === 'OPS' ? { ops: wait.conversation_id, asks: 'OPS' }
        : { chat: wait.conversation_id, project: wait.project_id!, asks: wait.role } })
  }
  for (const item of checkin?.questions ?? []) {
    you.push({ key: 'run:' + item.id,
      title: from(item) + (item.role_message ? ' · ' + sent(item.role_message) : ' asks'),
      detail: item.question ?? item.title, state: 'you',
      label: item.live_question_id ? 'Allow a command?' : item.limit ? 'Usage limit' : item.reserve ? 'Usage reserve' : item.escalation ? 'Escalated to you' : 'Question for you',
      action: chat(item) })
  }
  for (const wait of checkin?.cards ?? []) {
    you.push({ key: 'card:' + wait.run_id, title: wait.project_name + ' · ' + featureLabel(wait.card.feature),
      detail: 'Its whole spec is built.', state: 'you', label: 'Ship the card?',
      action: { chat: wait.conversation_id, project: wait.project_id } })
  }
  for (const wait of checkin?.launches ?? []) {
    you.push({ key: 'launch:' + wait.run_id, title: wait.project_name + ' · ' + wait.role,
      detail: launchKinds[wait.proposal.kind].label + ' ready to start', state: 'you', label: 'Review a launch',
      action: { chat: wait.conversation_id, project: wait.project_id } })
  }
  for (const stop of checkin?.standstills ?? []) {
    you.push({ key: 'stop:' + stop.id, title: stop.what, detail: stop.why, state: 'you', label: 'Waiting for your choice' })
  }
  for (const item of checkin?.active ?? []) {
    if (item.role !== 'OPS' || !item.role_message) continue
    devops.push({ key: 'run:' + item.id, title: sent(item.role_message), detail: item.role_message.subject,
      state: runState(item.status), label: item.status === 'queued' ? 'Queued for DevOps' : 'DevOps is on it', action: chat(item) })
  }
  for (const request of requests) {
    if (request.status !== 'pending') continue
    devops.push({ key: 'request:' + request.project_id, title: request.project_name + ' asks for a machine',
      detail: requirements(request, packs), state: 'waiting', label: 'No offer yet',
      action: { ask: 'Offer a machine for ' + request.project_name + '’s request.' } })
  }
  const more = (checkin?.totals.questions ?? 0) - (checkin?.questions.length ?? 0)
  return { you, devops, total: you.length + Math.max(0, more) }
}

/** A name in a label, cut so a pill stays inside the panel. The sentence keeps all of it. */
const short = (name: string) => name.length > 18 ? name.slice(0, 17) + '…' : name

/** A short tappable start: `text` goes into the composer, unsent. */
export type Example = { label: string; text: string }

/**
 * What DevOps can be asked, as short starts. The first ones follow what the
 * panel shows: a machine that is offline, a test box that needs a look.
 */
export function examples(machines: ServerMachine[], rows: MachineRow[]): Example[] {
  const list: Example[] = []
  const offline = rows.find(r => r.added && r.status?.state === 'offline')
  if (offline) list.push({ label: 'Why is ' + short(offline.name) + ' offline?', text: offline.name + ' is offline. Check it and tell me what to do.' })
  const look = machines.find(m => m.box?.state === 'needs_look' && !m.box.devops &&
    !setupIssue(m.box) && m.box.look?.reason !== 'credentials')
  if (look) {
    list.push({ label: 'Clean up ' + short(look.name), text: look.box?.mode === 'snapshots'
      ? 'Test box ' + look.name + ' could not be reset. Help me check its VM.'
      : 'Test box ' + look.name + ' has changes left after a run. Help me clean it up.' })
  }
  const tagged = rows.find(r => !r.added && r.codes[0] === 'Tagged')
  list.push(
    { label: 'Check the machines', text: 'Which dev machines are available and what do I need to do next?' },
    tagged ? { label: 'Add ' + short(tagged.name), text: 'Add ' + tagged.name + ' as a dev machine and check it.' }
      : { label: 'Add a dev machine', text: 'Help me connect a dev machine.' },
    { label: 'Make a test box', text: 'Help me set up a test box.' },
    { label: 'What is waiting on me?', text: 'What is blocked, and what is waiting on me?' },
    { label: 'Audit the server', text: 'Audit the server.' },
    { label: 'Update the server', text: 'Update the server when it’s idle.' },
  )
  return list
}
