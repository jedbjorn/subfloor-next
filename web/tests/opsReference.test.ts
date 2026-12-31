import { test } from 'node:test'
import assert from 'node:assert/strict'
import type { CheckIn, CheckItem, Project } from '../src/api.ts'
import type { PendingRequest, ServerMachine } from '../src/environments.ts'
import { examples, machineRows, pathTail, projectRows, waiting, type Device } from '../src/opsReference.ts'
import { chatState } from '../src/statusMap.ts'

const now = Date.parse('2026-01-05T12:00:00Z')
const time = (date: string) => date.slice(11, 16)
const local = { id: '1', name: 'Local', kind: 'local', platform: 'linux', address: '', runner: '', revision: 1,
  paused: false, pause_note: '', pause_revision: 1, checked_at: null, observation: null, selected: 0,
  in_flight: 0, queued: 0, follow_ups: 0, projects: [] } as ServerMachine
const machine = (patch: Partial<ServerMachine>): ServerMachine => ({ ...local, id: patch.name ?? 'm', kind: 'tailscale',
  address: 'box.example.ts.net', ...patch })
const seen = (available: boolean, runner = true) => ({ available, runner, tools: [], detail: '' })
const device = (name: string, patch: Partial<Device> = {}): Device => ({ name, address: name + '.example.ts.net',
  platform: 'linux', online: true, role: 'test', ...patch })
const project = (name: string, active = true) => ({ id: name, name, active, attached: true, in_flight: 0, queued: 0,
  follow_ups: 0, packs: [], pack_versions: {}, revit_year: '', readiness: {} })

test('this server alone, with no tailnet to read', () => {
  const rows = machineRows([local], undefined, now, time)
  assert.deepEqual(rows, [{ key: '1', name: 'Local', codes: ['Server'], detail: 'This server', status: undefined, added: true }])
  assert.deepEqual(machineRows([{ ...local, projects: [project('calculator')], in_flight: 2 }], [], now, time)[0],
    { key: '1', name: 'Local', codes: ['Server'], detail: 'This server · calculator',
      status: { state: 'working', label: '2 running', name: '2 running' }, added: true })
})

test('a machine reads from the tailnet first, then from its last check', () => {
  const builder = machine({ name: 'Builder', checked_at: '2026-01-05T11:59:00Z', observation: seen(true),
    projects: [project('calculator'), project('site'), project('docs'), project('old', false)] })
  const [row] = machineRows([builder], [device('box')], now, time)
  assert.deepEqual([row.codes, row.detail], [['Dev'], 'Linux · calculator, site +1'])
  assert.deepEqual(row.status, { state: 'connected', label: 'Reachable', name: 'Reachable · Checked just now' })
  const status = (patch: Partial<ServerMachine>, devices?: Device[]) =>
    machineRows([{ ...builder, ...patch }], devices, now, time)[0].status
  // The tailnet says it is off, whatever the last check found.
  assert.deepEqual(status({}, [device('box', { online: false })]), { state: 'offline', label: 'Offline', name: 'Offline' })
  assert.equal(status({ checked_at: '2026-01-05T09:30:00Z' })?.name, 'Reachable · Checked 09:30')
  assert.deepEqual(status({ observation: seen(false) }), { state: 'offline', label: 'Unreachable', name: 'Unreachable · Checked just now' })
  assert.equal(status({ observation: seen(false) }, [device('box')])?.state, 'warning')
  assert.deepEqual(status({ observation: null, checked_at: null }), { state: 'waiting', label: 'Not checked', name: 'Not checked' })
  assert.equal(status({ observation: null, checked_at: null }, [device('box')])?.label, 'Online')
  // One status: the most serious is drawn, the rest is in its name.
  assert.deepEqual(status({ paused: true, pause_note: 'Disk swap', in_flight: 1, queued: 2 }),
    { state: 'working', label: '1 running', name: '1 running · Reachable · Checked just now · Paused · Disk swap · 2 queued' })
})

test('a short name or a hostname finds the device, and what is left is listed after', () => {
  const short = machine({ name: 'Runner', address: 'RUNNER2' })
  const box = machine({ name: 'Box One', address: 'box1.example.ts.net.', observation: seen(true, false),
    box: { mode: 'rolling', state: 'needs_look', holder: null, waiting: 0, cleanup: null, look: { reason: 'changes' }, revision: 1 } })
  const rows = machineRows([local, short, box],
    [device('box1'), device('release', { role: 'prod' }), device('runner2'), device('spare', { online: null, platform: 'windows' })], now, time)
  assert.deepEqual(rows.map(r => [r.name, r.codes.join(), r.added]),
    [['Local', 'Server', true], ['Runner', 'Dev', true], ['Box One', 'Test box', true], ['release', 'Prod', false], ['spare', 'Tagged', false]])
  assert.equal(rows[1].status?.label, 'Online')
  assert.deepEqual(rows[2].status, { state: 'you', label: 'Box needs a look', name: 'Box needs a look · Reachable' })
  assert.deepEqual([rows[3].detail, rows[4].detail, rows[4].status?.label], ['Linux · Off limits', 'Windows · Not added', 'Unknown'])
  // A production tag shows on a machine that was added before it was tagged.
  assert.deepEqual(machineRows([short], [device('runner2', { role: 'prod' })], now, time)[0].codes, ['Dev', 'Prod'])
})

