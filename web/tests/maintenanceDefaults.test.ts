import { test } from 'node:test'
import assert from 'node:assert/strict'
import { affected, source, issue, impact, type Entry, type Roster } from '../src/maintenanceDefaults.ts'

const project: Entry = {
  id: '1', name: 'Files', repository: 'example/files', dev: 'Test VM',
  checked: true, drive: false, paused: false, mode: 'track',
  pinned: false, managed: false, fresh: false, events: false, alerts: false,
}
const fresh: Entry = { ...project, id: '2', fresh: true, mode: 'off' }
const roster: Roster = {
  mode: 'track', lead: null, revision: 'v1',
  projects: [project, fresh, { ...project, id: '3', managed: true }, { ...project, id: '4', pinned: true },
    { ...fresh, id: '5', repository: '' }],
}

test('global preview includes new connections without implying they already follow the default', () => {
  assert.deepEqual(affected(roster), [project, fresh])
  assert.deepEqual(roster.projects.map(p => source(p, roster)),
    ['global', 'suggested', 'project', 'project', 'suggested'])
  assert.equal(source(project, { ...roster, mode: null }), 'suggested')
})

test('mode requirements are specific to the affected project', () => {
  const lead = { provider: 'codex' as const, model: 'test', effort: 'high' }
  assert.equal(issue(project, 'track', null), '')
  assert.match(issue(project, 'prepare', null), /maintenance lead/)
  assert.match(issue({ ...project, checked: false }, 'prepare', lead), /saved check on Test VM/)
  assert.match(issue(project, 'drive', lead), /Live drive scenario on Test VM/)
  assert.equal(issue({ ...project, drive: true }, 'drive', lead), '')
})

test('show consequences only when effective behavior changes', () => {
  const active = { ...project, mode: 'prepare' as const, events: true, alerts: true }
  assert.equal(impact(active, 'prepare'), '')
  assert.match(impact(active, 'off'), /fresh review.*GitHub events and ntfy alerts/)
})