test('where a project lives and how it stands', () => {
  assert.equal(pathTail('/home/user/repos/my-project'), '…/repos/my-project')
  assert.equal(pathTail('/srv/app'), '/srv/app')
  const projects = [{ id: 'a', name: 'calculator', path: '/home/user/repos/calculator', dev: 'Builder' },
    { id: 'b', name: 'site', path: '/srv/site', dev: 'Local' }] as Project[]
  assert.deepEqual(projectRows(projects, { a: 'attention', b: 'idle' }), [
    { key: 'a', name: 'calculator', path: '/home/user/repos/calculator', where: '…/repos/calculator', machine: 'Builder',
      status: { state: 'you', label: 'Needs you', name: 'Needs you' } },
    { key: 'b', name: 'site', path: '/srv/site', where: '/srv/site', machine: 'Local', status: undefined }])
  assert.deepEqual(projectRows([], {}), [])
})

const turn = (patch: Record<string, unknown>) => ({ id: 'r', conversation_id: 'c', title: 'Title', kind: 'ask', status: 'blocked',
  progress: '', cancel_requested: false, updated_at: '', ...patch }) as unknown as CheckItem
const request = (patch: Partial<PendingRequest> = {}) => ({ project_id: 'b', project_name: 'Billing', kind: 'vm', platform: 'windows',
  packs: [], note: '', revision: 1, requested_at: '', status: 'pending', answer: '', answered_at: null, machine_id: null,
  matches: [], ...patch }) as PendingRequest

test('what waits on the owner, and what waits on DevOps', () => {
  assert.deepEqual(waiting(undefined, [], []), { you: [], devops: [], total: 0 })
  const machine = waiting(undefined, [], [], [{ id: 'm', name: 'bench' }])
  assert.deepEqual([machine.total, machine.you[0].title, machine.you[0].label], [1, 'Connection to bench', 'Needs your approval'])
  const checkin: CheckIn = {
    questions: [
      turn({ id: 'q1', role: 'OPS', question: 'Which system?', role_message: { from_role: 'ADM', kind: 'escalation', subject: 'A spare VM' } }),
      turn({ id: 'q2', role: 'PLN', lane: 2, project_id: 'a', project_name: 'calculator', question: 'Ship it?', live_question_id: 'l' }),
      turn({ id: 'q3', role: 'OPS', question: 'Pause Builder?' }),
    ],
    active: [
      turn({ id: 'a1', role: 'OPS', status: 'running', role_message: { from_role: 'ADM', kind: 'request', subject: 'Runner image' } }),
      turn({ id: 'a2', role: 'OPS', status: 'running' }),
      turn({ id: 'a3', role: 'ADM', status: 'running', project_id: 'a', project_name: 'calculator',
        role_message: { from_role: 'DEV', kind: 'escalation', subject: 'Not for DevOps' } }),
    ],
    recent: [], totals: { questions: 12, active: 3, recent: 0 },
    merges: [{ run_id: 'm', project_id: 'a', project_name: 'calculator', number: 7, repository: 'o/r', url: 'https://github.com/o/r/pull/7',
      conversation_id: 'c', wait: 'approval', since: 0 }],
    messages: [{ thread_id: 't', subject: 'Thanks', limit: 50, roles: ['ADM', 'OPS'], project_id: 'a', project_name: 'calculator',
      conversation_id: 'ops-chat', created_at: '' }],
  }
  const { you, devops, total } = waiting(checkin, [request(), request({ project_id: 'x', status: 'offered' })], [])
  assert.deepEqual(you.map(w => [w.title, w.detail, w.label, w.action]), [
    ['calculator · PR #7', 'Needs your approval on GitHub', 'Needs your approval', { url: 'https://github.com/o/r/pull/7' }],
    ['ADM ↔ DevOps · calculator', 'ADM already woke others 50 times this hour. DevOps reads “Thanks” at its next turn.', 'Stopped waking', { ops: 'ops-chat' }],
    ['DevOps · ADM escalated', 'Which system?', 'Question for you', { ops: 'c' }],
    ['calculator · PLN 2 asks', 'Ship it?', 'Allow a command?', { chat: 'c', project: 'a' }],
    ['DevOps asks', 'Pause Builder?', 'Question for you', { ops: 'c' }],
  ])
  assert(you.every(w => w.state === 'you'))
  // Nine more questions than Check in sent rows for.
  assert.equal(total, 14)
  assert.deepEqual(devops.map(w => [w.title, w.detail, w.state, w.label, w.action]), [
    ['ADM asked', 'Runner image', 'working', 'DevOps is on it', { ops: 'c' }],
    ['Billing asks for a machine', 'Windows VM', 'waiting', 'No offer yet', { ask: 'Offer a machine for Billing’s request.' }],
  ])
  // Open questions are one row for each chat that asked.
  const asks = waiting({ ...checkin, questions: [], active: [], merges: [], messages: [], asked: [
    { role: 'OPS', conversation_id: 'o', title: 'VM', count: 3, ids: ['x'], questions: ['Which system?', 'How big?'], created_ms: 1,
      role_message: { from_role: 'ADM', kind: 'escalation', subject: 'A spare VM' } },
    { role: 'PLN', project_id: 'a', project_name: 'calculator', count: 1, ids: ['y'], questions: ['Ship it?'], created_ms: 1 }] }, [], [])
  assert.deepEqual(asks.you.map(w => [w.title, w.detail, w.action]), [
    ['DevOps · ADM escalated', 'Which system? And 2 more.', { ops: 'o', asks: 'OPS' }], ['calculator · PLN asks', 'Ship it?', undefined]])
  // A thread the project side started opens in that project's chat.
  const started = waiting({ ...checkin, questions: [], active: [], merges: [],
    messages: [{ ...checkin.messages![0], from_conversation: 'adm-chat' }, { ...checkin.messages![0], thread_id: 'u', conversation_id: undefined }] }, [], [])
  assert.deepEqual(started.you.map(w => w.action), [{ chat: 'adm-chat', project: 'a' }, undefined])
})

test('examples follow what the panel shows', () => {
  const plain = examples([local], machineRows([local], [], now, time))
  assert.deepEqual(plain.map(e => e.label), ['Check the machines', 'Add a dev machine', 'Make a test box', 'Bring in v1 projects',
    'What is waiting on me?', 'Audit the server', 'Update the server'])
  assert(plain.every(e => e.text.length <= 70 && /[.?]$/.test(e.text)))
  const bench = machine({ name: 'A machine with a very long name', observation: seen(false), checked_at: '2026-01-05T11:59:00Z' })
  const box = machine({ name: 'Box One', address: 'box1', observation: seen(true, false),
    box: { mode: 'snapshots', state: 'needs_look', holder: null, waiting: 0, cleanup: null, look: { reason: 'unknown' }, revision: 1 } })
  const rows = machineRows([local, bench, box], [device('spare')], now, time)
  assert.deepEqual(examples([local, bench, box], rows).slice(0, 4).map(e => [e.label, e.text]), [
    ['Why is A machine with a … offline?', 'A machine with a very long name is offline. Check it and tell me what to do.'],
    ['Clean up Box One', 'Test box Box One could not be reset. Help me check its VM.'],
    ['Check the machines', 'Which dev machines are available and what do I need to do next?'],
    ['Add spare', 'Add spare as a dev machine and check it.'],
  ])
  for (const reason of ['setup', 'access', 'capability', 'credentials'] as const) {
    const pending = { ...box, box: { ...box.box!, look: { reason } } }
    assert(!examples([pending], rows).some(e => e.label.includes('Clean up')))
  }
})

test('a chat in the list shows what its latest turn left', () => {
  assert.equal(chatState({}), undefined)
  assert.deepEqual(chatState({ status: 'blocked', question: true }), { state: 'you', label: 'Question for you' })
  assert.deepEqual(chatState({ status: 'running' }), { state: 'working', label: 'Working' })
  assert.deepEqual(chatState({ status: 'queued' }), { state: 'waiting', label: 'Queued' })
  assert.deepEqual(chatState({ status: 'complete', question: false }), { state: 'done', label: 'Done' })
  assert.deepEqual(chatState({ status: 'cancelled' }), { state: 'stopped', label: 'Cancelled' })
  // Finished badly is history in a list: the cross, never the sign.
  assert.deepEqual(chatState({ status: 'failed' }), { state: 'failed', label: 'Failed' })
  assert.deepEqual(chatState({ status: 'blocked', paused: true }), { state: 'waiting', label: 'Paused · usage limit' })
  assert.deepEqual(chatState({ status: 'blocked' }), { state: 'failed', label: 'Stopped' })
  assert.deepEqual(chatState({ status: 'running' }, true), { state: 'offline', label: 'Last known · Working' })
  assert.deepEqual(chatState({ status: 'blocked', question: true }, true), { state: 'you', label: 'Question for you' })
})
